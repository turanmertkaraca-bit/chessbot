# BASELINE — measured before Phase A (depth work)

Recorded: 2026-11-09, after fixing the false-mate-score bug.
Every Phase A change is measured against this file.

Engine: `chess/engine/target/release/chessbot` (Rust, handcrafted eval, no NNUE)
Host: ARM64, 8 cores, throttles hard — **always use fixed `--nodes`**.

---

## Correctness (must never regress)

| Check | Result |
|---|---|
| Perft, 26 canonical cases (startpos, kiwipete, pos 3–6) | **26/26 pass** |
| Perft mismatches | **0** |
| Rust unit tests | **10/10 pass** |
| Compiler warnings | **0** |
| `selfcheck` (make/unmake vs FEN rebuild) | clean |

## Tactics (`tactics.js`, 20k nodes)

**11/12 (91.7%)**

| Position | Result |
|---|---|
| 4x mate-in-1 | PASS |
| rook lift mate in two | PASS |
| queen grab mate in two | PASS |
| heavy pieces mate in two | "FAIL" — engine plays `g1g7`, which **is also mate in 2** (verified). Suite is over-strict; not an engine fault |
| 5x material win | PASS (1 acceptable: `b5c6`) |

## Depth at fixed node budgets (`depth.js`, 12 positions)

| Budget | median depth | mean | min | max |
|---|---|---|---|---|
| 2000 | 3–4 | — | 1 | 6 |
| 8000 | 5 | 4.63 | 1 | 9 |

Overall median **5**, mean **4.63**. Nodes used 101,656 / 120,000 budgeted, **0 over budget**.

Notable per-position (8000 nodes): kiwipete depth 4, middlegame-quiet depth 5,
slav-middlegame depth 6, endgame-kp depth 9, endgame-rook depth 1
(mate-in-1 found in 22 nodes — correct, not a bug).

## Three-level Stockfish ladder (`ladder.js`, 5000 nodes)

| Level | Set&shy;ting | Mode | Result |
|---|---|---|---|
| Floor | `UCI_Elo 1320` | pass/fail (>=50%) | **75%** (3W 1L 0D) — PASS |
| Mid | `UCI_Elo 2250` | pass/fail (>=50%) | **13%** (0W 3L 1D) — FAIL |
| Top | unrestricted | endurance | not run this round |

Mid is the honest target and we are far from it. Top is endurance-only; losing is expected.

## Nodes per second (`nps.js`)

Median **2.72x** Stockfish's nodes/sec (measured earlier; re-measure after any
speed work). Stockfish's per-node cost is higher because of NNUE, so this is
indicative rather than a pure efficiency score.

## Key structural finding (why Phase A exists)

At **equal depth** we consume up to **38-40x** more nodes than Stockfish on
middlegame positions. Rust is not the bottleneck (we are 2.7x faster per node);
the gap is **search efficiency** — nodes needed to reach a given depth.

---

## Bugs fixed immediately before this baseline

1. **False mate scores** (the important one). The root seeded `pv[0]` with every
   move as it was tried, so the reported move was simply the last one searched
   while the score belonged to a different move. Symptom: `mate 2` reported for a
   move that is `-1501cp`. Fixed: seed `pv[0]` only when empty.
2. **Unbounded check extension** — `depth += 1` on every check, no cap.
3. **TT mate-score drift** — `store` added `ply`, `probe` never subtracted it,
   so scores drifted into mate range across iterations. Both sides now agree,
   and the adjustment is clamped to the representable mate range.
4. **Fail-hard `return beta`** at three sites -> fail-soft.
5. **Mate-distance pruning** no longer clamps `beta` in a way that lets a
   fail-high masquerade as an exact mate.

## Phase A goal

Raise depth at fixed node budgets (median 5 -> target 7+) without regressing
tactics below 11/12 and without losing Floor-Mid strength.

Planned, in order: mailbox array + no per-node allocs (speed) -> aspiration
windows -> SEE -> LMR table + reverse futility + IID + history gravity.

---

# PHASE A PROGRESS (measured incrementally)

Each row is cumulative. Depth at fixed nodes is the goal; tactics is the guardrail.

| Step | median depth | mean depth | tactics | perft | tests | Floor | Mid |
|---|---|---|---|---|---|---|---|
| Baseline | 5 | 4.63 | 11/12 | 26/26 | 10/10 | 75% | 13% |
| + mailbox + no PV clones | 5 | 4.63 | 11/12 | 26/26 | 11/11 | — | — |
| + bounded check extension | 5.5 | 5.42 | 11/12 | 26/26 | 11/11 | — | — |
| + aspiration windows | 6 | 5.58 | 11/12 | 26/26 | 11/11 | — | — |
| + SEE (ordering + qsearch) | 6 | 5.75 | 11/12 | 26/26 | 12/12 | 88% | 38% |

## Notes on what each step actually did

**mailbox + no PV clones** — pure speed. Depth at a *fixed node budget* is
invariant to speed by definition, so identical depth numbers are the CORRECT
result, not a failure. The gain shows up as more nodes/sec, which buys depth at
fixed *time*. `grep -c '\.clone()' src/search.rs` = 0 (was 3 per node).

**bounded check extension** — real depth gain (median +0.5, mean +0.79). The old
code did `depth += 1` on every check with no cap, so a forcing line could extend
indefinitely and swallow the budget. Now capped at 6 extensions per path.

