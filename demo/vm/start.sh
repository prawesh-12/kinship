#!/bin/bash
# Starts the lab VM in the background.
# The first run downloads the Ubuntu 26.04 cloud image and creates the disk.
#
# Optional env vars:
#   LAB     Folder for the VM's files (default: ~/kinship/vm)
#   CPUS    Number of vCPUs (default: 6)
#   MEMORY  RAM size (default: 8G)
#   DISK    Disk size, used on the first run (default: 80G). The file grows only as needed.
#   PORT    Port on this computer that forwards to the VM's SSH (default: 2222)
#   LAN     listen or connect: adds a second network card, linked to a VM that uses the other value (default: none)

set -euo pipefail

VM_DIR="${LAB:-$HOME/kinship/vm}"
IMAGE_NAME="ubuntu-26.04-server-cloudimg-amd64.img"
IMAGE_URL="https://cloud-images.ubuntu.com/releases/26.04/release/${IMAGE_NAME}"
DISK_FILE="disk.qcow2"
DISK_SIZE="${DISK:-80G}"
PID_FILE="pid"
SSH_PORT="${PORT:-2222}"
SEED_PORT="$((SSH_PORT + 6679))"

mkdir -p "$VM_DIR"
cd "$VM_DIR"

if [ -f "$PID_FILE" ] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
    echo "The VM is already running."
    exit 0
fi

# Download the base cloud image once.
if [ ! -f "$IMAGE_NAME" ]; then
    echo "Downloading ${IMAGE_NAME}..."
    curl -fL --retry 3 -o "${IMAGE_NAME}.part" "$IMAGE_URL"
    mv "${IMAGE_NAME}.part" "$IMAGE_NAME"
fi

# Create an SSH keypair for accessing the VM.
if [ ! -f key ]; then
    ssh-keygen -q -t ed25519 -N '' -f key
fi

# Create the VM disk and serve cloud-init config on first boot.
seed_args=()
if [ ! -f "$DISK_FILE" ]; then
    qemu-img create -q -f qcow2 -b "$IMAGE_NAME" -F qcow2 "$DISK_FILE" "$DISK_SIZE"

    mkdir -p seed
    printf 'instance-id: kinship-1\nlocal-hostname: kinship\n' > seed/meta-data
    printf '#cloud-config\nssh_authorized_keys: ["%s"]\n' "$(cat key.pub)" > seed/user-data
    : > seed/vendor-data

    python3 -m http.server "$SEED_PORT" \
        --bind 127.0.0.1 \
        --directory seed > seed.log 2>&1 &
    seed_server=$!
    trap 'kill "$seed_server" 2>/dev/null || true' EXIT

    seed_args=(-smbios "type=1,serial=ds=nocloud;s=http://10.0.2.2:${SEED_PORT}/")
fi

cat > ssh_config <<EOF
Host kin
  HostName 127.0.0.1
  Port ${SSH_PORT}
  User ubuntu
  IdentityFile ${VM_DIR}/key
  UserKnownHostsFile ${VM_DIR}/known_hosts
  StrictHostKeyChecking accept-new
  ServerAliveInterval 15
EOF

lan_args=()
if [ -n "${LAN:-}" ]; then
    lan_args=(-netdev "socket,id=lan,${LAN}=127.0.0.1:8903"
        -device "virtio-net-pci,netdev=lan,mac=52:54:00:4b:49:$([ "$LAN" = listen ] && echo 01 || echo 02)")
fi

qemu-system-x86_64 \
    -machine q35,accel=kvm \
    -cpu host \
    -smp "${CPUS:-6}" \
    -m "${MEMORY:-8G}" \
    -drive "file=${DISK_FILE},if=virtio,discard=unmap" \
    -nic "user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:${SSH_PORT}-:22" \
    "${lan_args[@]}" \
    "${seed_args[@]}" \
    -display none \
    -serial file:console.log \
    -monitor unix:monitor,server=on,wait=off \
    -pidfile "$PID_FILE" \
    -daemonize

until_it_answers() {
    for _ in $(seq 90); do
        ssh -F ssh_config -o ConnectTimeout=3 kin 'cloud-init status --wait > /dev/null; uname -r' 2> /dev/null && return
        sleep 2
    done
    echo "The VM did not answer in time. Check ${VM_DIR}/console.log" >&2
    exit 1
}

until_it_answers
if [ ${#seed_args[@]} -gt 0 ]; then
    echo "It is new: its Linux is brought up to date and started again, about 2 minutes."
    # The host module fits only one kernel version. So install the newest kernel now and prevent later updates.
    # cloud-init has finished its work. Disable it, because on the next start it would find no configuration and give
    # the VM a new identity and new SSH keys.
    ssh -F ssh_config kin 'set -e
        sudo systemctl disable --now unattended-upgrades apt-daily.timer apt-daily-upgrade.timer 2> /dev/null
        export DEBIAN_FRONTEND=noninteractive
        sudo -E apt-get update -q
        sudo -E apt-get dist-upgrade -yq
        sudo -E apt-get install -yq jq rsync build-essential binutils zstd xz-utils zlib1g-dev
        sudo touch /etc/cloud/cloud-init.disabled' > prepared.log 2>&1 || { tail -5 prepared.log >&2; exit 1; }
    ssh -F ssh_config kin 'sudo reboot' 2> /dev/null || true
    sleep 5
    until_it_answers
fi
echo "The VM is up: ssh -F ${VM_DIR}/ssh_config kin"
