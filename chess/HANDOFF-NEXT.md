# NEXT STEPS — start here in the new session

Companion to `chess/HANDOFF.md` (read that first for context and state).

---

## Step 0 — verify before trusting (5 minutes, non-negotiable)

```sh
cd /data/user/0/dev.lumen.app/files/projects/playground
export PATH="$PWD/.toolchain/rust/bin:$PATH"
export CARGO_HOME="$PWD/.toolchain/cargo"
export RUSTUP_HOME="$PWD/.toolchain/rustup"

cd chess/engine && cargo build --release && cargo test --release
cd ..
./engine/target/release/chessbot perft | grep -c OK       # expect 26
node chess/tactics.js --engine chess/engine/target/release/chessbot --nodes 20000 | tail -2
node chess/batch.js --tag base8 --report
```

Expected: 0 warnings, 12 tests, 26 perft OK, 11/12 tactics,
`n=117 score=72.2% CI[64.1,80.3]`.

If any of those differ, **stop and investigate** — do not build on a broken base.

---

## The three open questions, in priority order

### Q1. Does `StyleRetention` actually help or hurt? (BLOCKING)

This is unresolved and it gates all further style work. Current default is 8,
set on the strength of one n=30 run that showed 80% vs 75% at retention 0.

```sh
# retention 8 (current default)
node chess/batch.js --tag ret8 --games 300 --seconds 480 --concurrency 2

# retention 0
node chess/batch.js --tag ret0 --games 300 --seconds 480 --concurrency 2 \
  --engine-a /tmp/ret0.sh
```

Create `/tmp/ret0.sh` first:
```sh
#!/bin/sh
exec node /data/user/0/dev.lumen.app/files/projects/playground/chess/engines/with-options.js \
  --engine /data/user/0/dev.lumen.app/files/projects/playground/chess/engine/target/release/chessbot \
  --set StyleRetention=0 "$@"
```

Run each to completion across as many invocations as needed (`batch.js` resumes).
**n≥300 each.** Compare the confidence intervals — only claim a difference if
they do not overlap.

### Q2. Do the four reverted Phase A search changes actually help?

All four were discarded on n=4 noise and may have been correct. Re-test each
individually at n≥200, one at a time, keeping a control run:

1. log-scaled LMR table
2. reverse futility pruning (conservative margins — 85·depth was far too aggressive)
3. internal iterative deepening (**note: the first implementation clobbered
   `pv[ply]` by recursing into the same ply — fix that before retrying**)
4. history gravity

Budget: ~4 changes × 200 games ≈ 4 × 6 min at full clock, more if throttled.

### Q3. What does "cold, deep, calculative" actually mean, mechanically?

This is the hard one and deserves thought before code.

The user rejected the current output as not distinctive. Evaluation terms did not
fix it. The honest candidates:

**Option A — deepen the search honestly.** Our node-to-depth ratio versus
Stockfish was 38–40× on middlegame positions. Phase A improved depth 26% but did
not close that. Real work here: proper SEE everywhere, better move ordering,
a tuned LMR, aspiration tuning. This is the only lever that produces "sees
further", which is literally what the user asked for.

**Option B — change what a "good" position means at the root.** Instead of
always taking the highest-scoring move, among moves within N centipawns prefer
the one that maximises a long-term stability score. `styleband.js` already proves
this mechanism works (rank 0.076). What failed is that it is *invisible* — the
moves are different but not *legibly* different.

**Option C — accept that a single game cannot convey the style.** Restriction
shows up over hundreds of games, not in one. Communicate it with the viewer
(annotations showing opponent-mobility counts) rather than expecting it to be
felt.

**Recommendation:** A is the real answer to the literal request ("thinks more
steps ahead"), B is already built, C may be what the user actually needs to see.
Doing A is where the depth is; it deserves a proper attempt with good
measurement, which is now affordable.

---

## Infrastructure the user plans to add

The user is **planning a VM option in their own harness**. When that lands:

- `chess/batch.js` already resumes from JSONL, so preemption is cheap — spot
  instances are viable.
- Upload `tar czf chess.tar.gz --exclude=target --exclude=stockfish-19 --exclude=data chess/`
  (≈1.4 MB).
- **Do not pick Azure B-series `s` variants** — they are burstable with a 40%
  CPU baseline and will throttle exactly like this local box does. Use `*ms`
  (100% baseline) or D/F-series.
- Memory per concurrent game ≈ 250 MB (Stockfish loads a 109 MB NNUE per instance).
- The repo's git is broken (`fatal: bad object HEAD`), so transfer must be a
  tarball, not a clone. Fix git before any CI work.

---

## Known bugs / rough edges

| Issue | Status |
|---|---|
| `tactics.epd` "heavy pieces mate in two" lists `f1f7` but `g1g7` is also forced mate → scores a correct answer FAIL | cosmetic; suite reports 11/12 because of it |
| `sf-limit.js` wrapper occasionally returns `(none)`; `uci.js` correctly rejects it | worked around with retries in `batch.js`/`gen-game.js` |
| `StyleRetention` semantics changed mid-session | **the running default (8) has never been validated at n≥200** |
| `chess/exp/*` candidate builds are stale copies | rebuild before reusing |
| Game viewer serves one unremarkable drawn game | four other generated games were worse (bot at −14 and −10 pawns) |

---

## Files a new session should read, in order

1. `chess/HANDOFF.md` — this state, rules, machine quirks
2. `chess/HANDOFF-NEXT.md` — this file
3. `chess/STYLE-RESULTS.md` — the style metric design and the wrong-metric story
4. `chess/BUGS.txt` — bugs already fixed (so they are not re-introduced)
5. `chess/exp/RESULTS.md` — what was already tried and failed

---

## One-paragraph summary for the agent

> Rust chess engine (3.4k lines, 26/26 perft, 12 tests, 0 warnings) with a
> 7-weight runtime style layer. Beats Stockfish@1320 at 72.2% (n=117, CI
> [64.1,80.3]); loses badly to Stockfish@2250 (~13%). Style is measurably real
> (styleRank 0.076 vs 0.449 baseline) but the user says it is not *perceptible*
> and wants "cold, deep, calculative" play. Harness is solid and fast (12× speedup
> achieved; 200 games ≈ 6 min at full clock). The box throttles to 728–1586 MHz
> under load, so use fixed `--nodes` and `batch.js --seconds` with resume. The
> immediate blocking task is validating `StyleRetention=8` at n≥200. The strategic
> task is deciding whether to chase depth (Option A) or legibility (Option C).
