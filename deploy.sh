#!/bin/sh
# Builds agentos on this computer and installs it on the Pi.
set -e
cd "$(dirname "$0")"
[ -f pi.conf ] || { echo "Copy pi.conf.example to pi.conf and fill it in first."; exit 1; }
. ./pi.conf
[ -d /opt/homebrew/opt/rustup/bin ] && PATH="/opt/homebrew/opt/rustup/bin:$PATH"
TARGET=aarch64-unknown-linux-musl
pi() { ssh -i "$PI_KEY" -o IdentitiesOnly=yes -o BatchMode=yes "$PI" "$@"; }
cargo build --release --quiet --target $TARGET
pi 'mkdir -p ~/.local/bin ~/.config/systemd/user && cat > ~/.local/bin/agentos.new && chmod 755 ~/.local/bin/agentos.new && mv ~/.local/bin/agentos.new ~/.local/bin/agentos' < target/$TARGET/release/agentos
pi 'cat > ~/.config/systemd/user/agentos.service && systemctl --user daemon-reload && systemctl --user enable --quiet agentos && systemctl --user restart agentos && sleep 1 && systemctl --user is-active agentos' < agentos.service
