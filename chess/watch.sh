#!/bin/sh
# Start the game viewer in the foreground. Ctrl-C to stop.
#
#   ./chess/watch.sh [port]
#
# Then open the printed address on your phone (same wifi).
cd "$(dirname "$0")/.." || exit 1
PORT="${1:-8080}"
exec node chess/server.js --port "$PORT"
