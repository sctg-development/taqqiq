#!/bin/sh
# Checks that a tag can be released, before an hour of compilation: it must match the
# version of Cargo.toml and of the Helm chart, and the changelog must describe it (it
# becomes the release notes). The chart uses its version to find the Docker image and the
# encrypted database, so a mismatch would only be discovered on a cluster.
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
chart=charts/taqqiq-explorer
if ! grep -qx "version: $version" $chart/Chart.yaml || ! grep -qx "appVersion: \"$version\"" $chart/Chart.yaml; then
    echo "version and appVersion of $chart/Chart.yaml must be $version" >&2
    exit 1
fi
# The chart would refuse a database encrypted again without updating its checksum.
sum=$(openssl dgst -sha256 -r _sensitive_datas_project/solune.db.xz.enc | cut -d' ' -f1)
if ! grep -q "sha256: \"$sum\"" $chart/values.yaml; then
    echo "values.yaml does not have the checksum of the encrypted database" >&2
    exit 1
fi
echo "Version $version can be released."
