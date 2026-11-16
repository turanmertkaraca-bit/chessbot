# Chess workbench

Baseline tooling so that "my engine is better" is a number, not a feeling.

## What's here

| Path | What it is |
|---|---|
| `engines/stockfish-19` | Stockfish 19 (official ARM64 universal build, GPL-3.0, see `engines/Stockfish-Copying.txt`) — the reference |
| `engines/random.js` | Legal-random UCI engine — strength floor + harness smoke test |
| `uci.js` | Minimal UCI client (spawn, send, parse `info`/`bestmove`) |
| `bench.js` | Fixed-position benchmark: depth / nodes / movetime, nodes, knps, score |
| `match.js` | Real match runner: rules enforced by an arbiter, opening book, colour reversal, Elo estimate, plus `--cpl` |
| `tools/arbiter/` | Rust arbiter on `shakmaty` — legality, mate/stalemate/insufficient material, perft |
| `openings.epd` | 10 opening positions; each is played twice with colours swapped |

The arbiter is authoritative: an engine that plays an illegal move loses that game,
and mate/stalemate/draw are detected independently of what the engines claim.

## Quick start

```sh
# Strength snapshot of an engine (nodes, knps, scores) on fixed test positions
node chess/bench.js eval --engine chess/engines/stockfish-19 --depth 16

# Time-limited measurement, 4 threads
node chess/bench.js eval --engine chess/engines/stockfish-19 --movetime 1000 --threads 4

# 20-game match against a candidate engine (10 openings x 2 colours)
node chess/match.js --a chess/engines/stockfish-19 --b ./target/release/my-engine \
     --movetime 100 --openings chess/openings.epd --concurrency 4

# Fixed node budget instead of time (removes hardware/hash noise)
node chess/match.js --a chess/engines/stockfish-19 --b ./my-engine --nodes 20000 \
     --openings chess/openings.epd --concurrency 4

# Mean centipawn loss vs Stockfish on a position set — cheap quality proxy
node chess/match.js --cpl --engine ./my-engine --positions chess/openings.epd --depth 10 --refdepth 14
```

Engines must speak UCI. `chess/engines/random.js` is a working example of the minimum
surface (`uci`, `isready`, `position`, `go`, `quit`).

## Baseline: Stockfish 19 on this machine

ARM64, 8 cores, single thread, 64 MB hash, `node chess/bench.js eval --depth 16`:

```
position           depth       nodes     knps     time  score  bestmove
startpos              16       75655      265    286ms   0.39  e2e4
Italian               16      217570      227    957ms   1.09  c2c3
Sicilian              16      202519      163   1242ms   1.08  c1g5
Endgame KRvKR         16      822473      603   1364ms   0.01  b4f4
Kiwipete              16      276660      261   1058ms  -2.22  d5e6
```

NNUE network `nn-1a298aa575a0.nnue` (109 MiB, `(86896, 1024, 32, 32, 1)` architecture),
embedded in the binary, using shared-memory replicas.

## Harness sanity checks

All of these were actually run, to prove the tooling is trustworthy before measuring anything real:

```sh
# Arbiter movegen correctness
$ printf 'perft 5\nquit\n' | chess/tools/arbiter/target/release/arbiter
{"ok":true,"perft":4865609,...}      # canonical perft(5) = 4,865,609

# Stockfish vs legal-random: should be 100%
$ node chess/match.js --a chess/engines/stockfish-19 --b chess/engines/random.js \
    --movetime 30 --openings chess/openings.epd --concurrency 2
A wins 20, losses 0, draws 0  score=100.0%

# Stockfish vs itself: should be ~50%
$ node chess/match.js --a chess/engines/stockfish-19 --b chess/engines/stockfish-19 \
    --movetime 60 --openings chess/openings.epd --concurrency 4
A wins 4, losses 6, draws 10  score=45.0%  elo_diff(A-B)=-34.9

# ACPL must order engines correctly: weak engine high, strong engine ~0
$ node chess/match.js --cpl --engine chess/engines/random.js --positions chess/openings.epd --depth 1 --refdepth 12
10 positions, ACPL=79.1 cp
$ node chess/match.js --cpl --engine chess/engines/stockfish-19 --positions chess/openings.epd --depth 14 --refdepth 14
10 positions, ACPL=0.2 cp
```

ACPL also degrades monotonically with reduced search depth, which is the behaviour you
want from a quality metric:

```
depth  1 -> ACPL 18.4 cp
depth  3 -> ACPL  9.8 cp
depth  6 -> ACPL 10.3 cp
depth 14 -> ACPL  0.2 cp
```

(10 positions is a small sample: depth 6 nudging above depth 3 is noise, not a regression.
Use a few hundred positions for anything you intend to act on.)

Likewise 20 games is far too few to resolve anything below ~50 Elo — the 45% above is noise, not
a bug. Use **at least 200 games** (ideally 1000+) before believing any difference.

## This box throttles — prefer fixed nodes

Wall-clock throughput here is not stable. The same search, same node count, same
bestmove, measured minutes apart:

```
startpos depth 16, 75,655 nodes -> 286 ms   (265 knps)   first run
startpos depth 16, 75,655 nodes -> 1956 ms  ( 39 knps)   later
startpos depth 16, 75,655 nodes -> 4263 ms  ( 18 knps)   later still
```

Node counts and chosen moves are bit-identical; only time moves. The host is
thermally throttled (8 cores, 7 GB RAM, and `uptime` is not even readable).
**Consequence: `--movetime` matches and knps comparisons are unreliable here.
Use `--nodes` for anything you want to compare across sessions.** `--movetime` is
still useful for reproducing what a real user would experience, but re-measure
both engines back-to-back in the same session.

## Reading results honestly

- `+x Elo` from a 20-game match is meaningless; the error bar is roughly `±(700/√games)`.
- Fixed `--nodes` matches isolate search/eval quality and are stable on this host;
  `--movetime` matches measure what you'd actually ship but drift with throttling.
- Report both, and keep the engine binaries and opening book fixed.
- Matches run one engine process per game and one game per core; `--concurrency 4` on
  8 cores is a good balance on this box.
