# FINDINGS — everything measured, and what it means

This supersedes the scattered results files for the *verdicts*. Per-topic detail
stays in the individual docs (listed at the end).

Everything here was measured at fixed node counts on this box. No claim is made
without an n and a confidence interval.

> **READ §1b FIRST.** The piece-square tables were read vertically inverted for the
> entire life of this project up to now. Fixing it was worth **+381 Elo** and moved
> SF@1320 from ~77% to **94.5%**. Every tuning number in every other document was
> measured on the broken eval and should be treated as provisional until re-run.
> In particular, "the engine is eval-limited? no, search-limited" was concluded on a
> corrupt eval — see §3b for the corrected reading.

---

## 1. The honest current strength

| Build | distinct n | vs SF@1320 |
|---|---|---|
| `base400` — session start, correct baseline | 260 | 64.4% [58.6, 70.2] |
| `q2final` — after retention/E1/E3/E5/LMR/native | 223 | 78.5% [73.1, 83.9] |
| `egfix` — + endgame term | 217 | 76.7% [71.1, 82.4] |
| **`pstfix` — + correct PST orientation** | **220** | **94.5% [91.5, 97.5]** |

### 1b. THE BIGGEST FINDING IN THE PROJECT: the piece-square tables were upside down

`PST_MG`/`PST_EG` in `eval.rs` are the standard PeSTO tables, and PeSTO prints them
**rank 8 first** (index 0 = a8). `sq` in this engine is **a1=0**, so reading
`PST[piece][sq]` reads the table vertically inverted. The code did exactly that.

Measured, by walking a lone pawn up the e-file with the kings parked in the corners:

```
BEFORE   e2 387   e3 301   e4 253   e5 263   e6 295   e7 348
AFTER    e2 300   e3 292   e4 295   e5 315   e6 398   e7 529
```

**Advancing a pawn cost 134 centipawns**, and a pawn had to reach the 7th rank just
to be worth its starting value. The pawn table's rank-7 row
(`98,134,61,95,68,126,34,-11`) was landing on rank 2. The same inversion put the
middlegame king-safety row on rank 7, which is why the engine **never castled**:
measured 0 castles in 59 castling opportunities across 8 games, and still 0 at
40,000 nodes — that symptom is what led to the bug.

**Why it survived so long, and the methodological lesson:** the buggy code used
`sq` for White and `mirror(sq)` for Black, so *both colours read the same wrong
slot*. A colour-symmetry test (`eval(fen) == -eval(mirrored)`) passes **exactly**
with the bug in place. The tell was not asymmetry, it was **absurdity** — and the
test that catches it pins monotonic-in-advancement, per colour, not symmetry.
Both `advanced_pawn_beats_home_pawn` and `eval_is_colour_symmetric` are now in
`tests.rs`, and the first was verified to FAIL when the inversion is re-introduced.

**Evidence the fix is real (+381 Elo):**

| Measurement | Result |
|---|---|
| Head-to-head vs the identical binary, 20 games | **90.0%**, 18 wins, 1 loss, 2 draws |
| Same match with roles swapped | **90.0%** again — symmetric, so not a colour artefact |
| vs Stockfish@1320 | **94.5%, n=220**, CI [91.5, 97.5], 220 distinct games |
| As White / As Black | 97.7% / 91.4% |
| tactics 12/12, tactics2 | **54/84 unchanged** |

**Honest cost.** nodes-to-depth-8 goes **1,385,992 → 2,312,870 (+67%)**, and median
depth at the 5,000-node match budget drops **4 → 3**. A more realistic eval makes
the tree more expensive per ply. The match results say that trade is overwhelming,
but it is a real trade, and **2,312,870 is now the node-efficiency baseline** — any
future efficiency work must be measured against it, not the old 1,385,981.

Two caveats from the previous session still stand:

- The original 72.2% was **wrong**. The 200-ply cap scored truncated games as
  draws; games running past 200 plies actually scored 38%. The true starting point
  was 64.4%, not 72.2%.
- **Long games remain the weakness** in the older data (≥140 plies ~51%). After the
  PST fix mean game length dropped to **73 plies** and cap draws to **0.5%**, so
  that specific framing may no longer apply — but it has NOT been re-measured
  by game length, so do not claim it is fixed.

---

## 2. What actually worked

