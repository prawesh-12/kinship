# The first thing in a parent: waits for its files, makes the machine ready, and begins the work.
until [ -f /work/begin ]; do sleep 0.2; done
name="$(cat /work/begin)"
# Linux must not move pinned pages.
echo 0 > /proc/sys/vm/compact_unevictable_allowed
mkdir -p /scratch && mount -t tmpfs -o size=320M tmpfs /scratch
if [ ! -f /work/ready ]; then
    bash "/work/$name.sh" > /work/made.txt 2>&1 || { tail -5 /work/made.txt; echo "failed" > /work/failed; sleep 3600; }
    touch /work/ready
fi
cd /work && exec python3 "/work/$name.py" > /work/said.txt 2>&1
