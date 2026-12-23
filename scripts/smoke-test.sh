#!/usr/bin/env bash
# Starts an executable for real and uses it like a browser would: page, login, API.
# Unit tests cannot tell whether the page was embedded or whether TLS works on a
# given system. Runs on Linux, macOS and Windows (Git Bash), without company data.
#
# Usage: scripts/smoke-test.sh path/to/taqqiq-explorer
set -euo pipefail
exe="$1"
port=18444
url="https://127.0.0.1:$port"
data="$(mktemp -d)"
server=""
# The server must not survive the test, however it ends.
# Waiting for it matters on Windows, where files in use cannot be deleted.
trap 'if [ -n "$server" ]; then kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; fi; rm -rf "$data" || true' EXIT

fail() { echo "FAILED: $1" >&2; cat "$data/log" >&2 || true; exit 1; }
# -k: the certificate is self-signed.
get() { curl -ksS --max-time 10 "$@"; }

"$exe" --version
# An empty file is a valid empty database: enough to start without any ERP file.
: > "$data/solune.db"
TAQQIQ_PASSWORD=smoke-test "$exe" --data "$data" user tester
"$exe" --data "$data" serve --port "$port" > "$data/log" 2>&1 &
server=$!

# The first start creates a certificate, which can take a moment.
for _ in $(seq 1 30); do
    if get -o /dev/null "$url/" 2>/dev/null; then break; fi
    sleep 1
done

# The page names its script; both must come from the executable itself.
script="$(get "$url/" | sed -n 's/.*src="\(\/assets\/[^"]*\.js\)".*/\1/p')"
[ -n "$script" ] || fail "the page is not embedded"
kind="$(get -o /dev/null -w '%{content_type}' "$url$script")"
case "$kind" in *javascript*) ;; *) fail "the script is served as '$kind'" ;; esac

[ "$(get -o /dev/null -w '%{http_code}' "$url/api/me")" = 401 ] || fail "the API is open without a session"
token="$(get -H 'Content-Type: application/json' -d '{"user":"tester","password":"smoke-test"}' "$url/api/login" \
    | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')"
[ -n "$token" ] || fail "login refused"
get -H "Authorization: Bearer $token" "$url/api/me" | grep -q tester || fail "the session is not accepted"
echo "Smoke test passed."
