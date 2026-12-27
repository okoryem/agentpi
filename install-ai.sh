#!/bin/sh
# Installs the small built-in AI on the Pi: llama.cpp and Qwen3 0.6B, about 420 MB.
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
get https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/50968a4468ef4233ed78cd7c3de230dd1d61a56b/Qwen3-0.6B-Q4_K_M.gguf ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a model.gguf
if [ ! -x llama/llama-server ]; then
  get https://github.com/ggml-org/llama.cpp/releases/download/b13731/llama-b13731-bin-ubuntu-arm64.tar.gz 35fa51d9c432f9ac6ba00c3d5b3a93de55e0c83c0edb59970944ca31677ecc11 llama.tar.gz
  mkdir -p llama; tar xzf llama.tar.gz -C llama --strip-components=1; rm llama.tar.gz
fi
REMOTE
pi 'cat > ~/.config/systemd/user/agentos-ai.service && systemctl --user daemon-reload && systemctl --user enable --quiet agentos-ai && systemctl --user restart agentos-ai && sleep 2 && systemctl --user is-active agentos-ai && systemctl --user try-restart agentos' < agentos-ai.service
