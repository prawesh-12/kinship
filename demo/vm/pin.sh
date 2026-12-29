#!/bin/bash
# For measuring, on the computer that runs the lab VM: gives each of the VM's processors one of the computer's fast ones,
# as long as there are, so that a job does not get slower because it was moved. `pin.sh off` undoes it.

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
# One thread of each core, the fastest cores first.
mapfile -t cores < <(for cpu in /sys/devices/system/cpu/cpu[0-9]*; do
    first="$(cut -d, -f1 "$cpu/topology/thread_siblings_list" | cut -d- -f1)"
    [ "cpu$first" = "$(basename "$cpu")" ] && echo "$(cat "$cpu/cpufreq/cpuinfo_max_freq") $first"
done | sort -k1,1nr -k2,2n | awk '{ print $2 }')
for number in "${!threads[@]}"; do
    taskset -pc "${cores[$((number % ${#cores[@]}))]}" "${threads[$number]}" > /dev/null
    echo "the VM's processor $number is on ${cores[$((number % ${#cores[@]}))]}"
done
