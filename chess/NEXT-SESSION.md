# HANDOFF — read this first

You are working on **one thing only: the chess engine in `chess/`.** Nothing else
in this repository is your job. See §9 for what to ignore.

Last verified state: `./chess/gate.sh` **PASS** (0 warnings, 14 tests, 26/26 perft,
tactics 12/12, epd audit clean, tactics2 54/84).

---

## 1. What this is

A chess engine in Rust (`chess/engine/`, ~4,600 lines) plus a measurement harness
in Node (`chess/*.js`, 28 tools, no npm dependencies). Goal: a bot that plays
**distinctly from Stockfish**, not a clone and not a stronger engine.
Beating Stockfish is explicitly out of scope.

Repo: `github.com/turanmertkaraca-bit/chessbot` (private).

---

## 2. Start here (5 minutes)

```sh
cd /data/user/0/dev.lumen.app/files/projects/playground
export PATH="$PWD/.toolchain/rust/bin:$PATH"
export CARGO_HOME="$PWD/.toolchain/cargo"
export RUSTUP_HOME="$PWD/.toolchain/rustup"

./chess/gate.sh --fast     # must PASS before you trust anything
./chess/gate.sh            # full, includes the 84-position suite
```

If the gate fails, **stop and investigate** — do not build on a broken base.

**If a build fails, note that `grep -c '^warning'` returns 0 on a failed build.**
That exact mistake caused several measurements to run against a stale binary.
`gate.sh` now checks the exit status; keep it that way.

---

## 3. Read in this order

| # | File | Why |
|---|---|---|
| 1 | `chess/FINDINGS.md` | **All verdicts with n and CIs.** The single most important doc. |
| 2 | `chess/DISTINCT.md` | Distinctiveness metric, what produces it, where it saturates |
| 3 | `chess/FEATURES.md` | Every UCI option, what's built, what's rejected and why |
| 4 | `chess/READY.md` | Option defaults, dataset discipline, the `distinctGames` trap |
| 5 | `chess/CRASH-BUG.md` | King-capture panic — don't reintroduce it |
| 6 | `chess/HANG-ISSUE.md` | Why `batch.js` can wedge the shell |
| 7 | `chess/ENDGAME.md`, `chess/HUMAN-OPPONENT.md`, `chess/VARIETY-RESULTS.md` | Per-topic detail |

`chess/HANDOFF.md` and `chess/STYLE-RESULTS.md` are **partly stale** — their
headline figures predate fixes. Read them for history, not for numbers.

---

## 4. Measured state (all at fixed nodes)

| | value |
|---|---|
| Strength vs SF@1320 | **~77–78%** (n≈210), CI ≈ [73, 83] |
| Corrected baseline it improved from | 64.4% (n=260) |
| Move agreement with Stockfish | **20%** (reproducible, n=20 positions) |
| Cost of that divergence | **14cp** median |
| Nodes to depth 8 (efficiency metric) | **1,385,981** (was 1,213,077 before R=18) |

**The default is now `StyleRestriction=18`**, raised from 14 on matched evidence:
same distinctiveness, lower cost per move, no measurable strength change (n=200,
−1.7pts, p=0.69). It does cost +14% nodes. `StyleRestriction=26` reaches **10%**
agreement for about −6.6 points (n=212, p=0.12) -- an option, not a default.

### The most important finding

**The engine is SEARCH-limited, not eval-limited.** Measured on the same 10
openings, both colours:

| our nodes/move | score |
|---|---|
| 5,000 | 65.0% |
| 40,000 | **90.0%** |

8× the thinking is worth +25 points. **This is why six evaluation terms have
failed** — they add per-node cost and buy nothing the eval was missing. Optimise
nodes-per-ply; be very suspicious of new eval terms.

---

## 5. Methodology rules — violating these has wasted whole sessions

1. **n ≥ 200 before believing anything.** At n=20 the CI is ±18 points. One game
   at n=4 is 25 points.
2. **Compare with `node chess/compare.js <base> <new>`** — it reports the
   *difference* CI and a paired-by-opening analysis. Overlapping individual CIs
   are not evidence either way.
3. **Always `--maxplies 400`.** The old default of 200 truncated a quarter of
   games and scored them as draws, inflating the baseline by 8 points.
