#!/bin/bash
# Installs the pinned virtax release in the lab VM, or updates the lab to it. Run it in the VM.
# All machines must be hibernated or stopped first.
#
# Usage:
#   install.sh [version]

set -euo pipefail

VERSION="${1:-0.1.23}"
RELEASES="https://storage.googleapis.com/virtax-releases"
LAB_DIR="$HOME/virtax-one"

outside="$(ip -json route show default | jq -r '.[0].dev')"
address="$(ip -json -4 address show dev "$outside" | jq -r '.[0].addr_info[0].local')"

# Three families and a build together sometimes need more than 8 GB.
if [ ! -f /swap ]; then
    sudo fallocate -l 4G /swap
    sudo chmod 600 /swap
    sudo mkswap /swap > /dev/null
    sudo swapon /swap
    echo "/swap none swap sw 0 0" | sudo tee -a /etc/fstab > /dev/null
fi

mkdir -p "$LAB_DIR"
cd "$LAB_DIR"

if [ -f ~/env ]; then
    # shellcheck source=/dev/null
    . ~/env
    awake="$(vx machine list --json | jq -r '[.. | objects | select(.phase? == "running" or .phase? == "paused") | .id] | join(" ")')"
    if [ -n "$awake" ]; then
        echo "Error: machines are still awake: ${awake}" >&2
        exit 1
    fi
fi

curl -fsSL --retry 3 -o SHA256SUMS "${RELEASES}/releases/${VERSION}/SHA256SUMS"
curl -fsSL --retry 3 -o virtax-install-linux-x86_64 "${RELEASES}/releases/${VERSION}/virtax-install-linux-x86_64"
grep ' virtax-install-linux-x86_64$' SHA256SUMS | sha256sum --check --quiet
chmod +x virtax-install-linux-x86_64
mv virtax-install-linux-x86_64 virtax-install

if [ ! -f cluster.toml ]; then
    ./virtax-install init --example single-node
    sed -i \
        -e "s/192\.0\.2\.10/${address}/g" \
        -e "s/^ssh = .*/ssh = \"$(id -un)@${address}\"/" \
        -e "s/^outside = .*/outside = \"${outside}\"/" \
        -e 's/^size = .*/size = "64GiB"/' \
        cluster.toml
fi
sed -i "s/^version = .*/version = \"${VERSION}\"/" cluster.toml

# The installer connects to every server over SSH, including the one it runs on.
[ -f ~/.ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519
grep -qxF "$(cat ~/.ssh/id_ed25519.pub)" ~/.ssh/authorized_keys || cat ~/.ssh/id_ed25519.pub >> ~/.ssh/authorized_keys
ssh -o StrictHostKeyChecking=accept-new "$(id -un)@${address}" 'sudo -n true'

./virtax-install up cluster.toml --dry-run
./virtax-install up cluster.toml

curl -fsSL "${RELEASES}/install-vx.sh" | VIRTAX_VERSION="$VERSION" sh

cat > ~/env <<EOF
export VIRTAX_API=${address} PATH=\$HOME/.local/bin:/usr/local/bin:\$PATH
export VIRTAX_API_KEY=\$(cat ~/virtax-one/.virtax-state/api-key)
EOF

# swap.sh keeps the released files in ~/release. Files from an older release must not be restored from there.
if [ -d ~/release ]; then
    mv ~/release "$HOME/release-before-${VERSION}-$(date +%s)"
fi

# shellcheck source=/dev/null
. ~/env
vx node list
