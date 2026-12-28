#!/bin/bash
# Runs on the Pi as the agentos user. Gets the built-in AI and speech recognition.
# Usage: setup.sh ai | voice    (PORTABLE=1 builds for any 64-bit Pi, not just this one)
set -euo pipefail
A="$HOME/.local/share/agentos/ai"; mkdir -p "$A" "$HOME/.config/systemd/user"; cd "$A"
get() { # address, checksum, file
  [ -f "$3" ] && echo "$2  $3" | sha256sum -c --quiet 2>/dev/null && return
  curl -fL --progress-bar --retry 5 -o "$3.part" "$1"; echo "$2  $3.part" | sha256sum -c --quiet; mv "$3.part" "$3"
}
case "${1:-}" in
ai)
  get https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/50968a4468ef4233ed78cd7c3de230dd1d61a56b/Qwen3-0.6B-Q4_K_M.gguf ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a model.gguf
  if [ ! -x llama/llama-server ]; then
    get https://github.com/ggml-org/llama.cpp/releases/download/b13731/llama-b13731-bin-ubuntu-arm64.tar.gz 35fa51d9c432f9ac6ba00c3d5b3a93de55e0c83c0edb59970944ca31677ecc11 llama.tar.gz
    mkdir -p llama; tar xzf llama.tar.gz -C llama --strip-components=1; rm llama.tar.gz
  fi
  echo "AI READY";;
voice)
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
    CPU="-DGGML_NATIVE=ON"; [ -n "${PORTABLE:-}" ] && CPU="-DGGML_NATIVE=OFF -DGGML_CPU_ARM_ARCH=armv8-a"
    cmake -S src -B out -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_SDL2=OFF $CPU
    cmake --build out --target whisper-server -j4
    strip out/bin/whisper-server; cp src/LICENSE "$A/whisper-LICENSE"; mv out/bin/whisper-server "$A/whisper-server"; cd "$A"; rm -rf "$B"
  fi
  echo "VOICE READY";;
*) echo "Usage: $0 ai|voice"; exit 1;;
esac
