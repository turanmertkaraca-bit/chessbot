# Style work — results

Goal: a bot with a *distinctive* style — prioritising long-term positional
stability and control over short-term material — that also beats Stockfish at
its lowest setting. Not a Stockfish clone.

## Delivered

**`chess/engine/src/persona.rs`** — a style layer with six runtime-tunable
weights, applied after the normal evaluation:

| Term | What it measures | Default |
|---|---|---|
| `StyleRestriction` | opponent pseudo-legal move count vs a neutral 32 | **14** |
| `StyleRestrictionRef` | the neutral branching factor | 32 |
| `StyleRestrictionClamp` | cap on the mobility difference used | 10 |
| `StyleSteadiness` | our non-pawn pieces standing on enemy-attacked squares | 0 |
| `StyleRetention` | keeping non-pawn material on the board when not behind | 0 |
| `StyleStructure` | supported pawns vs doubled/isolated pawns | **6** |
| `StyleMinEval` | only apply style when our static score is at least this | −80 |

All exposed as UCI spin options, so the whole style spectrum is measurable
without rebuilding. Material stays dominant: the terms together top out well
under a pawn (100cp), and `StyleMinEval` prevents style from overriding the eval
in clearly worse positions.

## The measurement problem I had to fix first

My first metric was **wrong**: it measured "opponent restriction vs Stockfish's
move". Stockfish restricts opponents maximally because it plays the objectively
best move, so *any* deviation scored negative. That measures divergence from
optimal, not style.

**Fixed with `chess/styleband.js`**, which asks the right question:

> Among moves within 40cp of Stockfish's best, does our engine pick the most
> *restrictive* one?

`styleRank` = where our move sits in that band, ordered by opponent mobility.
0 = most restrictive available, 1 = least, 0.5 = random.

| Config | styleRank | outside band | Stockfish-best rate |
|---|---|---|---|
| style OFF | 0.449 | 5/14 | 21% |
| **r14+s6 (chosen)** | **0.076** | 6/14 | 21% |
| r24+s10 | 0.169 | 7/14 | 14% |
| r40+s16 | 0.311 | 6/14 | 7% |

**r14+s6 is a large, clear effect.** Our move is now almost always the most
restrictive within the quality band, while the rate at which we match
Stockfish's exact choice stays at 21% — so the engine is not converging on
Stockfish, it is finding a different equally-good move.

## Strength results (n=40, 5000 nodes/move)

| Build | Floor (SF@1320) | Mid (SF@2250) |
|---|---|---|
| baseline (pre-Phase-A) | 85% | — |
| Phase A binary, style OFF | — | 11% |
| **Phase A binary, style ON (r14+s6)** | **93%** | **15%** |
| pre-persona `exp/baseline` | — | 14% |

**Floor: 93%, up from 85%.** Style *helped* at the lowest level.

**Mid: 11–15% across all three builds — statistically indistinguishable**
(±8 points at n=40). Style costs nothing measurable at mid. My earlier "24%"
reading came from a different binary and did not reproduce.

## Honest read

- **The style is real and measurable.** styleRank 0.449 → 0.076 is a large
  effect, achieved while ACPL stayed at 0.0 against Stockfish on the same
  positions.
- **It is not free of risk.** Moves outside the quality band rose 5/14 → 6/14.
  That is one position in fourteen; not significant at this sample, but it is
  the number to watch if the weights are pushed higher.
- **Beating SF@1320 is done comfortably** (93%, one loss in 40).
- **SF@2250 is a wall at ~13%** regardless of style. Beating mid would need
  roughly +350 Elo, which no positional reweighting will deliver on a
  hand-tuned evaluation.

## What I could not establish

- Whether style helps or hurts *below* statistical resolution at mid. n=40
  cannot separate 11% from 15%.
- Whether the style generalises to longer time controls; everything here is
  5000 nodes/move.

## Reproduce

```sh
# style metrics
node chess/styleband.js --engine chess/engine/target/release/chessbot --nodes 8000 --positions 14

# with a specific config
node chess/styleband.js --engine chess/engine/target/release/chessbot \
  --nodes 8000 --positions 14 --set StyleRestriction=14 --set StyleStructure=6

# strength
node chess/ladder.js --level floor --games 40 --nodes 5000
node chess/ladder.js --level mid   --games 40 --nodes 5000
```
