#!/bin/bash
# Start-up of the combined image (Dockerfile.combined): BEN's CardBot on
# localhost for /lead and /play, then the seat service, which forwards those
# to it (BEN_URL). The container lives while both do: if either process
# exits, the other is stopped and the container exits with that status, so
# the orchestrator's restart policy brings both back together.
set -u

CARDBOT_PORT="${CARDBOT_PORT:-8085}"
export BEN_URL="${BEN_URL:-http://127.0.0.1:${CARDBOT_PORT}}"

cd /cardbot
# Loopback only: CardBot is reached through the seat service, never directly.
python3 cardbot_api.py --host 127.0.0.1 --port "$CARDBOT_PORT" &
cardbot=$!

# CardBot loads in about a second; wait for GET / (up to 60 s) so the first
# /lead is not a 502. The seat service itself starts in well under a second.
for _ in $(seq 1 120); do
    if wget -q -O /dev/null "http://127.0.0.1:${CARDBOT_PORT}/"; then
        break
    fi
    if ! kill -0 "$cardbot" 2>/dev/null; then
        echo "cardbot exited during start-up" >&2
        wait "$cardbot"
        exit $?
    fi
    sleep 0.5
done

cd /app
/app/rusty-seat-service &
seat=$!

trap 'kill -TERM "$cardbot" "$seat" 2>/dev/null' TERM INT
wait -n "$cardbot" "$seat"
status=$?
kill -TERM "$cardbot" "$seat" 2>/dev/null
wait
exit "$status"
