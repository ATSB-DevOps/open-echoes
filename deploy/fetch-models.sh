#!/usr/bin/env bash
# Downloads the two models of the name finder at fixed revisions and checks them. About 1.2 GB.
# Usage: deploy/fetch-models.sh [folder]      (default: ./models)
set -euo pipefail
sums=$(cd "$(dirname "$0")/../pii" && pwd)/SHA256SUMS
dir=${1:-models}
hf=https://huggingface.co
gliner=$hf/urchade/gliner_multi-v2.1/resolve/443d26d654e0324125a96bebd8e796c14ff2efe6
deberta=$hf/microsoft/mdeberta-v3-base/resolve/a0484667b22365f84929a935b5e50a51f71f159d
mkdir -p "$dir/gliner_multi-v2.1" "$dir/mdeberta-v3-base"
cd "$dir"
get() { [ -s "$1" ] || { curl -fL --retry 5 -o "$1.part" "$2" && mv "$1.part" "$1"; }; }
for f in gliner_config.json model.safetensors; do get "gliner_multi-v2.1/$f" "$gliner/$f"; done
for f in config.json generator_config.json spm.model tokenizer_config.json; do get "mdeberta-v3-base/$f" "$deberta/$f"; done
sha256sum -c "$sums" || { echo "A file does not match. Remove it and start again." >&2; exit 1; }
echo "Models are in $(pwd). Set ECHOES_MODELS=$(pwd) in .env."
