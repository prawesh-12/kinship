# Builds web pages in the format of a web crawl. Runs once in the parent, with network access.
set -euo pipefail
apt-get update -q
# The Ubuntu image tells dpkg to skip all documentation. Undo that.
rm -f /etc/dpkg/dpkg.cfg.d/excludes
# The pages are the HTML manuals of Ubuntu packages. They are real pages with free licenses, and none of them is stored
# in this repository.
apt-get install -yq --no-install-recommends python3 python3-lxml python3-xxhash python3-doc git-doc procps
python3 /work/data.py make
