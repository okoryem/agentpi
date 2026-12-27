#!/bin/sh
# Opens the Pi's screen through a private SSH tunnel. On a Mac, double-click it.
# Keep the window open while you use the screen.
cd "$(dirname "$0")"
[ -f pi.conf ] || { echo "Copy pi.conf.example to pi.conf and fill it in first."; exit 1; }
. ./pi.conf
URL=http://127.0.0.1:7777
show() { open $URL 2>/dev/null || xdg-open $URL 2>/dev/null || echo "Open $URL in your browser."; }
if curl -s -m 3 $URL/ | grep -q "Agent home screen"; then show; exit 0; fi
echo "Connecting to $PI..."
(for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do sleep 1; curl -s -m 2 -o /dev/null $URL/ && { show; echo "Connected. Close this window to disconnect."; break; }; done) &
ssh -N -i "$PI_KEY" -o IdentitiesOnly=yes -o BatchMode=yes -o ExitOnForwardFailure=yes -o ConnectTimeout=10 -o ServerAliveInterval=20 -L 127.0.0.1:7777:127.0.0.1:7777 "$PI" || echo "Couldn't stay connected. Is the Pi on, and on the same network?"
