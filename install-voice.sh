#!/bin/sh
# Installs speech recognition on the Pi: whisper.cpp and Whisper tiny (English).
# Downloads about 100 MB and builds whisper.cpp there, which takes several minutes.
set -e
cd "$(dirname "$0")"
[ -f pi.conf ] || { echo "Copy pi.conf.example to pi.conf and fill it in first."; exit 1; }
. ./pi.conf
pi() { ssh -i "$PI_KEY" -o IdentitiesOnly=yes -o BatchMode=yes "$PI" "$@"; }
pi 'bash -s' <<'REMOTE'
set -e
A=~/.local/share/agentos/ai; mkdir -p $A ~/.config/systemd/user; cd $A
get() { # address, checksum, file
  [ -f "$3" ] && echo "$2  $3" | sha256sum -c --quiet 2>/dev/null && return
  curl -fL --progress-bar --retry 5 -o "$3.part" "$1"; echo "$2  $3.part" | sha256sum -c --quiet; mv "$3.part" "$3"
}
get https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.en.bin 921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f voice.bin
if [ ! -x whisper-server ]; then
  B=$A/voice-build; rm -rf "$B"; mkdir -p "$B/tools" "$B/src"; cd "$B"
  get https://github.com/ggml-org/whisper.cpp/archive/refs/tags/v1.9.6.tar.gz 7ab15dc88022d2425ad94dcffd8abbf1b6d7018089b4e48d6b40780738e0b445 src.tar.gz
  tar xzf src.tar.gz -C src --strip-components=1
  if ! command -v cmake >/dev/null; then # Debian's own cmake, unpacked here only
    cd tools; apt-get download -q cmake cmake-data libarchive13t64 librhash1 libjsoncpp26 libuv1t64
    for d in *.deb; do dpkg -x "$d" .; done; cd ..
    export PATH="$B/tools/usr/bin:$PATH" LD_LIBRARY_PATH="$B/tools/usr/lib/aarch64-linux-gnu"
  fi
  cmake -S src -B out -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_SDL2=OFF -DGGML_NATIVE=ON
  cmake --build out --target whisper-server -j4
  strip out/bin/whisper-server; mv out/bin/whisper-server "$A/whisper-server"; cd "$A"; rm -rf "$B"
fi
echo "VOICE BUILT"
REMOTE
pi 'cat > ~/.config/systemd/user/agentos-voice.service && systemctl --user daemon-reload && systemctl --user enable --quiet agentos-voice && systemctl --user restart agentos-voice && sleep 2 && systemctl --user is-active agentos-voice' < agentos-voice.service
