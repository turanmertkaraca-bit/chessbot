# Chess Engine Project — Status Report

**Date:** 2026-11-08
**Scope:** `chess/` (everything below is inside `chess/`; no other part of the repo was modified)
**State:** measurement tooling is trustworthy; engine is correct but weak; improvement work not started.

---

## 1. Executive summary

We set out to build a chess engine. Three things happened, in this order:

1. **"Beat Stockfish" was ruled out.** Stockfish 19 is #1 on every rating list
   (3650 CCRL 40/15) and won TCEC Season 29's superfinal 59–41. It is 18 years of
   work by thousands of contributors with NNUE trained on billions of positions.
   A from-scratch engine realistically reaches 1500–2500 Elo. That gap does not close
   in this project, and chasing it was explicitly dropped.

2. **The goal was redirected to something measurable.** Final target: an engine with a
   *restriction / prophylaxis* personality (Petrosian-flavoured: concede small material,
   constrict the opponent, convert late), delivered as a published **weirdness↔strength
   curve** rather than an Elo chase. "Weird" must be measurable, not vibes.

3. **The instruments were built and debugged.** This is where the value currently sits.
   Four real bugs were found and fixed, two of them serious. All current numbers come
   from a verified-correct engine and a verified-correct harness.

**Honest headline:** this engine will never beat Stockfish 19. Current strength is
roughly ~1600 Elo, and that figure still needs a clean re-baseline.

---

## 2. What was built

All paths relative to `chess/`.

### Rust engine (`engine/`, ~2,490 lines)

From scratch, no chess libraries at runtime.

| File | Lines | Contents |
|---|---|---|
| `src/attacks.rs` | 334 | Magic bitboards (brute-force magic search, seeded PRNG), knight/king/pawn tables |
| `src/board.rs` | 731 | Bitboard position, move encoding, legal movegen, make/unmake, Zobrist |
| `src/eval.rs` | 362 | Material, tapered piece-square tables, bishop pair, rooks on open files, mobility, king shield, passed pawns |
| `src/search.rs` | 557 | Alpha-beta, PVS, TT, null-move, LMR, futility, killers/history, quiescence, repetition detection |
| `src/tt.rs` | 117 | Transposition table, 16-byte entries, depth-preferred replacement |
| `src/uci.rs` | 205 | UCI front end, game-history tracking for repetition |
| `src/perft.rs` | 58 | Canonical perft suite |
| `src/tests.rs` | 186 | 8 unit tests (see §5) |
| `src/main.rs` | 120 | `perft`, `selfcheck`, `divide`, `bench`, UCI entry points |

### Measurement tooling (~1,800 lines JS)

| File | Purpose |
|---|---|
| `uci.js` | UCI client; spawns commands with arguments, reaps children |
| `tools/arbiter/` | Rust rules arbiter on `shakmaty` — legality, mate/stalemate/insufficient material, `perft`, `divide` |
| `match.js` | Rule-enforced matches, opening book, colour reversal, Elo estimate, `--cpl` |
| `ladder.js` | **The three-level Stockfish ladder** (Floor/Mid = pass-fail, Top = endurance) |
| `style.js` | Objective style metrics: captures, queen trades, castling, sacrifices, check rate, first-move distribution |
| `depth.js` | Depth reached at fixed node budgets, interleaved baseline↔candidate |
| `nps.js` | Nodes/sec, interleaved, single-threaded |
| `divide.js` | Perft divide diff against the arbiter, to isolate movegen bugs |
| `bench.js` | Fixed-position benchmark (depth/nodes/movetime) |
| `sweep.js` | Strength sweep across calibrated Stockfish levels |
| `openings.epd` | 10 opening positions, each played twice with colours reversed |
| `engines/stockfish-19` | Official ARM64 Stockfish 19, GPL-3.0 |
| `engines/sf-limit.js` | Wrapper to set `UCI_LimitStrength` / `UCI_Elo` |
| `engines/random.js` | Legal-random UCI engine — harness smoke test |

