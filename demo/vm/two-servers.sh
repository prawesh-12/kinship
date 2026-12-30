#!/bin/bash
# Creates two small VMs that form one virtax cluster with two workers, to test improvements across servers. Run it on
# the computer that hosts the lab VM. Power the lab VM off before `up`, because all three do not fit into memory. The
# build comes from the lab VM, so run `fetch` before you power it off.
#
# Usage:
#   two-servers.sh fetch    copies the build from the running lab VM
#   two-servers.sh up       creates both VMs, a shared pool, and the cluster
#   two-servers.sh a|b 'COMMAND'
#   two-servers.sh down     powers both VMs off
#
# Server a runs the control node, the ingress node, and one worker. It also has the pool: a file that Linux exports as
# an NVMe disk over TCP, as virtax's own installer/try/hosts-proof does. Server b runs the second worker.

set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
LAB_VM="${LAB:-$HOME/kinship/vm}"
TWO="${TWO:-$HOME/kinship/two}"
NGUID=6b696e73-6869-7000-8000-00000000a11d
SUBSYSTEM=nqn.2026-12.kinship:pool
VERSION=0.1.23

on() {
    local side="$1"
    shift
    LAB="$TWO/$side" "$HERE/kin" "$@"
}

copy() { # SIDE FILE... : into the home folder
    local side="$1"
    shift
    scp -q -F "$TWO/$side/ssh_config" "$@" kin:
}

fetch() {
    mkdir -p "$TWO/build"
    local kernel
    kernel="$("$HERE/kin" uname -r)"
    echo "$kernel" > "$TWO/build/kernel"
    scp -q -F "$LAB_VM/ssh_config" kin:virtax/target/release/{virtax-worker,virtax-vmm,virtax_host.ko,kinship,kinship-twin} "$TWO/build/"
}

start() {
    local memory
    for side in a b; do
        mkdir -p "$TWO/$side"
        [ -e "$TWO/$side/ubuntu-26.04-server-cloudimg-amd64.img" ] || ln "$LAB_VM/ubuntu-26.04-server-cloudimg-amd64.img" "$TWO/$side/"
        [ "$side" = a ] && memory=4500M || memory=3500M
        LAB="$TWO/$side" CPUS=3 MEMORY=$memory DISK=40G PORT="$([ "$side" = a ] && echo 2231 || echo 2232)" \
            LAN="$([ "$side" = a ] && echo listen || echo connect)" "$HERE/start.sh"
    done
}

up() {
    start
    local kernel
    kernel="$(cat "$TWO/build/kernel")"
    for side in a b; do
        on "$side" "set -e
            if [ \$(uname -r) != $kernel ]; then
                sudo apt-get update -q > /dev/null
                sudo DEBIAN_FRONTEND=noninteractive apt-get install -yq linux-image-$kernel linux-headers-$kernel linux-modules-$kernel jq rsync gcc binutils zstd xz-utils > /dev/null
                sudo sed -i 's/^GRUB_DEFAULT=.*/GRUB_DEFAULT=\"Advanced options for Ubuntu>Ubuntu, with Linux $kernel\"/' /etc/default/grub
                sudo update-grub 2> /dev/null
                sudo reboot
            fi" || true
    done
    sleep 20
    for side in a b; do
        until on "$side" true 2> /dev/null; do sleep 3; done
        [ "$(on "$side" uname -r)" = "$kernel" ] || { echo "server $side runs a different Linux version than the module was built for" >&2; exit 1; }
        # The second network card, found by its address, links the two VMs.
        on "$side" "printf 'network:\n  version: 2\n  ethernets:\n    lan:\n      match: { macaddress: \"52:54:00:4b:49:$([ "$side" = a ] && echo 01 || echo 02)\" }\n      set-name: lan0\n      addresses: [$([ "$side" = a ] && echo '10.77.0.1/24, 10.77.0.3/24' || echo 10.77.0.2/24)]\n' | sudo tee /etc/netplan/60-lan.yaml > /dev/null
            sudo chmod 600 /etc/netplan/60-lan.yaml; sudo netplan apply 2> /dev/null; sudo modprobe nvme-tcp"
    done
    pool
    cluster
    built
}

pool() {
    on a "sudo bash -s" <<P
set -e
modprobe nvmet; modprobe nvmet-tcp
mountpoint -q /sys/kernel/config || mount -t configfs none /sys/kernel/config
[ -f /var/lib/pool.img ] || truncate -s 192G /var/lib/pool.img
s=/sys/kernel/config/nvmet/subsystems/$SUBSYSTEM p=/sys/kernel/config/nvmet/ports/1
[ -d \$s ] && exit
mkdir -p \$s/namespaces/1 \$p
echo 1 > \$s/attr_allow_any_host
echo -n /var/lib/pool.img > \$s/namespaces/1/device_path
echo $NGUID > \$s/namespaces/1/device_nguid
echo 1 > \$s/namespaces/1/enable
echo tcp > \$p/addr_trtype; echo ipv4 > \$p/addr_adrfam; echo 10.77.0.1 > \$p/addr_traddr; echo 4420 > \$p/addr_trsvcid
ln -s \$s \$p/subsystems/$SUBSYSTEM
P
}

