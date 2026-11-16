# Human-model opponent — the testbed the project was missing

Written after building `HumanMode`, discovering that previous opponent-modelling
measurements were invalid, and fixing the harness bug that made them so.

---

## 1. Why this exists

Every attempt to measure an opponent-modelling feature on this project has failed
for the same reason: **Stockfish has no stable blind spot.**

`UCI_Elo` / `Skill Level` works by forcing MultiPV ≥ 4 and then randomly boosting
the scores of non-best moves, choosing at depth `1 + Skill_Level` (confirmed in the
Stockfish docs). The weakness is **randomised noise on well-chosen candidates** —
not a positional habit. There is nothing to model and nothing to exploit.

So `StyleSilence` measured +2.3 pts at p=0.59, and there was no way to tell whether
the feature was wrong or the test was. It was the test.

`HumanMode` fixes that: an opponent whose blind spot is **real, known, and
controllable**. It is a calibration instrument, not an aspiration to be human.

---

## 2. What it does

New UCI options, all default 0 so the shipped engine is unchanged:

| Option | Default | Meaning |
|---|---|---|
| `HumanMode` | 0 | enable the blind spot |
| `HumanBlind` | 30 | percentage of positions where it triggers |
| `HumanTopK` | 6 | how many top moves it considers |

Mechanism: with probability `HumanBlind`%, drop the engine's best move if that move
carries a **quiet-threat component** (`persona::silence_of > 0` — the same signal
the silent-move feature scores), and play the best remaining move instead.

The blind spot is therefore exactly the class of move a human misses: a threat
created without a check or capture.

---

## 3. Two failed versions before a valid one

Worth recording, because both looked like results and neither was.

**v1 — total blind spot.** Skip any move with a quiet-threat component, always.
Result: **6/42 on the tactics suite** versus 30/42 for the normal engine, and it
lost 20/20 games in a mean of 37 plies. That is not a human blind spot, that is a
crippled opponent — it tests nothing about exploiting subtle weaknesses.

**v2 — proportionate, but games repeated.** Rate-limited to `HumanBlind`%, which
fixed the strength (27/42, a realistic gap). But the result was
**130 rows that were really 20 distinct games**, all won, CI `[100, 100]`. The
opponent resolved to exactly one answer per position, so every game replayed
identically.

**v3 — seeded per game.** `batch.js` now sets `GAME_SEED` per game and the engine
mixes it in. First valid run: **152 distinct games out of 153**.

---

## 4. The harness bug this exposed

**Pseudo-replication was invisible before this session.** Both engines were
deterministic, so n rows could be a small number of distinct games. The
`distinctGames` guard added earlier caught it:

```
"games":153, "distinctGames":152      <- valid
"games":130, "distinctGames":20       <- 130 rows, 20 games, CI [100,100] is fiction
```

Without that guard every opponent-modelling result in this session would have been
reported at n=130 when it was n=20. **Any future experiment involving two
deterministic engines must check `distinctGames`.**

---

## 5. Results — the instrument works

Playing the **normal** engine against the human-blinded opponent, both at 5000
nodes, 400-ply cap:

| Opponent | n (distinct) | Our score | Note |
|---|---|---|---|
| `HumanBlind=10` | 34 | **86.8%** | realistic mild blind spot |
| `HumanBlind=30` | **152** | **100.0%** | stronger blind spot |

The severity scales monotonically in the expected direction, which is what makes
this a usable instrument: the opponent is *actually* weaker in the way the model
claims, and the normal engine *actually* punishes it.

`HumanBlind=30` tactics: 27/42 versus 30/42 baseline — a 3-position gap, i.e. a
plausible mid-strength opponent rather than a broken one.

---

## 6. What this does and does not establish

**Established:** there is now a controllable opponent with a known blind spot, and
the normal engine beats it far more decisively than it beats Stockfish at a
comparable tactical level. The instrument is valid and reproducible.

**NOT established:** that any *trap-seeking* feature helps. This run used the
**plain** engine — it won by being simply stronger, not by modelling the opponent.
The next experiment is the one that matters: play the **plain** engine against the
human-blinded opponent, and separately a **trap-seeking** build against the same
opponent, and see whether opponent modelling beats plain strength when the blind
spot is real. That is the experiment `StyleSilence` could never have won against
Stockfish.

**Also not established:** that any of this transfers to humans. `HumanMode` encodes
*my* assumption about what humans miss (quiet threats). If that assumption is wrong,
the whole branch is wrong, and only real human data settles it.

---

## 7. Reproduce

```sh
# a human-blinded opponent at 30%
/tmp/h30.sh   # wraps the engine with --set HumanMode=1 --set HumanBlind=30

node chess/batch.js --tag vs_human --games 300 --seconds 320 --concurrency 2 \
  --engine-b /tmp/h30.sh --nodes-b 5000

# check distinctGames first; if it is far below `games`, the CI is invalid
node chess/batch.js --tag vs_human --report

# instrument sanity: the blinded opponent should be weaker but not broken
node chess/tactics.js --engine /tmp/h30.sh --nodes 20000 --epd chess/tactics2.epd --min 0
```
