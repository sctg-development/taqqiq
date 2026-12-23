#!/usr/bin/env bash
# Checks that encrypt-database.sh and load-database.sh understand each other, and that
# the second one refuses a wrong key or an unexpected file. Uses invented content and
# no network. Needs sha256sum (Linux; `brew install coreutils` on macOS).
set -euo pipefail
cd "$(dirname "$0")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/ok" "$work/bad"
head -c 300000 /dev/urandom > "$work/source.db"
printf 'database:\n  sha256: ""\n' > "$work/values.yaml"

DATABASE_KEY=right OUT="$work/db.enc" VALUES="$work/values.yaml" ./encrypt-database.sh "$work/source.db" > /dev/null
sum="$(sed -n 's/^  sha256: "\(.*\)"$/\1/p' "$work/values.yaml")"
[ ${#sum} = 64 ] || { echo "FAILED: the checksum is not written in the chart" >&2; exit 1; }

# curl also reads local files, which avoids starting a web server.
export DATABASE_URL="file://$work/db.enc"
DATABASE_KEY=right DATABASE_SHA256="$sum" ./load-database.sh "$work/ok" > /dev/null
cmp "$work/source.db" "$work/ok/solune.db"

# Each refusal must also leave no database behind, or a server would open it.
if DATABASE_KEY=wrong DATABASE_SHA256="$sum" ./load-database.sh "$work/bad" 2> /dev/null; then exit 1; fi
if DATABASE_KEY=right DATABASE_SHA256="${sum//[0-9]/0}" ./load-database.sh "$work/bad" 2> /dev/null; then exit 1; fi
[ ! -e "$work/bad/solune.db" ]
echo "Database encryption test passed."
