#!/bin/sh
# Downloads and decrypts a database made by encrypt-database.sh. Part of the Docker
# image, where it prepares a server without persistent storage before it starts.
#
# Usage: load-database.sh DIRECTORY
# Environment: DATABASE_URL, DATABASE_KEY and, strongly advised, DATABASE_SHA256.
# The database only gets its final name once complete, so that a server never opens a
# damaged one.
set -eu
target="$1/solune.db"
: "${DATABASE_URL:?missing}" "${DATABASE_KEY:?missing}"
export DATABASE_KEY

# A new node may start before its network is ready, hence the insistence.
curl -fsSL --retry 8 --retry-all-errors --max-time 600 "$DATABASE_URL" -o "$target.enc"
if [ -n "${DATABASE_SHA256:-}" ]; then
    echo "$DATABASE_SHA256  $target.enc" | sha256sum -c - > /dev/null || {
        echo "the file is not the expected one (checksum)" >&2
        exit 1
    }
else
    echo "warning: no DATABASE_SHA256, the origin of the file is not checked" >&2
fi

# xz checks the integrity of its content, so it also detects a wrong key.
if ! openssl enc -d -aes-256-cbc -pbkdf2 -iter 100000 -pass env:DATABASE_KEY -in "$target.enc" 2> /dev/null \
    | xz -dc > "$target.part" 2> /dev/null; then
    echo "decryption failed: wrong key, or damaged file" >&2
    rm -f "$target.part"
    exit 1
fi
rm "$target.enc"
mv "$target.part" "$target"
echo "database ready"
