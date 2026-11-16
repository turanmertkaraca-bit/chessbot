#!/bin/sh
# Run the Lichess bot. Requires LICHESS_TOKEN in the environment.
#
#   export LICHESS_TOKEN=lip_xxx      # never write this to a file
#   ./chess/lichess-bot.sh            # default 3000 nodes (~1100-1300 level)
#   ./chess/lichess-bot.sh --nodes 5000
cd "$(dirname "$0")/.." || exit 1
if [ -z "$LICHESS_TOKEN" ]; then
  echo "error: LICHESS_TOKEN is not set."
  echo "  Get one at https://lichess.org/account/oauth/token/create with the bot:play scope."
  echo "  Export it in the shell; do not write it to a file."
  exit 2
fi
exec node chess/lichess-bot.js "$@"
