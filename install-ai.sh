#!/bin/sh
# Installs the small built-in AI on the Pi: llama.cpp and Qwen3 0.6B, about 420 MB.
set -e
cd "$(dirname "$0")"
[ -f pi.conf ] || { echo "Copy pi.conf.example to pi.conf and fill it in first."; exit 1; }
. ./pi.conf
pi() { ssh -i "$PI_KEY" -o IdentitiesOnly=yes -o BatchMode=yes "$PI" "$@"; }
pi 'bash -s ai' < ai/setup.sh
pi 'cat > ~/.config/systemd/user/agentos-ai.service && systemctl --user daemon-reload && systemctl --user enable --quiet agentos-ai && systemctl --user restart agentos-ai && sleep 2 && systemctl --user is-active agentos-ai && systemctl --user try-restart agentos' < agentos-ai.service
