# Installs what a coding agent's machine needs before the agent starts. Runs once in the parent, with network access.
set -euo pipefail
apt-get update -q
apt-get install -yq --no-install-recommends python3 python3-pip git ca-certificates procps
cd /work
# Real wheels of packages that agents often install, both pure Python and compiled.
python3 -m pip download --quiet --disable-pip-version-check --dest wheels \
    requests==2.32.5 flask==3.1.2 rich==14.2.0 sympy==1.14.0 pydantic==2.12.5 numpy==2.3.5 pytest==9.0.2
python3 -m pip install --quiet --disable-pip-version-check --no-index --find-links wheels --target tools pytest
git clone --quiet --bare https://github.com/pallets/click.git repo.git
git -C repo.git rev-list --max-count=400 8.2.1 | awk 'NR % 10 == 1' > commits
git -C repo.git archive --prefix=click/ --format=tar.gz -o /work/source.tar.gz 8.2.1
git -C repo.git rev-parse '8.2.1^{commit}' > tested
