# Endgame conversion — the measured weakness, and a candidate fix

**Status: fix implemented. Verified in constructed endgames. MEASURED IN A MATCH AT
n=217 — no strength effect. Kept as a correctness fix, not a strength gain.**

---

## 1. Why this was investigated

The clearest measured fact about this engine's losses is its shape:

| Games (from `base400`, n=260) | Our score |
|---|---|
| ending ≤200 plies | 73.6% |
| running past 200 plies | **38.0%** |

Long games are where the points are lost, and long games in this engine mean
endgames. So endgame conversion was the obvious target — the opposite of "play
defensively to drag games longer", which would steer into the 38% zone.

## 2. The specific defect

The evaluation had **no term that rewards progress once material is won**. The
king-safety term only scores *our* king's pawn shield; nothing pushed the enemy
king anywhere, and nothing brought our own king closer. Shuffling therefore scored
identically to forming a mating net.

Measured with a self-play walk (engine vs itself, 5000 nodes, arbiter-adjudicated):

| Endgame | Before |
|---|---|
| K+Q vs K | mate in **45 plies** |
| K+R vs K | failed to mate within 150 plies |
| K+R vs K (a second position) | failed to mate within 150 plies |

K+Q converting slowly and K+R not at all is the classic signature of "the eval has
no idea mate is the goal" — the search can find mate only when it is close enough
to fall out of a shallow tree.

## 3. The fix

A king-drive / king-approach term, added to `eval.rs`, gated on **two** conditions
so a normal middlegame is untouched:

- `phase_weight(pos) < 80` — the endgame phase only;
- material lead `> 400` (4 pawns) from the side to move's point of view.

When active it adds:

- `(3 - edge) * 14` — how far the enemy king is from the nearest edge, rewarding
  driving it to the rim (mating nets live on the edge);
- `(7 - distance_between_kings) * 8` — bringing our own king closer, which is
  required to deliver mate.

Both are added to `mg` **before** the `(mg * phase + eg * (256 - phase)) / 256`
blend. This matters: the first attempt added it after the blend, and the compiler
caught it with `warning: value assigned to mg is never read`. A warning would have
been a silent no-op term.

## 4. Result in constructed endgames

| Endgame | Before | After |
|---|---|---|
| K+Q vs K | 45 plies | **23 plies** |
| K+R vs K | no mate in 150 | **mate in 41 plies** (20k nodes) |

That is a large, unambiguous improvement on the thing it was built for.

## 5. MATCH VERDICT (n=217 vs n=223)

```
egfix     76.7%  (n=217)
q2final   78.5%  (n=223)
difference -1.7 pts, 95% CI [-9.5, 6.0], p = 0.66
paired by opening+colour: -1.9 pts, CI [-9.7, 5.8]
```

**No effect.** The constructed-endgame improvement did not transfer.

Why, with evidence:

- **It targets something we were not losing.** Splitting by game length:

  | Build | long (>=140 plies) | short |
  |---|---|---|
  | `q2final` | 52.7% (n=55) | 86.9% (n=168) |
  | `egfix` | 50.8% (n=60) | 86.6% (n=157) |

  Long games are the weakness, and the term did not move them.

- **We are outplayed in long games, not failing to convert.** Long losses average
  **230 plies**, and **206 of 217** games end in checkmate. Conversion is already
  happening; the losses are slow positional grind-downs, which a mating-net term
  cannot address.

- The original K+R vs K stall was real but rare: it is a self-play artefact in
  constructed positions, not a pattern in actual match games.

**Decision: keep it.** It is a correctness fix (the eval genuinely lacked a mate
objective), it measures -1.7 pts at p=0.66 which is indistinguishable from zero,
and it makes K+Q and K+R endgames terminate properly. But it is **not a strength
gain and should not be reported as one.**

## 6. What is NOT established

- **No n>=200 match result.** The in-progress run reached n=33 at 86.4% before the
  shell locked. Promising, but far below the threshold, and **it is not a result.**
- A K+R vs K self-play walk at **60,000** nodes ran to the 160-ply script cap
  without mating, while the same position mated in 41 plies at 20,000 nodes. That
  is backwards and worth investigating — possibly a repetition/shuffling issue at
  higher budgets, or a script artefact (the loop cap). Do not assume it is fine.

## 7. The trap to avoid

Three terms in this project improved constructed tests and **lost** in matches:

| Term | Constructed evidence | Match result |
|---|---|---|
| reverse futility | tactics +1, depth +0.4 | **-6.7 pts** |
| contempt | draws 2.9% -> 0.9% | -4.5 pts (ns) |
| `StyleSilence` | trap rate up | -3.8 pts vs a blind opponent |

Endgame conversion is a *different* kind of claim — it is not a style preference,
it is a missing objective — so it has a better prior than those three. But the
measurement standard does not change: **n>=200 or it is not a result.**

If `egfix` does not hold up, revert it. The constructed-position win is not a
substitute.

## 8. Reproduce

```sh
# constructed endgames (the fix's direct target)
node /tmp/eg5.js        # K+R vs K walk; expect status=checkmate within ~41 plies at 20k

# the verdict that matters
node chess/batch.js --tag egfix --games 360 --seconds 330 --concurrency 2
node chess/batch.js --tag egfix --report
node /tmp/cmp.js q2final egfix
```