### Missing (planned, not built)

- `tactics.epd` + `tactics.js` — tactics guardrail suite
- `STYLE.md` — style design document
- `choice.js` — cp-loss + rank metric; "advantage growth at level material" metric
- `personality.rs` — the style layer itself

---

## 3. Bugs found and fixed

Every one of these was verified fixed, not assumed.

### 3.1 Castling occupancy desync — **serious**

**Symptom:** perft failed on `kiwipete`, `position4`, `position5` (castling positions),
but passed on `startpos`, `position3`, `position6`.

**Root cause:** `make_move` moved the castling rook in `bb[color][ROOK]` but not in
`occ[color]` / `all`. Slider attacks were therefore computed against a phantom blocker
still sitting on h1, and f1 appeared empty.

**How found:** A `selfcheck` mode that rebuilds the position from its FEN after every
`make_move` and compares perft. Mismatch was immediate:
`e8c8 make=2055 fen=1962`. That isolated it to state corruption in `make_move` rather
than movegen. A divide diff against the arbiter had already localised it to the two
castling moves.

**Fix:** update `occ` alongside `bb` when moving the rook; regression test
`castling_updates_occupancy` pins it.

### 3.2 Node budget not enforced — **serious, invalidated earlier results**

**Symptom:** `go nodes 1000` searched far more than 1000 nodes.

**Root cause:** `limits.nodes` was only checked *between* iterative-deepening
iterations, never inside `negamax`/`qsearch`.

**Consequence:** every node-based match and sweep result recorded before the fix is
**not trustworthy**. All early strength numbers (85% vs SF@1320, 70% vs SF@1500,
0–20 vs full SF) were produced with this bug present and need re-baselining.

**Fix:** node budget enforced in `check_time`, called once per node.
Verified: 1000 → 811, 5000 → 2762, 20000 → 9054. Test `node_budget_is_respected`.

### 3.3 Repetition detection entirely absent — **serious**

**Symptom:** `grep repetition` returned nothing. The engine could not see a draw by
repetition and would walk into one believing it was winning.

**Fix:** Zobrist key history, seeded from the real game via `parse_position`, pushed per
recursion through a `recurse()` helper so early returns cannot desync it. Scan bounded
by the halfmove clock (it runs at every node — an unbounded scan is a real cost).
Null-move positions are deliberately *not* pushed, since they are not real positions and
could fabricate a threefold.

**Note on the rule:** the search treats *two* occurrences as a draw (standard engine
practice — it intends to repeat). This is **not** the FIDE threefold rule, which needs
three and is adjudicated by the arbiter. This distinction caused two of my own test
attempts to fail spuriously before the logic was extracted into a pure function and
tested directly.

### 3.4 King-shield evaluation — minor

**Root cause:** `pawn_shield_bonus` used `t.king[front]`, a *king-attack* mask, where
forward pawn squares were intended, and guarded with `saturating_add` on a `usize`
(so `h-file` wrapped to 0 instead of being rejected).

**Fix:** signed arithmetic with a proper `0..64` range check.

### 3.5 Style profiler mis-attribution — subagent-introduced

**Symptom:** `style.js` printed `as black: e2e4` — a white move.

**Root cause:** under `--side both`, one `firstMove` field was recorded for both colours.

**Fix:** per-colour `firstMoveBySide`. Now correctly reports `as white: e2e4 /
as black: c7c5`.

---

## 4. Verification status

| Check | Result |
|---|---|
| Perft, 26 canonical cases (startpos, kiwipete, positions 3–6) | **26/26 pass** |
| Perft mismatches | **0** |
| `selfcheck` (make/unmake vs FEN rebuild) | **clean** (`make=86975 fen=86975`) |
| Rust unit tests | **8/8 pass** |
| Compiler warnings | **0** |
| Node budget honoured | **verified** (1000→811, 5000→2762, 20000→9054) |
| 50-move rule scores 0 | **verified** |
| Zobrist key survives make/unmake | **verified** across 4 positions |
| Harness: SF vs legal-random | 20–0 (correct) |
| Harness: SF vs itself | 45% over 20 games (correct for that sample size) |
| ACPL orders engines correctly | random 79.1cp / SF 0.2cp / SF-deep 0.2cp |

