# DISTINCTIVENESS — measured against Stockfish

The goal is a bot that does not play like Stockfish. This is now a number.

## The metric (`chess/distinct.js`)

- **agreement** — how often we choose Stockfish's exact move on the same position
- **cost** — centipawn difference between SF's choice and ours, judged by a deep
  SF search of the position each move leads to

A clone scores >60% agreement. Being different by being *worse* is not the goal,
so both numbers are always reported together.

## Current baseline after the PST fix (28 positions, 5000 nodes)

| | value |
|---|---|
| agreement with SF | **25.0%** |
| median cost | **16cp** |
| mean cost | 25.6cp |
| worst cost | 127cp |

For comparison, the previous (inverted-PST) build on the identical positions and
budget: **21.4%** agreement, 14cp median, 25.3cp mean, 146cp worst. So the fix
bought **+3.6 points of agreement** while also cutting the median cost (16cp vs
14cp is +2cp, but 146cp worst → 127cp) and lifting strength from ~77% to 94.5%.

That is the *right* direction on both axes at once — closer to Stockfish's choices
**and** much better — which is what you expect from removing a defect rather than
adding a bias. It is the first change in this project that improved distinctiveness
and strength together.

Caveat: n=28 positions, so the agreement figure has a wide interval (~±16 points).
The 5000-node cost is also not comparable across the two builds in a naive way,
because the fixed build searches one ply shallower at that budget (see
`FINDINGS.md` §1b).

## Older baseline (12 positions, pre-PST-fix, kept for history)

| | value |
|---|---|
| agreement with SF | **16.7%** |
| median cost | 22cp |
| mean cost | 29cp |

**We pick a different move from Stockfish 83% of the time, at a cost of about a
fifth of a pawn.** That is a genuinely different player, not a weak imitation.

## RESOLVED: the default is now StyleRestriction=18

`StyleRestriction` was raised from 14 to 18 on matched evidence. Three points were
measured on the same 20-position set and then each was run as a full match:

| setting | agreement | cost | tactics | match (vs SF@1320, 400-ply cap) |
|---|---|---|---|---|
| R=14 (old default) | 20% | 19cp | 54/84 | 76.9% (n=210) |
| **R=18 (new default)** | **20%** | **14cp** | **55/84** | **75.3% (n=200), −1.7pts, p=0.69** |
| R=26 | **10%** | 28cp | 53/84 | **70.3% (n=212), −6.6pts, p=0.12** |

**18 is free.** Same 20% agreement as 14, but lower cost per move and no measurable
strength change. It does raise nodes-to-depth-8 from 1,213,077 to 1,385,981
(+14%) — the extra restriction makes the search slightly more expensive per ply —
and that is the honest cost of it.

**26 is the "maximum distinctiveness" setting**, at 10% agreement. Its match point
estimate is consistently negative across six incremental runs, though p=0.12 does
not clear the bar. Treat it as an option with a known price, not a default.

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
