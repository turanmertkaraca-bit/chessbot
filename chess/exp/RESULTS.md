# PHASE B — Experiment results

Four architectures implemented by subagents in isolated copies, benchmarked
sequentially by one harness on identical positions and node budgets.

## Result: no candidate beat the baseline. Do not merge any of them.

### Correctness and guardrails (all passed)

| Candidate | perft | tests | warnings | tactics (20k) | depth median |
|---|---|---|---|---|---|
| baseline | 26/26 | 13 | 0 | 11/12 (91.7%) | 6 |
| mobility | 26/26 | 13 | 0 | 11/12 (91.7%) | 6 |
| prophylaxis | 26/26 | 12 | 0 | 11/12 (91.7%) | 6 |
| space | 26/26 | 12 | 0 | 11/12 (91.7%) | **7** |
| contempt | 26/26 | 15 | 0 | **12/12 (100%)** | 6 |

### Strength — the decisive test (`ladder.js --level mid --games 40`)

Against Stockfish limited to `UCI_Elo 2250`, 5000 nodes/move:

| Candidate | W | L | D | Score | vs baseline |
|---|---|---|---|---|---|
| **baseline** | 3 | 24 | 13 | **24%** | — |
| mobility | 2 | 26 | 12 | 20% | **-4 pts** |
| prophylaxis | 2 | 28 | 10 | 18% | **-6 pts** |
| space | 2 | 27 | 11 | 19% | **-5 pts** |
| contempt | 4 | 26 | 10 | 23% | -1 pt |

One game = 2.5 points, so the resolution is roughly ±8 points (±120 Elo). Every
candidate is within or below that band. **None is a demonstrated improvement.**

## Honest interpretation

Three of four terms made it *worse*, and the fourth (contempt) is statistically
indistinguishable from baseline. The most likely explanation is not that the
ideas are bad, but that **hand-tuned positional terms did not have their weights
tuned**. Each weight was chosen by the implementing agent by judgement (space
2cp/square capped at 36, doubled 8cp, isolated 12cp, opponent mobility 5cp/move,
contempt 30cp). Those are plausible guesses, not fitted values. Adding four
untuned terms to an already hand-tuned evaluation can easily cost strength.

The `space` candidate is the only one with a depth gain (median 7 vs 6), which
suggests its terms interact well with search but are mis-weighted. Contempt is
the only one that improved the tactics guardrail (12/12) and it also produced
measurably more aggressive play in the style metrics:

| metric | baseline | contempt |
|---|---|---|
| captures per game | 4.83 | **6.5** |
| sacrifices per game | 1.83 | **2.33** |
| declined offers | 7 | **15** |
| check rate | 0.05 | **0.108** |
| mean game length | 74 | **80** |

So contempt *does* change behaviour in the intended direction (more sacrifices,
longer games, more checks) while costing only ~1 point of strength — which is
inside the noise. That is the most promising direction, but it is not yet demon-
strated to be net-positive.

## What this experiment did establish

1. **The harness works.** Five independent builds, all perft-clean, all
   unit-tested, all measured identically and sequentially.
2. **The n=40 protocol is viable** and takes ~25 minutes per candidate.
3. **A higher tactics score does not imply strength.** Contempt went 11/12 ->
   12/12 and still scored 23%. Tactics suites are a guardrail, not a proxy.
4. **Depth does not imply strength either.** Space reached median depth 7 and
   scored 19%. This confirms the Phase A finding.
5. **Untuned positional weight guesses cost strength.** That is the actionable
   lesson.

## Recommended next step

Do not implement more terms. Instead **tune the weights of the one promising
candidate (contempt + space combined)**, because:

- the terms are already written, tested and cheap;
- the failure mode is clearly weight choice, not design;
- a simple coordinate-descent or SPSA-style tuner over ~6 weights, scored by
  40-game matches, is feasible here (25 min/point, so a 30-point sweep is ~12h).

If tuning cannot reach baseline, the conclusion is that this engine's ceiling is
set by its evaluation architecture (no NNUE) rather than by its terms, and the
honest thing is to stop adding evaluation features.

## Files

- `chess/exp/PROTOCOL.md` — pre-registered criteria
- `chess/exp/baseline/` — reference build
- `chess/exp/{mobility,prophylaxis,space,contempt}/` — the four candidates
- This report

None of the candidates is merged into `chess/engine/`. `chess/engine/` is
untouched and remains the measured baseline.

## Process notes (subagent outcomes)

All four agents ran out of budget before completing verification, and their
reports were honest about it:

- **mobility** — implemented the term, but left a "test" that was a bare
  `println!` with no assertions. I replaced the unrelated brittle test it broke
  (`repetition_against_game_history_score_is_not_a_win`, which asserted an
  absolute score threshold) with a behavioural one.
- **prophylaxis** — implemented, two tests marked `#[ignore]`, otherwise clean.
- **space** — wrote all five terms plus helpers but **never wired them into
  `evaluate()`**; the crate had 17 dead-code warnings. I wired it myself.
- **contempt** — the most complete: implementation, UCI option, 3 new tests,
  and it correctly updated the one test whose expectation it deliberately
  changed.

Two agents produced working code with no wiring or no real tests. Neither could
have been merged on their word; both required checking against the gate.
