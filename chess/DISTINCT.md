# DISTINCTIVENESS — measured against Stockfish

The goal is a bot that does not play like Stockfish. This is now a number.

## The metric (`chess/distinct.js`)

- **agreement** — how often we choose Stockfish's exact move on the same position
- **cost** — centipawn difference between SF's choice and ours, judged by a deep
  SF search of the position each move leads to

A clone scores >60% agreement. Being different by being *worse* is not the goal,
so both numbers are always reported together.

## Baseline (defaults, 12 positions, 5000 nodes)

| | value |
|---|---|
| agreement with SF | **16.7%** |
| median cost | 22cp |
| mean cost | 29cp |

**We pick a different move from Stockfish 83% of the time, at a cost of about a
fifth of a pawn.** That is a genuinely different player, not a weak imitation.

## What produces the distinctiveness

`StyleRestriction` is the main lever, and it saturates early:

| StyleRestriction | agreement | median cost |
|---|---|---|
| 0 (off) | **41.7%** | 16cp |
| **14 (default)** | **16.7%** | 22cp |
| 26 | 16.7% | **45cp** |

Off, we agree with Stockfish 42% of the time. At 14 that drops to 17% for only
+6cp. **Past 14 there is no further distinctiveness at all — only double the cost.**
14 is therefore near-optimal, which was not previously known.

The other two terms are load-bearing as a SYSTEM, not decoration:

| change | agreement | median cost |
|---|---|---|
| Steadiness 0 | **40%** | 23cp |
| Steadiness 12 | 30% | 16cp |
| Structure 0 | **30%** | 16cp |
| Structure 14 | 30% | **44cp** |

Turning either off collapses agreement back toward Stockfish. Turning either up
past the default adds cost without adding difference.

## Why it FEELS brutal (hypothesis, not measured)

The chosen moves are irreversibly committing — `c4c5`, `c4d5`, `d4d5`, `c1g5` —
while Stockfish answers with waiting moves like `e1g1` and `h2h3`. Against a human
a commitment forces a decision every move; a waiting move does not. That is a
plausible explanation for the reported feel, and it fits the metric (we reduce
opponent options by construction), but it has not been measured directly.

## Open

- Cost is measured against Stockfish, which is not the opponent that matters.
  Whether 22cp of "worse" is *better against humans* is untested.
- `HumanMode` blunders too much to be a useful sparring partner: measured, it
  loses badly and was beaten without difficulty. `HumanBlind=30` is a crude
  model — a real human misses selectively, not 30% of the time at random.
- No regression guard yet: nothing stops a future change from drifting this back
  toward Stockfish.
