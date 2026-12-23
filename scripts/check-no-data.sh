#!/bin/sh
# Refuses company data and secrets among the files tracked by Git. The repository is
# public, and what was published once cannot be taken back. Used by the continuous
# integration; run it before a commit too.
#
# Exit status: 0 if nothing was found, 1 otherwise with the list of files.
set -eu
cd "$(dirname "$0")/.."

# By name: ERP files, databases, exports, keys. Clear-text archives of the
# _sensitive_datas toolkit too, but not their encrypted version (.enc).
found=$(git ls-files | grep -iE '\.(nx1|db|db-wal|sql\.gz|csv\.gz|pem|key|tar\.xz)$|(^|/)\.env(\..*)?$|^(data|private)/' || true)

# By content: the ERP's files start with "NX!", whatever their name.
for file in $(git ls-files -- ':!:web/package-lock.json' ':!:Cargo.lock' ':!:_sensitive_datas'); do
    if [ -f "$file" ] && [ "$(head -c 3 "$file" | tr -d '\000')" = 'NX!' ]; then
        found="$found $file"
    fi
done

if [ -n "$found" ]; then
    echo "These files must not be published:" >&2
    echo "$found" >&2
    exit 1
fi
echo "No company data found."
