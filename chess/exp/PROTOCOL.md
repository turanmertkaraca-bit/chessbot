# PHASE B — Evaluation architecture experiment

## Question

Phase A raised search depth 26% (median 5 -> 6 plies at 8k nodes) but Mid
strength did not follow (25% vs a 50% target). Hypothesis: with a hand-tuned,
pre-NNUE evaluation, extra plies of a mediocre evaluation do not convert into
strength. So the next lever is **what the engine evaluates**, not how deep it
searches.

The user's goal is a distinctive style: **avoid simple/cashing moves, aim for
long-term positional wins.** Operationally that means the engine should prefer
positions where the opponent has few good continuations, and should not trade a
long-term structural advantage for short-term material.

## Critically: this is an experiment, not a feature list

Four subagents each implement **one** architecture in an isolated copy of the
engine. I benchmark all five (4 candidates + current baseline) **sequentially**
on identical positions and identical node budgets, then pick a winner on
evidence. No candidate is merged without winning its comparison.

## Isolation rules (why copies, not edits)

This box has 7 usable cores but ~180 MB free RAM. Concurrent compilation and
benchmarking would produce garbage numbers and corrupt each other. Therefore:

- Each subagent works in its own directory `chess/exp/<name>/` — a full copy of
  `chess/engine/`.
- Subagents **build and run unit tests only**. They do **not** run matches,
  ladder games or depth sweeps.
- I run every benchmark afterwards, **one at a time**, using the same harness,
  same positions, same budgets.

## Architectures under test

| ID | Architecture | Core idea |
|---|---|---|
| `mobility` | Opponent-mobility evaluation | Score the *opponent's* legal-move count; fewer is better for us. Direct measure of "locking them in" |
| `prophylaxis` | Prophylactic evaluation | Null-move probe to ask "what is their best plan?" and penalise positions where they have a good one |
| `space` | Space + pawn structure | Pawn wedge in their half, pawn islands, backward/isolated penalties, weighted above Stockfish defaults |
| `contempt` | Anti-simplification | Contempt / draw score, refuse trades and repetition when not losing; keep pieces on |

All four must keep **material scoring dominant** so the engine cannot
self-destruct, and all weights must be runtime-switchable via UCI so the
weirdness-vs-strength curve can be measured later.

## Pre-registered success criteria

Judged in this order. A candidate is rejected at the first failure.

1. **Correctness** — perft 26/26, all unit tests pass, no compiler warnings.
2. **Guardrail** — `tactics.js` must not drop below 11/12 at 20k nodes.
3. **Depth** — `depth.js` median at 8k nodes must not fall below 6.
4. **Strength** — `ladder.js --level mid --games 40` vs Stockfish@2250.
   Baseline to beat, measured at n=40, not the n=4/n=8 noise of Phase A.
5. **Style** — `style.js` must show the intended change (fewer/cheaper captures
   for contempt, lower opponent mobility for mobility, etc).

**n=40 is mandatory for step 4.** The Phase A session reverted four working
changes because n=4 results were read as signal. That mistake is not repeated.

## Known measurement limits

- One game at n=40 is 2.5 points, so the Elo resolution is roughly ±120.
  Only large effects will be visible. Stating this up front rather than
  over-claiming afterwards.
- Mid level (`UCI_Elo 2250`) is the informative rung. Top (unrestricted) is an
  endurance measurement, not a win/loss test.
- Engine processes must be serialised; leftover processes caused a false
  "thermal throttling" conclusion earlier in this project.
