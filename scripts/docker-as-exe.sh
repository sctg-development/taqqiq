#!/bin/sh
# Runs the Docker image as if it were the executable, so that smoke-test.sh can check
# both in the same way. Only used by the rehearsal of the release workflow.
#
# The --data option is dropped, as the image has its own. The "smoke" volume keeps the
# account created by one container for the next, and the host's network makes the
# server reachable on the loopback address.
set -eu
if [ "$1" = --data ]; then shift 2; fi
exec docker run --rm --network host -e TAQQIQ_PASSWORD -v smoke:/data taqqiq-explorer:rehearsal "$@"