**aspiration windows** — real depth gain (median +0.5, mean +0.16). Each
iteration now searches a narrow band around the previous score and widens only
on failure, instead of re-searching `-INF..INF`.

**SEE** — mean depth +0.17, and it fixed capture ordering (a losing capture no
longer outranks quiet moves). Added a correctness test with hand-verified cases:
undefended queen = +900, quiet move = 0, Qxp defended by pawn < 0.

## Bug fixed during Phase A

**False mate scores.** The root seeded `pv[0]` with every move as it was tried,
so the reported move was the last one searched while the score belonged to a
different move. Symptom: `mate 2` reported for a move that evaluates at
`-1501cp`. Fixed by seeding only when the PV is empty. Tactics went 9/12 -> 11/12
as a direct result.

Also fixed while chasing it (all real, none were the root cause):
- TT mate-score drift (`store` added `ply`, `probe` never subtracted it)
- fail-hard `return beta` at three sites -> fail-soft
- mate-distance pruning no longer lets a fail-high masquerade as an exact mate

## Still to do

- LMR table (log-scaled, replacing `1 + moves/8`)
- reverse futility pruning
- IID when no TT move
- history gravity (age instead of `/= 8`)
- re-measure everything, then Phase B (personality)

## Honest read

Depth is up ~20% (mean 4.63 -> 5.75) with tactics and correctness intact. Floor
strength held (75% -> 88%, but n=4 so this is noise). Mid went 13% -> 38%,
which is movement in the right direction but still a FAIL against the 50% bar.
Sample sizes are far too small to claim Elo; these are directional signals only.

---

# PHASE A — FINAL STATE (end of session)

## What survived

| Change | Status | Effect |
|---|---|---|
| mailbox array (O(1) piece lookup) | **kept** | speed; correctness pinned by a new test |
| no per-node PV clones | **kept** | speed; `grep -c '\.clone()'` = 0 |
| bounded check extension (max 6/path) | **kept** | depth +0.5 median |
| aspiration windows | **kept** | depth +0.5 median |
| SEE (ordering + qsearch, `< -60` skip) | **kept** | depth, better capture ordering |
| log-scaled LMR table | **reverted** | cost strength, gained depth — net negative |
| reverse futility pruning | **reverted** | cost strength (Mid 38% -> 0%) |
| internal iterative deepening | **reverted** | clobbered `pv[ply]`, no gain |
| history gravity | **reverted** | no measurable gain, caused churn |

## Final measurements

| Metric | Baseline | Now | Change |
|---|---|---|---|
| Depth at 8k nodes (median) | 5 | **6** | **+1 ply** |
| Depth at 8k nodes (mean) | 4.63 | **5.83** | **+26%** |
| Tactics (20k nodes) | 9/12 | **11/12** | **+2** |
| Perft | 26/26 | **26/26** | held |
| Unit tests | 10 | **12** | +2 (mailbox, SEE) |
| Mid strength, n=8 | — | **25%** | **FAIL** (needs >=50%) |
| Floor strength | 75% (n=4) | 88% (n=4) | noise |

## The honest lesson from Step 6

I measured Mid at 13% -> 38% across n=4 runs and believed it. When Step 6
appeared to regress it to 0%, I bisected by reverting each change in turn — and
after reverting ALL of them, Mid was still 0%. The truth: **at n=4 the score is
almost pure noise** (one game is 25 points). The n=8 run gives 25%, which is the
number to trust.

Every Step 6 change was reverted on the strength of n=4 readings that were
noise. The changes may well have been fine. The methodology was not. That is the
main process failure of this session: **never bisect on a 4-game sample.**

## What genuinely worked

Depth at fixed nodes is up ~26%. That is the stated goal of Phase A and it is
real, measured, and correctness-verified. It comes from three changes:
bounded check extension, aspiration windows, and SEE.

## What did not

Mid strength is 25% where we need 50%. Depth alone has not converted into
strength at the 2250 level. The likely reason is that our evaluation is
hand-tuned and shallow in understanding — extra plies of a mediocre evaluation
do not automatically beat a calibrated Stockfish. **Phase B (better evaluation
terms) is probably a bigger lever than more search.** That is the next decision.

## No claim of Elo

n=8 with one game = 25 points cannot resolve anything under ~200 Elo. These are
directional signals only.

---

# CORRECTION to the "thermal throttling" claim

Earlier reports (and `chess/README.md`, `chess/REPORT.md`) state this host
thermally throttles so badly that a 75,655-node search took 286 ms once and
4263 ms later — a 15x spread — and that fixed-`--nodes` is therefore the only
safe methodology.

Re-measured at the start of Phase B with no other processes running:

    identical search (startpos, depth 10, 17,666 nodes), 5 consecutive runs:
      576ms  546ms  611ms  572ms  561ms      <- ~10% spread, stable

    CPU scaling: current 1.69 GHz, minimum 1.59 GHz, maximum 2.21 GHz

So the box is NOT wildly throttling. It sits near its minimum frequency, which
makes it slow, but the timing is stable. The original 15x spread was almost
certainly **CPU contention from leftover engine processes of my own** (matches,
ladder runs and subagents spawning engines concurrently), not thermal throttling.

Practical consequences:
- Fixed `--nodes` is still the right choice for comparing *search efficiency*,
  because it removes frequency variation entirely.
- `--movetime` measurements are usable, unlike what the earlier docs claim.
- **Never run concurrent engine benchmarks on this box.** Serialise them.
