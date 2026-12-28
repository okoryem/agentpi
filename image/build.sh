#!/bin/bash
# Builds an installable agentos image for 64-bit Raspberry Pis.
# Needs root on 64-bit ARM Linux. Usage: build.sh BASE.img AGENTOS_PROGRAM LICENSES_DIR
# BASE.img is Raspberry Pi OS Lite (64-bit), and is changed in place.
set -euo pipefail
IMG=$(realpath "$1"); BIN=$(realpath "$2"); LIC=$(realpath "$3")
SRC=$(cd "$(dirname "$0")/.." && pwd)
[ "$(id -u)" = 0 ] && [ "$(uname -m)" = aarch64 ] || { echo "Needs root on 64-bit ARM Linux."; exit 1; }
R=$(mktemp -d); LOOP=
cleanup() {
  set +e
  mountpoint -q "$R" && umount -R "$R"
  [ -n "$LOOP" ] && losetup -d "$LOOP"
  rmdir "$R"
}
trap cleanup EXIT

echo "== Making room"
truncate -s +3G "$IMG"
parted -s "$IMG" resizepart 2 100%
LOOP=$(losetup -fP --show "$IMG"); udevadm settle
e2fsck -fy "${LOOP}p2" || [ $? -le 1 ]
resize2fs "${LOOP}p2"
mount "${LOOP}p2" "$R"; mount "${LOOP}p1" "$R/boot/firmware"
mount -t proc proc "$R/proc"; mount -t sysfs -o ro sys "$R/sys"
mount --bind /dev "$R/dev"; mount -t devpts devpts "$R/dev/pts"; mount -t tmpfs tmpfs "$R/run"
rm -f "$R/etc/resolv.conf.agentos"; [ -e "$R/etc/resolv.conf" ] || [ -L "$R/etc/resolv.conf" ] && mv "$R/etc/resolv.conf" "$R/etc/resolv.conf.agentos"
cp -L /etc/resolv.conf "$R/etc/resolv.conf"
printf '#!/bin/sh\nexit 101\n' > "$R/usr/sbin/policy-rc.d"; chmod 755 "$R/usr/sbin/policy-rc.d" # nothing starts during the build
in_image() { chroot "$R" /usr/bin/env -i HOME=/root LANG=C.UTF-8 PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin SUDO_USER=agentos "$@"; }
as_user() { chroot --userspec=1000:1000 "$R" /usr/bin/env -i HOME=/home/agentos LANG=C.UTF-8 PATH=/usr/local/bin:/usr/bin:/bin "$@"; }

echo "== The one Linux account, with no Linux password and no admin rights"
OLD=$(in_image getent passwd 1000 | cut -d: -f1 || true)
if [ -n "$OLD" ]; then
  in_image usermod -l agentos -d /home/agentos -m -c agentos "$OLD"
  in_image groupmod -n agentos "$(in_image getent group 1000 | cut -d: -f1)"
else
  in_image useradd -m -u 1000 -U -s /bin/bash agentos
fi
in_image usermod -s /bin/bash -G audio,video,render,input,netdev,plugdev agentos
in_image passwd -l agentos
rm -f "$R"/etc/sudoers.d/*nopasswd*
echo agentpi > "$R/etc/hostname"
sed -i '/^127\.0\.1\.1/d' "$R/etc/hosts"; printf '127.0.1.1\tagentpi\n' >> "$R/etc/hosts"

echo "== Programs"
in_image apt-get update -qq
in_image env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends bubblewrap passt git curl rfkill
mkdir -p "$R/opt/agentos-setup"; cp -r "$SRC/screen" "$SRC/sound" "$SRC/ai" "$R/opt/agentos-setup/"
in_image bash /opt/agentos-setup/screen/setup.sh
in_image bash /opt/agentos-setup/sound/setup.sh
as_user bash /opt/agentos-setup/ai/setup.sh ai
as_user PORTABLE=1 bash /opt/agentos-setup/ai/setup.sh voice
rm -rf "$R/opt/agentos-setup"

echo "== agentos"
H=$R/home/agentos
as_user mkdir -p /home/agentos/.local/bin /home/agentos/projects /home/agentos/.config/systemd/user/default.target.wants
install -o 1000 -g 1000 -m 755 "$BIN" "$H/.local/bin/agentos"
for s in agentos agentos-ai agentos-voice; do
  install -o 1000 -g 1000 -m 644 "$SRC/$s.service" "$H/.config/systemd/user/$s.service"
  as_user ln -sf "../$s.service" "/home/agentos/.config/systemd/user/default.target.wants/$s.service"
done
install -d "$R/usr/share/doc/agentos"
cp -r "$LIC" "$R/usr/share/doc/agentos/licenses"
cp "$SRC/LICENSE" "$SRC/THIRD_PARTY.md" "$R/usr/share/doc/agentos/"

echo "== First start"
in_image systemctl mask userconfig.service      # our Welcome screen does this instead
touch "$R/etc/cloud/cloud-init.disabled" 2>/dev/null || true
in_image systemctl disable ssh.service ssh.socket 2>/dev/null || true
rm -f "$R"/boot/firmware/ssh "$R"/boot/firmware/ssh.txt "$R"/boot/firmware/*.before-agentos
# Wi-Fi is normally off until a country is chosen. Start it with the cautious worldwide settings.
rm -f "$R/etc/modprobe.d/rfkill_default.conf"; rm -rf "$R"/var/lib/systemd/rfkill/*
install -d -m 700 "$R/var/lib/NetworkManager"
printf '[main]\nNetworkingEnabled=true\nWirelessEnabled=true\nWWANEnabled=true\n' > "$R/var/lib/NetworkManager/NetworkManager.state"

echo "== Removing anything that must be unique to each computer"
rm -f "$R"/etc/ssh/ssh_host_*_key* "$R/var/lib/systemd/random-seed" "$R/var/lib/dbus/machine-id"
echo uninitialized > "$R/etc/machine-id"
in_image apt-get clean; rm -rf "$R"/var/lib/apt/lists/* "$R"/root/.cache "$H"/.cache
find "$R/var/log" -type f -exec truncate -s 0 {} +
rm -f "$R/usr/sbin/policy-rc.d" "$R/etc/resolv.conf"
[ -e "$R/etc/resolv.conf.agentos" ] || [ -L "$R/etc/resolv.conf.agentos" ] && mv "$R/etc/resolv.conf.agentos" "$R/etc/resolv.conf"
echo "cmdline: $(cat "$R/boot/firmware/cmdline.txt")"
df -h "$R" | tail -1
fstrim "$R" || true
echo "AGENTOS IMAGE BUILT"
