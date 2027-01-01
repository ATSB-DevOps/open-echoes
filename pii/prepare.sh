#!/bin/sh
set -eu
# urchade/gliner_multi-v2.1 443d26d654e0324125a96bebd8e796c14ff2efe6
# microsoft/mdeberta-v3-base a0484667b22365f84929a935b5e50a51f71f159d
sums=$(realpath "$(dirname "$0")/SHA256SUMS")
target=$(realpath -m "$2")
mkdir "$target"
mkdir "$target/gliner_multi-v2.1" "$target/mdeberta-v3-base"
cp "$1/gliner_multi-v2.1/gliner_config.json" "$1/gliner_multi-v2.1/model.safetensors" "$target/gliner_multi-v2.1/"
for file in config.json generator_config.json tokenizer_config.json spm.model; do
    cp "$1/mdeberta-v3-base/$file" "$target/mdeberta-v3-base/"
done
cd "$target"
sha256sum -c "$sums"
mv gliner_multi-v2.1/model.safetensors .
sed "s|microsoft/mdeberta-v3-base|$target/mdeberta-v3-base|" gliner_multi-v2.1/gliner_config.json > gliner_config.json
