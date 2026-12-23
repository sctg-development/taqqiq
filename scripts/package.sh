#!/usr/bin/env bash
# Puts an executable in its release archive, with its checksum.
#
# Usage: scripts/package.sh EXECUTABLE VERSION TARGET OUT_DIR
# Writes OUT_DIR/taqqiq-explorer-VERSION-TARGET.tar.xz (.zip for Windows, which opens
# it without extra software) and the same name followed by .sha256.
# Prints the path of the archive.
set -euo pipefail
exe="$1"
base="taqqiq-explorer-$2-$3"
mkdir -p "$4"
out="$(cd "$4" && pwd)"
root="$(cd "$(dirname "$0")/.." && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

# A single top-level directory, so that extracting never scatters files.
mkdir "$stage/$base"
cp "$exe" "$root/LICENSE" "$root/README.md" "$root/CHANGELOG.md" "$root/scripts/fetch-model.sh" "$stage/$base/"
case "$3" in
    *windows*)
        archive="$base.zip"
        # 7-Zip is a Windows program: it needs a Windows path.
        (cd "$stage" && 7z a -tzip -bd "$(cygpath -w "$out")\\$archive" "$base" > /dev/null) ;;
    *)
        archive="$base.tar.xz"
        tar -C "$stage" -cf - "$base" | xz -9 > "$out/$archive" ;;
esac

# Linux and Git Bash have sha256sum, macOS has shasum; same output format.
sum="$(command -v sha256sum || true)"
(cd "$out" && ${sum:-shasum -a 256} "$archive" > "$archive.sha256")
echo "$out/$archive"