cluster() {
    on a "[ -f .ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N '' -f .ssh/id_ed25519"
    on a "cat .ssh/id_ed25519.pub" > "$TWO/a.pub"
    for side in a b; do on "$side" "cat >> .ssh/authorized_keys" < "$TWO/a.pub"; done
    on a "bash -s" <<P
set -e
for to in 10.77.0.1 10.77.0.2; do ssh -n -o StrictHostKeyChecking=accept-new ubuntu@\$to true; done
mkdir -p virtax-one; cd virtax-one
releases=https://storage.googleapis.com/virtax-releases
curl -fsSL --retry 3 -o SHA256SUMS \$releases/releases/$VERSION/SHA256SUMS
curl -fsSL --retry 3 -o virtax-install-linux-x86_64 \$releases/releases/$VERSION/virtax-install-linux-x86_64
grep ' virtax-install-linux-x86_64\$' SHA256SUMS | sha256sum --check --quiet
install virtax-install-linux-x86_64 virtax-install
outside=\$(ip -json route show default | jq -r '.[0].dev')
cat > cluster.toml <<T
[release]
url = "\$releases"
version = "$VERSION"
[cluster]
addresses = "172.16.0.0/12"
name_servers = ["1.1.1.1", "8.8.8.8"]
[cluster.worker]
outside = "\$outside"
[cluster.worker.storage]
local = "/var/lib/virtax/storage"
[cluster.worker.storage.target]
paths = ["10.77.0.1:4420"]
subsystem = "$SUBSYSTEM"
[cluster.worker.storage.pools.shared]
nguid = "$NGUID"
[[control]]
name = "ctl-0"
ssh = "ubuntu@10.77.0.1"
at = "10.77.0.3"
[[worker]]
name = "worker-0"
ssh = "ubuntu@10.77.0.1"
at = "10.77.0.1"
[worker.storage.target]
host_nqn = "nqn.2014-08.org.nvmexpress:uuid:6b696e73-6869-7000-8000-0000000000a0"
host_id = "6b696e73-6869-7000-8000-0000000000a0"
[[worker]]
name = "worker-1"
ssh = "ubuntu@10.77.0.2"
at = "10.77.0.2"
[worker.storage.target]
host_nqn = "nqn.2014-08.org.nvmexpress:uuid:6b696e73-6869-7000-8000-0000000000a1"
host_id = "6b696e73-6869-7000-8000-0000000000a1"
T
[ -f .virtax-state/api-key ] || ./virtax-install up cluster.toml < /dev/null
curl -fsSL \$releases/install-vx.sh | VIRTAX_VERSION=$VERSION sh
printf 'export VIRTAX_API=10.77.0.3 PATH=\$HOME/.local/bin:/usr/local/bin:\$PATH\nexport VIRTAX_API_KEY=%s\n' "\$(cat .virtax-state/api-key)" > ~/env
scp -q ~/env ubuntu@10.77.0.2:env; scp -q ~/.local/bin/vx ubuntu@10.77.0.2:vx
ssh -n ubuntu@10.77.0.2 'mkdir -p .local/bin && mv vx .local/bin/'
. ~/env; vx node list
P
    # Copy the scripts, and put the tool where they expect it.
    for side in a b; do
        rsync -a --delete --mkpath --exclude .git -e "ssh -F $TWO/$side/ssh_config" "$HERE/../.." kin:virtax/kinship/
        on "$side" 'mkdir -p virtax/target/release && ln -sf /usr/local/bin/kinship /usr/local/bin/kinship-twin virtax/target/release/'
    done
}

built() {
    for side in a b; do
        copy "$side" "$TWO"/build/{virtax-worker,virtax-vmm,virtax_host.ko,kinship,kinship-twin}
        on "$side" 'set -e
            to=$(modinfo -n virtax_host)
            zstd -q -f virtax_host.ko -o packed
            sudo systemctl stop virtax-worker virtax-storage; sleep 2
            sudo install virtax-worker virtax-vmm kinship kinship-twin /usr/local/bin/
            sudo rmmod virtax_host; sudo install -m 644 packed "$to"; sudo depmod
            sudo systemctl start virtax-storage virtax-worker; sleep 5
            echo "interface $(cat /sys/module/virtax_host/parameters/abi)"'
    done
}

case "${1:-}" in
    fetch | up | start | pool | cluster | built) "$1" ;;
    a | b) on "$@" ;;
    down) for side in b a; do on "$side" sudo poweroff || true; done ;;
    *) echo "usage: $0 fetch|up|a COMMAND|b COMMAND|down" >&2; exit 2 ;;
esac
