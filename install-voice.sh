#!/bin/sh
# Installs speech recognition on the Pi: whisper.cpp and Whisper tiny (English).
# Downloads about 100 MB and builds whisper.cpp there, which takes several minutes.
set -e
cd "$(dirname "$0")"
[ -f pi.conf ] || { echo "Copy pi.conf.example to pi.conf and fill it in first."; exit 1; }
. ./pi.conf
pi() { ssh -i "$PI_KEY" -o IdentitiesOnly=yes -o BatchMode=yes "$PI" "$@"; }
pi 'bash -s voice' < ai/setup.sh
pi 'cat > ~/.config/systemd/user/agentos-voice.service && systemctl --user daemon-reload && systemctl --user enable --quiet agentos-voice && systemctl --user restart agentos-voice && sleep 2 && systemctl --user is-active agentos-voice' < agentos-voice.service
