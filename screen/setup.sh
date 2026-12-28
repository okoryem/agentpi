#!/bin/bash
# Runs on the Pi as root. Makes the Pi start straight into the agentos screen.
set -euo pipefail
cd "$(dirname "$0")"
U=${SUDO_USER:?run this with sudo}
[ "$U" != root ] || { echo "Run this with sudo from your normal user."; exit 1; }
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends cage chromium grim curl polkitd
install -d /usr/local/lib/agentos /etc/chromium/policies/managed /etc/polkit-1/rules.d
install -m 755 show-screen /usr/local/lib/agentos/show-screen
install -m 644 browser-policy.json /etc/chromium/policies/managed/agentos.json
install -m 644 99-agentos-screen.rules /etc/udev/rules.d/99-agentos-screen.rules
sed "s/AGENTOS_USER/$U/" 90-agentos.rules > /etc/polkit-1/rules.d/90-agentos.rules
chmod 644 /etc/polkit-1/rules.d/90-agentos.rules
sed "s/AGENTOS_USER/$U/" agentos-screen.service > /etc/systemd/system/agentos-screen.service
LIVE=; [ -d /run/systemd/system ] && LIVE=1 # empty while building an image
[ -z "$LIVE" ] || { systemctl daemon-reload; udevadm control --reload; }
systemctl enable --quiet agentos-screen.service
install -d /var/lib/systemd/linger; touch "/var/lib/systemd/linger/$U"
# A quieter start: no scrolling text or rainbow square. The originals are kept.
C=/boot/firmware/cmdline.txt; G=/boot/firmware/config.txt
if [ -f $C ] && ! grep -qw quiet $C; then
  cp -n $C $C.before-agentos
  line="$(tr -d '\n' < $C) quiet loglevel=3 logo.nologo vt.global_cursor_default=0"
  printf '%s\n' "$line" > $C
fi
if [ -f $G ] && ! grep -q '^disable_splash=1' $G; then
  cp -n $G $G.before-agentos
  printf '\n[all]\ndisable_splash=1\n' >> $G
fi
[ -z "$LIVE" ] || systemctl start agentos-screen.service || true
echo
echo "AGENTOS SCREEN INSTALLED"
