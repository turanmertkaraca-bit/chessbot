# Game viewer

Step through a recorded game between chessbot and Stockfish in a browser, with
Stockfish's evaluation at every position.

## Run it

```sh
./chess/watch.sh          # or: ./chess/watch.sh 8081
```

Then open the address it prints:

- on this machine: `http://localhost:8080`
- **on your phone** (same wifi): `http://192.168.1.10:8080`

Phone layout: the board fills the screen width, a 4-button row sits under it
(`|◀  ◀  Next ▶  ⏭`), and below that are the eval panel and a tappable move
list. The big **Next ▶** button is sized for thumbs.

On desktop: arrow keys step, Home/End jump.

## What you're looking at

| Element | Meaning |
|---|---|
| Eval bar | Stockfish's assessment, White's point of view. Longer white = White better |
| Green moves in the list | played by chessbot |
| Orange moves | played by Stockfish |
| "Stockfish eval" | centipawns from White's side. `-1.50` = Black is better by 1.5 pawns |
| "Search depth" | depth of the search that produced the move |

Each move carries a highlight of its from/to squares.

## Regenerate the game

```sh
node chess/gen-game.js --our-nodes 5000 --sf-elo 1320 --out chess/public/game.json
```

Options:

| Flag | Meaning |
|---|---|
| `--our-nodes N` | chessbot's thinking budget per move (default 5000) |
| `--sf-elo N` | Stockfish strength limit, 1320–3190 (default 1320) |
| `--sf-skill N` | Stockfish `Skill Level` 0–20, a weaker and more erratic limit |
| `--our-black` | play chessbot as Black instead of White |
| `--maxplies N` | hard cap (default 200) |
| `--out path` | where to write the JSON |

Generation takes 3–9 minutes depending on the ply count, because Stockfish
evaluates every position twice (once for the analysis panel, once to value the
moves).

## The served game

`chess/public/game.json` — chessbot (White) vs Stockfish @ 1320, 5000 nodes/move.

- 120 plies, drawn at the ply cap
- largest evaluation swing in the whole game: **7.3 pawns**
- opening: `Nc3 Nf6 Nf3 Nc6 d4 d6 Bg5 d5 e3 Bg4`

This was the most balanced of five generated games. Others are honest but ugly:
one had our bot at −14 pawns, another at −10. Those were discarded on purpose —
this is a demo of the engine's *style*, not a highlight reel, and
`game.json` at least shows it holding its own.

## Files

| File | Purpose |
|---|---|
| `chess/server.js` | static file server, binds `0.0.0.0` so phones can reach it |
| `chess/public/index.html` | the whole viewer (no dependencies, no build step) |
| `chess/public/game.json` | the recorded game |
| `chess/gen-game.js` | plays a game and records every position |
| `chess/watch.sh` | convenience wrapper |

## Note on background processes

The server must run in the foreground of a real terminal (`./chess/watch.sh`).
Backgrounded processes do not survive between agent tool calls in this
environment, so it cannot be left running here — start it yourself when you
want to watch.

---

# Speed notes (2026-11-09)

`ladder.js` was the main time sink and it was **not** CPU-bound. Three fixes:

| Fix | Effect |
|---|---|
| Games ran **sequentially** (1 of 6 cores) | now parallel workers, default `--concurrency 3` |
| Stockfish opponent used **200k nodes** per move (900ms) | now `--sfnodes 40000` (169ms) by default |
| `sf-limit.js` wrapper spawn cost (855ms/game) | unchanged, but amortised by parallelism |

**Measured: 40 games went from ~11 minutes to 67 seconds (~12x).**

Concurrency tuning (40 games, floor level):

| concurrency | time | score |
|---|---|---|
| 3 | **67s** | 94% |
| 4 | 138s | 85% |
| 6 | 80s | 85% |

3 is fastest: 4+ oversubscribes 6 cores with two engines per game, and results
get noisier. Do not raise it just because the box has cores.

**Caveat on `--sfnodes`:** node count does change Stockfish's moves at the 1320
setting (only 1 of 5 test positions gave an identical move at 20k vs 200k). So
40k is a speed/realism trade, not equivalent to the old 200k. Comparisons made
before and after this change are not directly comparable — rerun the baseline
if you need one.

## Would GitHub Actions be faster?

Partly, but it is not the win it looks like:

- Runners are x86_64 and likely faster per core than this ARM box (currently
  throttled to ~1.6GHz of a 2.2GHz max).
- Free-tier gives 4-core runners, and **multiple jobs run in parallel**, which
  is real parallelism beyond our 6 cores.
- But: queue latency of 30s-2min per workflow, a cold Rust build each run, and
  we cannot push at all right now because this repository's object store is
  damaged (`fatal: bad object HEAD`).

Verdict: worth it for large batches (1000+ game matches) once the repo is
repaired, not for the fast experiment loop. Local is now fast enough that the
bottleneck has moved to *design*, not compute.
