#!/bin/sh
# Checks that a tag can be released, before an hour of compilation: it must match the
# version of Cargo.toml, and the changelog must describe it (it becomes the release
# notes).
#
# Usage: scripts/check-release.sh v1.2.3
set -eu
cd "$(dirname "$0")/.."
version="${1#v}"
# The first `version` of the file is that of the package.
declared=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
if [ "$version" != "$declared" ]; then
    echo "tag $1 does not match version $declared of Cargo.toml" >&2
    exit 1
fi
if ! grep -qF "## [$version]" CHANGELOG.md; then
    echo "CHANGELOG.md has no section [$version]" >&2
    exit 1
fi
echo "Version $version can be released."
