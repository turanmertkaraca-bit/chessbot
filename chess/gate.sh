#!/bin/sh
# gate.sh -- the verification gate. Run this BEFORE and AFTER any change.
#
# Prints one line per check and a PASS/FAIL summary. Exits non-zero on failure,
# so it can be used in a loop or before a long batch.
#
#   ./chess/gate.sh            # normal
#   ./chess/gate.sh --fast     # skip the slow tactics run
set -e
cd "$(dirname "$0")/.." || exit 1
ROOT=$(pwd)
export PATH="$ROOT/.toolchain/rust/bin:$PATH"
export CARGO_HOME="$ROOT/.toolchain/cargo"
export RUSTUP_HOME="$ROOT/.toolchain/rustup"
ENGINE="$ROOT/chess/engine/target/release/chessbot"
FAIL=0
note() { printf '%-34s %s\n' "$1" "$2"; }

# 1. build, zero warnings
#
# BUILD FAILURE MUST BE CAUGHT SEPARATELY FROM WARNINGS. During development a
# compile error was masked by `cargo build | grep -c '^warning'` returning 0 while
# an old binary sat on disk -- several measurements silently ran against stale
# code. Check the exit status, then the warning count.
BUILD_OUT=$(cd chess/engine && cargo build --release 2>&1)
BUILD_RC=$?
if [ "$BUILD_RC" -ne 0 ]; then
  note "build" "FAILED (see below)"; echo "$BUILD_OUT" | grep -E '^error' | head -5; FAIL=1
else
  W=$(echo "$BUILD_OUT" | grep -c '^warning' || true)
  if [ "$W" -eq 0 ]; then note "build warnings" "0 OK"; else note "build warnings" "$W FAIL"; FAIL=1; fi
fi

# 2. unit tests
#    17 as of the PST-orientation + capture-generator regression tests (advanced_pawn_beats_home_pawn,
#    eval_is_colour_symmetric). Keep this number exact: a test that silently stops
#    being collected is worse than no test.
T=$( (cd chess/engine && cargo test --release 2>&1) | grep -o '[0-9]* passed' | head -1 | cut -d' ' -f1)
if [ "$T" = "18" ]; then note "unit tests" "18 OK"; else note "unit tests" "${T:-?} FAIL (expected 18)"; FAIL=1; fi

# 3. perft
P=$("$ENGINE" perft 2>&1 | grep -c OK)
if [ "$P" -eq 26 ]; then note "perft" "26 OK"; else note "perft" "$P FAIL"; FAIL=1; fi

# 4. tactics guardrail (the curated 12; must stay 12/12)
C=$(node chess/tactics.js --engine "$ENGINE" --nodes 20000 2>&1 | tail -1)
case "$C" in
  *"12/12"*) note "tactics.epd" "12/12 OK" ;;
  *) note "tactics.epd" "$C FAIL"; FAIL=1 ;;
esac

# 5. EPD audit -- a suite with ambiguous or decided positions marks correct play
#    as FAIL. The curated 12-position suite has 5 such defects, which is why it
#    was a weak guardrail; audits are checked on the GENERATED suite only.
if [ "$1" != "--fast" ]; then
  A=$(node chess/epd-audit.js --epd chess/tactics2.epd 2>/dev/null | grep -o '"problems": [0-9]*' | grep -o '[0-9]*')
  if [ "$A" = "0" ]; then note "epd audit (tactics2)" "0 problems OK"; else note "epd audit (tactics2)" "${A:-?} problems FAIL"; FAIL=1; fi
fi

# 6. extended suite -- a ladder, not a threshold, because the score is
#    node-budget dependent and a single number hides regressions.
if [ "$1" != "--fast" ]; then
  E=$(node chess/tactics.js --engine "$ENGINE" --nodes 20000 --epd chess/tactics2.epd --min 0 2>&1 | tail -1)
  case "$E" in
    *"5"[0-9]"/84"*|*"6"[0-9]"/84"*|*"7"[0-9]"/84"*|*"8"[0-9]"/84"*) note "tactics2.epd (84)" "$E OK" ;;
    *) note "tactics2.epd (84)" "$E FAIL (<50)"; FAIL=1 ;;
  esac
fi

echo '---'
if [ "$FAIL" -eq 0 ]; then echo "GATE: PASS"; else echo "GATE: FAIL"; exit 1; fi
