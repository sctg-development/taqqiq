#!/usr/bin/env bash
# Encrypts a converted database, for deployments that download it (see
# load-database.sh and charts/). Same cipher and parameters as the _sensitive_datas
# toolkit, in a separate file: a server then receives this database only, not the
# whole backup.
#
# Usage: scripts/encrypt-database.sh [data/solune.db]
# The key is DATABASE_KEY, from the environment or else from the .env file. Without it,
# CRYPTOKEN is used, but then the cluster holds the key of the whole backup.
# Then commit the encrypted file and the chart, whose checksum is updated.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
source="${1:-$root/data/solune.db}"
# Both can be changed by the tests, which must not touch the published files.
out="${OUT:-$root/_sensitive_datas_project/solune.db.xz.enc}"
values="${VALUES:-$root/charts/taqqiq-explorer/values.yaml}"

if [ -z "${DATABASE_KEY:-}" ] && [ -f "$root/.env" ]; then
    # shellcheck source=/dev/null
    . "$root/.env"
    DATABASE_KEY="${DATABASE_KEY:-${CRYPTOKEN:-}}"
fi
[ -n "${DATABASE_KEY:-}" ] || { echo "no key: set DATABASE_KEY" >&2; exit 1; }
# Recent changes may still be in the journal, which is not copied.
if [ -s "$source-wal" ]; then
    echo "$source is in use or was not closed properly: stop the server first" >&2
    exit 1
fi

# Through the environment: a key on the command line shows up in the process list.
export DATABASE_KEY
xz -T0 -6 -c "$source" | openssl enc -aes-256-cbc -salt -pbkdf2 -iter 100000 -pass env:DATABASE_KEY -out "$out.part"
mv "$out.part" "$out"
sum="$(openssl dgst -sha256 -r "$out" | cut -d' ' -f1)"
# The chart refuses any other file, whoever controls the address it is loaded from.
sed -i.bak -E "s/^(  sha256: ).*/\1\"$sum\"/" "$values" && rm "$values.bak"
echo "$out: $sum"
