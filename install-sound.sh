#!/bin/sh
# Adds sound to the Pi, and gets Bluetooth ready. Asks for your Pi password once.
set -e
cd "$(dirname "$0")"
[ -f pi.conf ] || { echo "Copy pi.conf.example to pi.conf and fill it in first."; exit 1; }
. ./pi.conf
COPYFILE_DISABLE=1 tar cf - sound | ssh -i "$PI_KEY" -o IdentitiesOnly=yes -o BatchMode=yes "$PI" 'mkdir -p ~/.local/share/agentos/setup && tar xf - -C ~/.local/share/agentos/setup 2>/dev/null'
ssh -t -i "$PI_KEY" -o IdentitiesOnly=yes "$PI" 'sudo bash ~/.local/share/agentos/setup/sound/setup.sh'
