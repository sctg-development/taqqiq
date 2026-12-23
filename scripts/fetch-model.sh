#!/bin/sh
# Downloads the embedding model used by the free-text search (135 MB) into the data
# directory. The model stays outside the executable, which would otherwise weigh six
# times more. For a computer without Internet access, copy the two files instead.
#
# Usage: scripts/fetch-model.sh [data directory]
#
# Model: multilingual-e5-small (Microsoft, MIT licence), ONNX version with 8-bit
# weights. The revision is pinned: vectors from two versions are not comparable.
set -eu
target="${1:-data}/model"
base=https://huggingface.co/Xenova/multilingual-e5-small/resolve/761b726dd34fb83930e26aab4e9ac3899aa1fa78
mkdir -p "$target"
curl -fsSL "$base/onnx/model_int8.onnx" -o "$target/model.onnx.part"
curl -fsSL "$base/tokenizer.json" -o "$target/tokenizer.json.part"

# Checked before the final names are given, so that a damaged or tampered file is
# never loaded.
# macOS has shasum, small Linux images only sha256sum.
sum=$(command -v sha256sum || echo "shasum -a 256")
(cd "$target" && $sum -c - <<SUMS
4d24e2bc01a447951524466ef533e52944bf48509e6552810bcee1a2711cb02c  model.onnx.part
0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39  tokenizer.json.part
SUMS
)
mv "$target/model.onnx.part" "$target/model.onnx"
mv "$target/tokenizer.json.part" "$target/tokenizer.json"
echo "Model installed. A database never indexed also needs: taqqiq-explorer index"
