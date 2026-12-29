# Web pages in the form of a crawl. Runs once in the parent, with network.
set -euo pipefail
apt-get update -q
# The image tells dpkg to leave all documentation out.
rm -f /etc/dpkg/dpkg.cfg.d/excludes
# The pages are the HTML manuals of Ubuntu's packages: real pages, freely licensed, and none of them is committed.
apt-get install -yq --no-install-recommends python3 python3-lxml python3-xxhash python3-doc git-doc procps
python3 /work/data.py make
