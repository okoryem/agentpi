#!/bin/bash
# Starts the image's system in a container and checks it like a new owner would.
# Covers everything except real hardware: the monitor, Wi-Fi, sound and Bluetooth.
# Needs root on 64-bit ARM Linux. The image itself is not changed.
set -uo pipefail
IMG=$(realpath "$1"); R=$(mktemp -d); LOOP=$(losetup -rfP --show "$IMG"); udevadm settle; BAD=0
mount -o ro,noload "${LOOP}p2" "$R"
ok() { echo "ok    $1"; }; bad() { echo "BAD   $1"; BAD=1; }
check() { local n=$1; shift; if "$@" >/dev/null 2>&1; then ok "$n"; else bad "$n"; fi; }
api() { curl -s -m 20 -H 'X-Agentos: 1' ${KEY:+-H "X-Key: $KEY"} "$@"; }

echo "== The files"
check "no SSH host keys shipped" sh -c "! ls $R/etc/ssh/ssh_host_*_key"
check "computer id is blank" grep -qx uninitialized "$R/etc/machine-id"
check "account has no usable Linux password" grep -qE '^agentos:[!*]' "$R/etc/shadow"
check "account has no admin rights" sh -c "! grep -E '^(sudo|adm):' $R/etc/group | grep -q agentos && ! grep -rq NOPASSWD $R/etc/sudoers.d"
check "no saved Wi-Fi networks" sh -c "! ls $R/etc/NetworkManager/system-connections/* $R/etc/netplan/*wifi*"
check "nobody set up yet" test ! -e "$R/home/agentos/.local/share/agentos/people.json"
check "no Claude sign-in or program" sh -c "! ls -d $R/home/agentos/.claude* $R/home/agentos/.local/bin/claude"
check "screen starts with the computer" test -L "$R/etc/systemd/system/multi-user.target.wants/agentos-screen.service"
check "browser installed" test -x "$R/usr/bin/chromium"

echo "== Starting it"
systemd-nspawn --quiet --boot --directory "$R" --volatile=overlay --machine agentostest --console=read-only </dev/null > boot.log 2>&1 &
for _ in $(seq 1 90); do curl -s -m 2 -o /dev/null http://127.0.0.1:7777/ && break; sleep 1; done
check "home screen answers" curl -sf -m 5 -o /dev/null http://127.0.0.1:7777/
STATE=$(api http://127.0.0.1:7777/api/state); echo "      $STATE"
check "asks for first setup" sh -c "echo '$STATE' | grep -q '\"setup\":true'"
KEY=$(api -d '{"name":"Test","secret":""}' http://127.0.0.1:7777/api/setup | sed -n 's/.*"key":"\([^"]*\)".*/\1/p')
check "Welcome screen creates the owner" test -n "$KEY"
check "home screen opens afterwards" sh -c "curl -s -H 'X-Key: $KEY' http://127.0.0.1:7777/api/state | grep -q agents"
for _ in $(seq 1 60); do curl -sf -m 2 -o /dev/null http://127.0.0.1:7778/health && break; sleep 1; done
check "built-in AI ready" curl -sf -m 5 -o /dev/null http://127.0.0.1:7778/health
check "speech recognition ready" curl -s -m 5 -o /dev/null http://127.0.0.1:7779/
sh_in() { systemd-run --quiet --wait --pipe --machine agentostest "$@"; }
check "SSH is off" sh -c '! systemctl -M agentostest is-active ssh.service ssh.socket | grep -qx active'
echo "== Services that failed (hardware ones are expected here)"
systemctl -M agentostest --failed --no-legend --no-pager
[ $BAD = 0 ] || { echo "== Log"; tail -40 boot.log; sh_in journalctl --no-pager -n 60 -p warning; }
machinectl poweroff agentostest 2>/dev/null; wait %1 2>/dev/null
umount "$R"; losetup -d "$LOOP"; rmdir "$R"
[ $BAD = 0 ] && echo "ALL CHECKS PASSED"; exit $BAD
