#!/bin/bash
# Runs on the Pi as root. Adds sound, and gets Bluetooth ready for speakers.
set -euo pipefail
U=${SUDO_USER:?run this with sudo}
[ "$U" != root ] || { echo "Run this with sudo from your normal user."; exit 1; }
ID=$(id -u "$U")
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends pipewire wireplumber pipewire-alsa pipewire-pulse pulseaudio-utils libspa-0.2-bluetooth rtkit alsa-utils bluez rfkill
usermod -aG audio,bluetooth "$U"
# Bluetooth sound normally waits for someone to log in at the monitor. Don't wait.
install -d /etc/wireplumber/wireplumber.conf.d
cat > /etc/wireplumber/wireplumber.conf.d/50-agentos.conf <<'C'
wireplumber.profiles = {
  main = { monitor.bluez.seat-monitoring = disabled }
}
C
rfkill unblock bluetooth || true
systemctl enable --quiet --now bluetooth
bluetoothctl power on || true
loginctl enable-linger "$U"
as() { sudo -u "$U" XDG_RUNTIME_DIR=/run/user/$ID DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$ID/bus "$@"; }
as systemctl --user daemon-reload
as systemctl --user enable --quiet pipewire.socket pipewire-pulse.socket wireplumber.service
as systemctl --user restart pipewire.service wireplumber.service pipewire-pulse.service
echo
echo "AGENTOS SOUND INSTALLED"
