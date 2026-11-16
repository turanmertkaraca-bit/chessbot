#!/bin/sh
# Setup a fresh x86_64 Linux VM to run this project's experiments.
#
#   scp chess.tar.gz user@vm:~ && ssh user@vm 'sh setup-vm.sh'
#
# For Ubuntu 22.04/24.04 or Debian 12. Costs about 3 minutes.
set -e

echo "=== system packages ==="
sudo apt-get update -qq
sudo apt-get install -y -qq build-essential curl ca-certificates unzip tmux rsync

echo "=== node 18+ ==="
if ! command -v node >/dev/null 2>&1; then
  curl -fsSL https://deb.nodesource.com/setup_18.x | sudo -E bash - >/dev/null
  sudo apt-get install -y -qq nodejs
fi
node --version

echo "=== rust ==="
if ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
. "$HOME/.cargo/env"
cargo --version

echo "=== unpack project ==="
if [ -f chess.tar.gz ]; then
  tar xzf chess.tar.gz
fi
cd chess || { echo "chess/ not found — scp chess.tar.gz first"; exit 1; }

echo "=== stockfish (x86-64) ==="
if [ ! -x engines/stockfish-19 ]; then
  curl -fsSL -o /tmp/sf.tar \
    https://github.com/official-stockfish/Stockfish/releases/download/sf_19/stockfish-linux-x86-64-universal.tar.gz
  tar xzf /tmp/sf.tar -C /tmp
  cp /tmp/stockfish/stockfish-linux-x86-64-universal engines/stockfish-19
  chmod +x engines/stockfish-19
fi
printf 'uci\nquit\n' | ./engines/stockfish-19 | head -1

echo "=== build arbiter + engine ==="
(cd tools/arbiter && cargo build --release)
(cd engine && cargo build --release)

echo "=== verify (must all pass before trusting anything) ==="
./engine/target/release/chessbot perft | grep -c OK   # expect 26
node tactics.js --engine engine/target/release/chessbot --nodes 20000 | tail -2
node batch.js --tag smoke --report || true

echo
echo "=== ready ==="
echo "Run batches inside tmux so they survive disconnect:"
echo "  tmux new -s chess"
echo "  node chess/batch.js --tag <name> --games 500 --seconds 3600 --concurrency 3"
echo "  # detach: Ctrl-b then d ; reattach: tmux attach -t chess"
echo
echo "Pull results back with:"
echo "  rsync -av user@vm:~/chess/data/ ./chess/data/"
echo
echo "NOTE: concurrency 3 needs ~1 GB RAM. If the VM has 2 GB, use --concurrency 2."
echo "NOTE: choose a NON-burstable VM (Azure '*ms' or D/F series, AWS non-T*, GCP non-e2)."
echo "      Burstable instances have a CPU credit system and will throttle on"
echo "      sustained load — the same failure mode as the local dev box."