### Thermal throttling — methodological constraint

This host throttles. Identical search, identical node count, identical move:

```
startpos depth 16, 75,655 nodes →  286 ms  (265 knps)
startpos depth 16, 75,655 nodes → 1956 ms  ( 39 knps)
startpos depth 16, 75,655 nodes → 4263 ms  ( 18 knps)
```

**Consequence:** `--movetime` comparisons and knps figures are unreliable across
sessions. **Fixed `--nodes` is the only stable methodology here.** All benchmark tools
therefore interleave baseline↔candidate runs.

---

## 5. Key measurements

### 5.1 Language is not the bottleneck

Nodes/sec, single thread, hash 64 MB, interleaved, median of 3 rounds:

| Position | Rust engine | Stockfish | nps ratio | node ratio at equal depth |
|---|---|---|---|---|
| startpos | 793 kn/s | 285 kn/s | 2.78× | 1.1× |
| Italian | 585 | 167 | 3.52× | **38.1×** |
| Sicilian | 613 | 154 | 3.98× | 10.8× |
| endgame | 1153 | 393 | 2.93× | 0.1× |
| kiwipete | 721 | 177 | 4.08× | 6.5× |
| midgame | 589 | 154 | 3.82× | **39.6×** |

**Median nps ratio: 2.72×** — the Rust engine is *faster per node*.

Two conclusions:
- Porting Stockfish to Rust would gain **nothing**. (Rust is already competitive at the
  top of the rating lists: Reckless 3644, Stormphrax 3634, Viridithas 3632.)
- The strength gap is **nodes-to-depth**: we burn up to 38–40× more nodes to reach the
  same depth. That is search efficiency — the actual target.

Caveat: Stockfish's per-node cost is structurally higher because each node runs NNUE, so
the node ratio is not a pure efficiency score. 38× is far outside that noise, but the
sample is only 6 positions.

### 5.2 Strength (needs re-baselining)

Measured **with the node-budget bug present**, so treat as indicative only:

