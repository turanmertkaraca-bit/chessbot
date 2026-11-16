# Variety / unexpectability — design, findings, and what it costs

Written after building `chess/unexpect.js`, adding root `Variety`, and fixing three
bugs found along the way.

---

## 1. The goal, stated precisely

Three different targets kept being conflated. They are not the same:

| Target | What it means | Who does it |
|---|---|---|
| **Human-like** | Plays the average move a human of rating X plays | Maia (trained on human games) |
| **Engine-like** | Always the objectively best move | Stockfish, Torch, us (before this) |
| **Unexpectable** | A move a human would look at and reject | **nobody, by construction** |

The useful definition is the third: **considered-but-not-chosen**. A move that is
inside the quality band (so it is not a blunder) but is not the engine's own top
choice, and ideally not the one a human would settle on either.

Stockfish scores zero on variety by construction — it always plays its best move.
Maia scores zero too — it always plays its single most-likely human move. Being
deliberately variable *among good moves* is the one thing neither does.

---

## 2. The metric: `chess/unexpect.js`

Measures three things, none of which need a human-move model:

- **Variety** — run the same position `--trials` times, count distinct moves and
  Shannon entropy. A deterministic engine scores 0.
- **Bait decline** — how often a free capture (an undefended victim) was available
  and not taken. Humans grab material; declining is legibly non-human.
- **Sample listing** — the actual move distributions, for eyeballing.

Baseline of the shipped engine (Variety=0): **1.13 distinct moves of 6**,
entropy ratio 0.08. That is the predictability problem in one number.

---

## 3. Root `Variety` — what it is

Three UCI options, all defaulting to 0 so existing measurements are unaffected:

| Option | Default | Meaning |
|---|---|---|
| `Variety` | 0 | cp band of "near-equal" moves eligible for random choice |
| `VarietySeed` | 1 | RNG seed; fixed seed = reproducible game |
| `VarietyMaxBand` | 60 | hard cap so `Variety` can never become a blunder slider |

Mechanism: after the last completed iteration, take the best-scoring few root
moves, **re-score each with a full window** to get true values, then pick uniformly
among those within `Variety` cp of the true best. Applied at the root only, so it
cannot corrupt any stored score or fire at every leaf.

---

## 4. Three bugs found while building it

**a) `setoption` silently ignored any option not named `Style*`.**
The dispatch was `name.starts_with("Style")`, so `Variety` was advertised by `uci`
and then ignored by `setoption` — no error. This is the worst failure mode for a
tunable: it looks wired and does nothing. Verified: `Variety=30` produced
`variety=0` at the search. Fixed to dispatch on "is this a known persona option".

**b) `root_scores` accumulated across aspiration-window retries.**
It was cleared once per depth, but `negamax` runs *several times per depth* under
aspiration windows, each appending to the same vector. Measured on one position: 66
entries for a 33-move position, with `c6b5` listed twice at 283 and 304. Now
cleared at the start of every root call.

**c) The band was selecting on PVS bounds, not values.**
Under PVS only the first move gets a full window; later moves get a null-window
probe whose score is a **one-sided bound**, at or above the true value. Filtering
on `score >= top - band` therefore admitted moves that were far worse. Measured
consequence: on a tactics position where a move winning 3 points sat next to ~30
moves all reporting the same `283~` bound, variety picked one that won **0**.
Fixed by re-scoring candidates with a full window.

This is the *third* time the same "PVS scores are bounds, not values" trap has
bitten in this project (also in `StyleSilence` and in the initial band logic). It
should be assumed present in any new code that reads root scores.

**d) `ucinewgame` cleared the TT but not the history table.**
A second game in the same process started with move-ordering statistics from the
first game. Measured on `kid-space`: three repeats of the same search in one
long-lived process gave `d4d5, d4d5, f1d3, f1d3` while three fresh processes each
gave `d4d5`. Fixed: `ucinewgame` now calls `reset()`.

---

## 5. The measured tradeoff

| Variety | distinct moves (/6) | tactics2 @20k |
|---|---|---|
| 0 (default) | 1.13 | **30/42 (71.4%)** |
| 30 | **2.25** | 27/42 (64.3%) |

So ~2x the move variety costs ~3 tactics positions (7 points on that suite). That
is the honest price. Variety=0 remains the default and is unaffected; the shipped
engine's strength is unchanged.

Earlier measurements with the bounds bug looked catastrophic (1/42, 0/42). Those
were the bug, not the feature — worth recording so nobody concludes variety is
inherently ruinous.

---

## 6. What this says about the "unexpectable" idea

It is implementable, bounded, and cheap in code. But the tactics cost is real and
measurable, and it is **not** yet measured against humans — the only place it
could pay.

The sharper conclusion: **variety among already-good moves is a small lever.** It
changes which good move you get, not what kind of position you aim for. If the goal
is "feels different", opening choice and game-plan selection are much stronger
levers than move-selection jitter:

- The engine has **no opening book** — it plays the same first move every game.
  A small randomised book changes the character of entire games for ~50 lines and
  near-zero strength cost.
- Root variety changes one move in the middle of a game, which a human barely
  registers.

Ranked by "perceived difference per point of strength", the order is:
1. Opening book + root variety at book level
2. Contempt / play-for-a-win (built, works mechanically, no match-level gain yet)
3. Root variety everywhere (built, costs ~7 tactics points)
4. Human-likelihood depth allocation (not built, needs a human-move model)

---

## 7. Reproduce

```sh
# predictability of the current engine
node chess/unexpect.js --engine chess/engine/target/release/chessbot --nodes 8000 --trials 6 --positions 10

# variety on
node chess/unexpect.js --engine /tmp/var30.sh --nodes 8000 --trials 6 --positions 10

# cost
node chess/tactics.js --engine /tmp/var30.sh --nodes 20000 --epd chess/tactics2.epd --min 0
```

`/tmp/var30.sh` wraps the engine with `--set Variety=30`.