4. **Check `distinctGames` in `report()`.** The engine is deterministic; rows can
   be far fewer games than they appear. `report()` warns; heed it.
5. **Never believe a constructed test over a match.** Six terms improved tactics
   *and* depth and still lost games.
6. **nps is unusable on this box** (`energy_step` governor: the same build once
   measured 27k, 26k and 78k nps). Use `node chess/nodes-depth.js`, which is
   deterministic to the node.
7. **Background processes do not survive between tool calls.** Use
   `batch.js --seconds` and let it exit; it resumes from JSONL.

---

## 6. Tools worth knowing

| Tool | Purpose |
|---|---|
| `gate.sh` | the verification gate; run before/after every change |
| `batch.js` | resumable match runner → `chess/data/*.jsonl` |
| `compare.js` | difference CI between two datasets |
| `nodes-depth.js` | clock-independent efficiency (lower is better) |
| `distinct.js` | agreement with Stockfish + centipawn cost |
| `signature.js` / `stability.js` | what kinds of moves it plays; is the profile stable across depth |
| `tactics.js` + `tactics2.epd` | 12 curated + 84 generated, audited positions |
| `epd-audit.js` | catches ambiguous/decided test positions |
| `entropy.js` | how much choice our move gives the opponent |
| `profile.js` | classify opponent errors by type |
| `simplify.js` | does it trade when ahead? |
| `play.js` | **playable** vs the bot in a browser (`./chess/play.sh`) |
| `lichess-bot.js` | honest Lichess bot integration (needs `LICHESS_TOKEN`) |

---

## 7. Open work, in priority order

1. **Node efficiency.** The only lever with a demonstrated mechanism. Baseline
   1,213,077 nodes-to-depth-8. Two attempts this session failed and were reverted
   (cheap qsearch ordering, counter-move) — but the metric caught them, so it works.
2. **`Flavour` needs candidate re-scoring.** Built and correct, but a no-op:
   after requiring exact scores the candidate set collapses to one move. To make
   it bite, re-score candidates with full windows (`StyleSilence` does this) and
   measure whether the distinctiveness gain justifies the depth cost.
3. **`SigBishop`** shifts the signature (38%→44% bishops), tactics flat, match
   −1.7 pts (p=0.74, n=145). Untested at n≥200.
4. **Opponent modelling** — `profile.js` works (56% of SF@1320's errors are
   quiet-threat misses). Nothing consumes the profile yet. Real value needs human
   data, which `lichess-bot.js` can now collect.
5. **Long games** are the measured weakness (~44% at 200+ plies) and nothing has
   moved it. Losses average 230 plies — positional grind-downs, not tactics.

---

## 8. Do not repeat

- `StyleRetention` > 0: once measured −14 pts (on an older build); on the current
  build it is neutral (−1.0, p=0.81). Neither result supports enabling it.
- Reverse futility: **improved tactics and depth**, lost 6.7 points.
- Endgame king-drive: fixed KQ (45→23 plies), match −1.7 pts.
- Contempt as a fixed number: works mechanically, never helped. Draws are only
  **4.8%** of games pooled (n=896), so the ceiling is tiny.
- **PVS scores are bounds, not values.** This has bitten **four times**. Any code
  reading root scores must require `exact`.
- Don't measure opponent-modelling against Stockfish — its weakness is randomised
  noise. Use `HumanMode`.

---

## 9. OUT OF SCOPE — not your job

This repository contains **other unrelated projects**. Ignore them completely:

- `port/`, `spindle/`, `docs/`, `.github/` — a separate Android/APK port effort.
- Any Minecraft/bot/fnport material in the working tree.
- The 32 uncommitted changes in `git status` belong to those projects, not to you.

**Your entire scope is the `chess/` directory.** Do not modify, delete, commit, or
"tidy" anything outside it. If a task seems to require touching another directory,
stop and ask.

---

## 10. If you have one hour

```sh
./chess/gate.sh                       # confirm the base
node chess/nodes-depth.js             # record the baseline: expect 1,213,077
# pick ONE efficiency idea, implement it, re-run nodes-depth.js
# if better AND tactics unchanged (54/84), run:
node chess/batch.js --tag test --games 400 --seconds 350 --concurrency 2
node chess/compare.js mob test        # needs n>=200 before believing anything
```