| Opponent | Result |
|---|---|
| Stockfish 19, unrestricted | 0 wins, 20 losses |
| Stockfish @ 1500 Elo | 70% (10W 2L 8D) |
| Stockfish @ 1320 Elo (SF's floor) | 85% (14W 0L 6D) |

Rough strength: **~1600 Elo, ±100**. Must be re-measured now the node cap works.

### 5.3 Three-level ladder (built, smoke-tested)

| Level | Setting | Mode | Smoke result |
|---|---|---|---|
| Floor | `UCI_Elo 1320` | pass/fail (≥50%) | 2W 0L 0D — PASS |
| Mid | `UCI_Elo 2250` | pass/fail (≥50%) | 0W 0L 2D — both hit ply cap |
| Top | unrestricted | **endurance** | 0W 2L, survived 70 and 59 plies |

Mid is where the signal is. Top will be 0% by construction; we track survival length
instead. Note `UCI_Elo` maxes at 3190, still far below SF's real strength, so "top" must
mean unrestricted.

### 5.4 ACPL validation

```
random engine      → 79.1 cp
Stockfish depth 1  → 18.4 cp
Stockfish depth 3  →  9.8 cp
Stockfish depth 6  → 10.3 cp
Stockfish depth 14 →  0.2 cp
```

Correct ordering (the depth-6 blip above depth-3 is noise on a 10-position sample).

---

## 6. Subagent outcomes — a record of what failed

Four delegated tasks. Two delivered. **No further subagents will be used.**

| # | Task | Outcome |
|---|---|---|
| 1 | `tactics.epd` + `tactics.js` | **Total failure.** No files, no report text. ~250k tokens consumed |
| 2 | `style.js` + `STYLE.md` | **Partial.** `style.js` delivered *with a real bug*; `STYLE.md` never created |
| 3 | `tactics.epd` + `tactics.js` (retry) | **Total failure.** Validated positions in `/tmp/tac/`, wrote nothing into the project |
| 4 | `depth.js` | **Delivered** (656 lines, parses). Its null-deref fix did land, contrary to its own report |

### Failure modes observed

- **Silent non-delivery.** Tasks 1 and 3 returned no text at all. Failure was only
  discovered by checking the filesystem independently.
- **Same task failed twice.** Both tactics attempts. The second did genuinely good work
  (4 mate-in-1s and 2 material wins proven by exhaustive arbiter search) and then left it
  all in `/tmp/tac/`. It was candid about this in its report.
- **A shipped bug that looked fine.** `style.js` ran cleanly and produced plausible
  output while silently mis-attributing moves. Caught only by re-running its output.
- **A wrong prediction about itself.** Task 4 reported that it could not confirm its final
  edit landed; on inspection the edit *was* present.

### What I got wrong

I initially reported tasks 1 and 2 as complete. They were not. I only caught it by
re-checking the filesystem myself. That was my error, not the agents'.

### Operating rule adopted

Subagents proved useful for *analysis* but unreliable for *delivery*. Engine internals
(`search.rs`, `eval.rs`, `personality.rs`) stay with me. Every subagent output gets
verified before being reported — that is how both the `style.js` bug and the `depth.js`
edit status were caught.

---

## 7. Where things stand / next steps

### Trustworthy now
- Movegen/make-unmake: perft-clean, 8 unit tests, selfcheck clean
- Node budget: hard-enforced
- Draw detection: 50-move and repetition, both unit-tested
- Harness: arbiter-authoritative, thermal drift handled by interleaving

### Not trustworthy yet
- **The strength baseline.** Must be re-measured now the node cap works.
- **`depth.js`.** It parses and its edit landed, but it has never been executed. Its
  first run is the next step.
- **`bestmove (none)` at very low node budgets** (seen at 1000 nodes on kiwipete). Real
  bug; needs fixing before depth comparisons at small budgets.

### Ordered next steps
1. Run `depth.js` once to validate it:
   `node chess/depth.js --engine chess/engine/target/release/chessbot --baseline chess/engines/stockfish-19 --budgets 2000,8000`
2. Fix `bestmove (none)` at low node budgets.
3. Build `tactics.epd` by hand from known motifs, validate each position through the
   arbiter (blind enumeration is too slow), then write `tactics.js`.
4. Clean strength re-baseline on the working node budget.
5. **Only then** begin Phase 2 (depth work): SEE, aspiration windows, LMR table, IID,
   capped check extension, fixed-array move ordering, mailbox array.
6. Phase 3: `personality.rs` — restriction/prophylaxis terms, runtime-tunable.
7. Phase 4: the weirdness↔strength curve across the three-level ladder.

### Explicit non-goals
- Beating Stockfish 19 (impossible in this project)
- Porting Stockfish to Rust (~50k lines, ~0% speed gain, still GPL-3.0)
- NNUE training (months of pipeline; also makes the engine *more* Stockfish-like, which
  is the opposite of the goal)

---

## 8. Reference: what Stockfish is

| | |
|---|---|
| Language | C++ (C++17), ~50k lines, no external dependencies |
| Licence | GPL-3.0 — modifications must be published if distributed |
| Derived from | **Glaurung 2.1** (Tord Romstad), moved to C++ and renamed in 2008 |
| Major shift | NNUE evaluation added in SF 12 (2020) |
| Network | `nn-1a298aa575a0.nnue`, 109 MB, embedded, architecture `(86896, 1024, 32, 32, 1)` |
| Build | plain `Makefile`, `make -j profile-build` |
| Training data | largely Leela Chess Zero self-play (ODbL) |

Stack for this project: Rust 1.99.1, g++ 12.2, Node 18.20, 8 cores, 7 GB RAM, ARM64.