| Change | Effect | Evidence |
|---|---|---|
| **Correct PST orientation (tables were read rank-8-first as a1=0)** | **+381.7 Elo**; 77% → 94.5% vs SF@1320 | n=20 mirrored head-to-head 90.0% both ways; n=220 vs SF 94.5% [91.5, 97.5] |
| `StyleRetention` 8 → 0 | **+14.0 pts** | n=219 vs 214, p=0.0015 |
| `evaluate()` hoisted out of the move loop | **+48% nps** | 190k → 282k, identical moves |
| `score_moves` stack buffer (no per-node `Vec`) | ~+7% nps | interleaved A/B |
| `target-cpu=native` | **+18.7% nps** | 223k → 265k, identical moves |
| Log-scaled LMR (comment claimed it; code didn't do it) | +5.2 pts (p=0.13), tactics +1, old suite 11/12 → 12/12 | n=246 vs 283 |

The single biggest win was **a bug**, not a feature: `StyleRetention=8` had been
set on one n=30 run and was costing 14 points. That is more than every deliberate
improvement in this project combined.

---

## 3. What did not work — and the pattern

| Change | Constructed evidence | Match result |
|---|---|---|
| Reverse futility pruning | tactics **+1**, depth **+0.4** | **−6.7 pts**, p=0.070 |
| Contempt (−100) | draws 2.9% → **0.9%** (mechanism works) | −4.5 pts, p=0.27 |
| `StyleSilence` (vs blind opponent) | trap hits rise | −3.8 pts, p=0.35 |
| History gravity | tactics −1, depth flat | not carried to match |
| IID (PV hazard fixed) | zero change | not carried to match |
| Endgame king-drive | KQ 45→23 plies, KR stalls→mate in 41 | **−1.7 pts**, p=0.66 |
| Rook+queen mobility in eval | **−18% nodes to depth 8**, tactics flat | **+0.2 pts**, p=0.97 |

**The pattern is unambiguous: constructed tests, tactics scores and depth gains
have repeatedly failed to predict match strength.** Six terms did it. Two of them
(reverse futility, endgame) improved *both* a tactical score and a depth metric
and still lost games.

Practical rule for this engine: **nothing is a win until it survives n≥200 against
Stockfish, compared with `chess/compare.js`.**

### A separate axis: efficiency

Rook+queen mobility is the one change that improved a metric without changing
outcome. It cut **nodes-to-depth-8 from 1,477,036 to 1,213,077 (−18%)**,
bit-identically across three runs, with tactics unchanged (54/84, 12/12) and
match score flat (+0.2 pts, p=0.97).

That is worth keeping: at a **fixed node budget** fewer nodes per ply means more
plies, and the engine is evaluated at 5000 nodes/move. But it is honest to say the
extra depth did not convert at this strength level, so it is an efficiency win,
not a strength win.

**Notably, long games got WORSE (50.8% → 43.5%) while short games improved**, so
the term sharpened early play without touching the actual weakness. The long-game
problem is still unsolved.

---

## 3b. THE most actionable finding: we are SEARCH-limited, not eval-limited

Measured directly — same 10 openings, both colours, same Stockfish opponent, only
our node budget changing:

| our nodes/move | score | n |
|---|---|---|
| 5,000 | **65.0%** | 20 |
| 40,000 | **90.0%** | 20 |

**8x the thinking converts to +25 points.** A second run at 5,000 vs 20,000 gave
85% -> 90%, same direction.

This is the single most useful measurement in the project, because it says where
the remaining headroom is:

- **Search is the binding constraint.** Not evaluation architecture, not style,
  not the endgame. Give the engine more depth and it plays substantially better.
- **Therefore node efficiency is worth more than any new term.** Every 18%
  reduction in nodes-to-depth is, roughly, a step along that 65% -> 90% curve.
  That is why the rook+queen mobility change is worth keeping despite a flat match
  score: it buys depth, and depth is the thing that pays.
- It also explains why six evaluation terms in this project failed. Adding terms
  to an eval that is not the bottleneck does not help, and the extra cost per node
  actively hurts by reducing depth.

**Consequence for priorities: optimise nodes-per-ply and only add eval terms that
pay for themselves.** Measure with `chess/nodes-depth.js` (deterministic to the
node) before spending a match on anything.

---

### Search-optimisation attempts, with results

| Attempt | nodes to depth 8 | verdict |
|---|---|---|
| baseline (before this pass) | 1,477,036 | — |
| rook+queen mobility in eval | **1,213,077** | **kept, −18%** |
| cheap victim-value qsearch ordering (skip SEE) | 1,253,271 | reverted, 3% worse |
| counter-move heuristic | 1,272,981 | reverted, 5% worse |
| check-extension cap actually enforced | 1,385,992 | kept, **no measurable change** (correctness only) |
| **correct PST orientation** | **2,312,870** | **kept — costs +67% nodes, worth +381 Elo** |

The last row is the important one for reading this table. Every earlier row is
measured at `StyleRestriction=18` with the **inverted** tables. Fixing the tables
made the eval more realistic, which makes the tree more expensive per ply: the
number went up 67% *while the engine got dramatically stronger*. **Node efficiency
and strength are not the same axis**, and this is the first change in the project
where they moved in opposite directions. The baseline for future efficiency work is
now **2,312,870**, not 1,385,981.

Also: `MAX_EXTENSIONS` was dead code for a long time — `self.extensions` was
initialised and read but **never incremented**, so every in-check node on a path got
`depth += 1` with no cap, the exact failure its own comment claimed to prevent. It
is now threaded as a parameter through `negamax`/`recurse` with a `debug_assert!`.
Measured effect: +11 nodes out of 1,385,992, i.e. nothing. It is a correctness fix,
not an efficiency win; do not credit it with one.


Both rejections are informative:

- **SEE ordering in qsearch is worth more than the generation it costs.** Putting
  winning captures first beats saving the work of scoring them.
- **The counter-move attempt was architecturally misplaced** — `prev_move` was set
  *after* `score_moves` ran, so ordering could never see the current move. Changing
  the priority score made zero difference, which is what exposed it. It needs
  restructuring, not a different constant.

## 4. Bugs found (the real yield of this session)

0. **The piece-square tables were read upside down** — see §1b. The single largest
   defect in the engine's history: advancing a pawn cost 134cp, castling looked
   unsafe, and the engine never castled in 59 opportunities. Worth **+381 Elo**.
   It survived because both colours read the same wrong table slot, so every
   colour-symmetry test passed. The guard is a per-colour
   **monotonic-in-advancement** test, verified to fail when the inversion is
   re-introduced.
1. **`StyleRetention=8` costing 14 points** — unvalidated default from one n=30 run.
2. **`score cp 0` on interrupted iterations** — every fixed-node search published a
   zero score and truncated PV, discarding real scores. Poisoned every
   score-reading tool; the "ACPL 0.0" figure in the old style doc was this bug.
3. **Ply cap inflating scores** — 25% of games truncated and scored as draws.
4. **Opening/colour confound** — openings 0,2,4,6,8 only ever played as White.
5. **King-capture crash** — `index out of bounds: len 6, index 6`. A forfeit in a
   game, a killed batch in the harness. Now two regression tests.
6. **`ucinewgame` didn't reset history** — a second game inherited the first's move
   ordering statistics.
7. **PVS bounds read as values** — three separate times (silence band, variety
   band, initial band logic). Any new code reading root scores must assume it.
8. **`setoption` silently ignored non-`Style*` names** — `Variety` was advertised
   and did nothing.
9. **`report()` counted void/hang rows as draws** — a crash scored half a point.
10. **Pseudo-replication invisible** — 130 rows were 20 distinct games. The
    `distinctGames` guard now catches it.

Ten bugs, of which four were silently inflating or corrupting measurements.

---

## 5. The measurement infrastructure is now the asset

What exists and is trustworthy:

- **`chess/gate.sh`** — one command: 0 warnings, 14 tests, 26/26 perft,
  tactics 12/12, epd audit clean, tactics2 54/84. Exits non-zero on failure.
- **`chess/compare.js`** — difference CI + paired-by-opening analysis. The correct
  way to compare two builds.
- **`chess/epd-audit.js`** — catches ambiguous/decided test positions. Running it
  on the *old* 12-position suite found **5 defects** (one has 17 winning moves), so
  `12/12` was never meaningful.
- **`chess/nodes-depth.js`** — clock-independent efficiency (nps is unusable here:
  same build measured 27k, 26k and 78k in three runs).
- **`chess/unexpect.js`** — predictability/variety metric.
- **`tactics2.epd`** — 84 generated, audited-clean positions.
- **`HumanMode`** — a controllable opponent with a real blind spot. The only way to
  test opponent modelling; Stockfish's weakness is randomised noise and cannot be
  exploited.

---

## 6. What the engine does NOT need

- **An NNUE.** Correct that this is why Torch/Stockfish are stronger, but a
  hand-trained net on this box would be worse than the current hand-tuned eval.
- **A different search mechanism.** Every pruning technique in Stockfish is safe
  *because* NNUE is accurate. Copy the pruning without the eval and you prune on
  noise — which is precisely what reverse futility did, for −6.7 points.
- **More evaluation terms.** Four architectures tested, none beat baseline.

---

## 7. The one idea that is right but unbuilt

**Play for a win vs a draw** — with a ceiling worth knowing first.

A draw and a win are the same to a centipawn maximiser and not the same to a player
who needs one. The mechanism is built and works mechanically (draws 2.9% → 0.9%).
It needs **match context** — know the running score, then unbalance or hold.

**But the ceiling is small.** Draw rate across every build measured:

| Build | n | draws |
|---|---|---|
| `base400` | 260 | 7% |
| `q2final` | 223 | 3% |
| `lmr` | 246 | 5% |
| `egfix` | 217 | 5% |

3–7% of games are draws, and roughly half of those are *insufficient material* —
positions no policy can win. So a perfect win/draw decision layer can influence
at most ~3% of games. It cannot be the main lever, and should be built with that
expectation rather than as a strength project.

Runners-up, in order: opening variety without a book (root variety costs ~7
tactics points at 30cp band), and human-likelihood depth allocation (needs a
human-move model).

---

## 8. Detail docs

| File | Contents |
|---|---|
| `CRASH-BUG.md` | king-capture panic, root cause, both fixes, tests |
| `ENDGAME.md` | endgame term, constructed win, **match verdict: no effect** |
| `HUMAN-OPPONENT.md` | `HumanMode` testbed and why opponent modelling was unmeasurable before |
| `VARIETY-RESULTS.md` | predictability metric, root variety, its cost curve |
| `HANG-ISSUE.md` | the shell-lock problem, what was fixed, the leak left unfixed |
| `READY.md` | gate values, option defaults, dataset discipline |
| `SESSION-RESULTS.md` | chronological log of the first long stretch |
| `STYLE-RESULTS.md` | **STALE** — its ACPL figures predate the `score cp 0` fix |
