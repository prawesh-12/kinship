#!/bin/bash
# Pins each vCPU of the lab VM to one fast core, as long as there are enough fast cores. Otherwise a measurement can get
# slower just because Linux moved the job to a slow core. Run it on the computer that hosts the VM. `pin.sh off` undoes
# it.

set -euo pipefail

VM_DIR="${LAB:-$HOME/kinship/vm}"
mapfile -t threads < <(python3 - "$VM_DIR/monitor" <<'P'
import re, socket, sys, time
monitor = socket.socket(socket.AF_UNIX)
monitor.connect(sys.argv[1])
time.sleep(0.2)
monitor.recv(65536)
monitor.sendall(b"info cpus\n")
time.sleep(0.5)
print("\n".join(re.findall(r"thread_id=(\d+)", monitor.recv(65536).decode())))
P
)
if [ "${1:-}" = off ]; then
    for thread in "${threads[@]}"; do taskset -pc "0-$(($(nproc) - 1))" "$thread" > /dev/null; done
    exit
fi
# One thread per core, fastest cores first.
mapfile -t cores < <(for cpu in /sys/devices/system/cpu/cpu[0-9]*; do
    first="$(cut -d, -f1 "$cpu/topology/thread_siblings_list" | cut -d- -f1)"
    [ "cpu$first" = "$(basename "$cpu")" ] && echo "$(cat "$cpu/cpufreq/cpuinfo_max_freq") $first"
done | sort -k1,1nr -k2,2n | awk '{ print $2 }')
for number in "${!threads[@]}"; do
    taskset -pc "${cores[$((number % ${#cores[@]}))]}" "${threads[$number]}" > /dev/null
    echo "the VM's processor $number is pinned to core ${cores[$((number % ${#cores[@]}))]}"
done
