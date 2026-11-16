# HANDOFF — chess engine project

Written at the end of a ~400k-token session. Read this first, then `chess/HANDOFF-NEXT.md`
for the exact next steps.

---

## 1. What this project is

A chess engine written from scratch in Rust (`chess/engine/`), plus a measurement
harness (`chess/*.js`). The goal is **not** to beat Stockfish 19 (3650 Elo,
impossible here) but to build an engine with a *distinctive, long-term positional
style* that is strong in its own right.

**The user's stated priorities, in order:**
1. Style — "cold, calculative, thinks further ahead than a normal bot"; avoids
   trivial material grabs; prioritises long-term stability and control.
2. Distinctiveness — should NOT look like Stockfish. Explicitly not a clone.
3. Strength — beat Stockfish at its lowest setting (done); mid setting is aspirational.

The user has seen one demo game and said it "doesn't look much distinct from
Stockfish" and "jumped too hard on piece trading". Treat that feedback as the
current open problem.

---

## 2. Current verified state (re-measure these, do not trust blindly)

Run from `/data/user/0/dev.lumen.app/files/projects/playground`:

```sh
export PATH="$PWD/.toolchain/rust/bin:$PATH"
export CARGO_HOME="$PWD/.toolchain/cargo"
export RUSTUP_HOME="$PWD/.toolchain/rustup"
```

| Check | Command | Expected |
|---|---|---|
| Builds, zero warnings | `cd chess/engine && cargo build --release` | 0 warnings |
| Unit tests | `cargo test --release` | 12 passed |
| Movegen correctness | `./chess/engine/target/release/chessbot perft` | 26 OK, 0 MISMATCH |
| Tactics guardrail | `node chess/tactics.js --engine chess/engine/target/release/chessbot --nodes 20000` | 11/12 (91.7%) |
| Style metric | `node chess/styleband.js --engine chess/engine/target/release/chessbot --nodes 8000 --positions 28` | styleRank ≈ 0.08–0.21 |

> **SUPERSEDED — see `chess/SESSION-RESULTS.md`.** The 72.2% figure below is a
> measurement artefact: the 200-ply cap scored truncated games as draws, and games
> running past 200 plies actually scored 38%. Corrected baseline at 400 plies is
> **64.4% [58.6, 70.2] (n=260)**; after this session's fixes it is **77.9%
> [73.1, 82.7] (n=283)**. `StyleRetention=8` cost 14 points and is now 0.

**Strength, n=117, floor level** (`chess/data/base8.jsonl`) — OBSOLETE:
`72.2%` vs Stockfish@1320, 95% CI [64.1, 80.3] → **+166 Elo, CI [101, 245]**.

**Mid level (SF@2250): ~11–15%.** Statistically indistinguishable across three
different builds. This is a wall, not a tuning problem.

---

## 3. Repository layout

```
chess/
  engine/src/
    attacks.rs   magic bitboards, precomputed tables
    board.rs     position, movegen, make/unmake, Zobrist, mailbox
    eval.rs      hand-tuned evaluation (material, PST, pawns, king safety, mobility)
    persona.rs   STYLE LAYER — 7 runtime-tunable weights (see §4)
    search.rs    alpha-beta, PVS, TT, null-move, LMR, aspiration, qsearch
    see.rs       static exchange evaluation
    tt.rs        transposition table
    uci.rs       UCI front end + style option handling
    perft.rs     canonical perft suite
    tests.rs     12 unit tests
  engines/
    stockfish-19       official ARM64 build, GPL-3.0
    sf-limit.js        wrapper: sets UCI_Elo / Skill via options
    with-options.js    generic UCI option injector (wraps any engine)
    random.js          legal-random engine, harness smoke test
  tools/arbiter/       Rust arbiter on shakmaty: legality, mate/draw detection,
                       perft, divide. AUTHORITATIVE for game rules.
  public/              game viewer (index.html + game.json)
  data/                match results (*.jsonl), see §6
  *.js                 harness (see §5)
  *.md                 docs (see §8)
```

Engine: **3,453 lines Rust**. Harness: **3,387 lines JS**. No npm dependencies
anywhere; Node builtins only.

---

## 4. The style layer (`chess/engine/src/persona.rs`)

Seven UCI spin options, all runtime-settable, all currently at these defaults:

| Option | Default | What it does | Range |
|---|---|---|---|
| `StyleRestriction` | **14** | reward for reducing opponent's pseudo-legal move count vs 32 | -20..40 |
| `StyleRestrictionRef` | 32 | the neutral branching factor | 10..60 |
| `StyleRestrictionClamp` | 10 | cap on the mobility difference used | 0..30 |
| `StyleSteadiness` | **6** | penalty per own non-pawn piece on an enemy-attacked square | -20..20 |
| `StyleRetention` | **0** (was 8 — measured to cost 14 pts) | penalty for non-pawn material having left the board (+queen bonus) | -10..20 |
| `StyleStructure` | **6** | supported pawns vs doubled/isolated | -10..20 |
| `StyleMinEval` | -80 | style only applies when our static score ≥ this | -400..200 |

Set them with `node chess/engines/with-options.js --engine <path> --set Name=Value`.

**Design rule that must not be broken:** material scoring stays dominant. All
style terms together top out well under a pawn (100cp), and `StyleMinEval`
prevents style from overriding evaluation when losing.

### Style effectiveness — measured

`styleband.js` answers: *among moves within 40cp of Stockfish's best, does our
engine pick the most restrictive one?* `styleRank` 0 = most restrictive
available, 1 = least, 0.5 = random chooser.

| Config | styleRank |
|---|---|
| style off | 0.449 |
| **current defaults** | **0.076–0.214** |

That is a large, real effect. It is also **not what the user says they want** —
see §9.

---

## 5. Harness tools

All CommonJS, Node builtins only, all verified working.

| Tool | Purpose | Typical command |
|---|---|---|
| `batch.js` | **resumable** match runner, writes JSONL | `node chess/batch.js --tag X --games 200 --seconds 480` |
| `ladder.js` | 3-level SF test (floor/mid/top) | `node chess/ladder.js --level floor --games 40` |
| `tactics.js` | 12-position tactics guardrail | `--nodes 20000` |
| `styleband.js` | style rank within quality band | `--positions 28` |
| `depth.js` | depth reached at fixed node budgets | `--budgets 2000,8000` |
| `tune.js` | weight sweep, reuses one engine process | `--nodes 6000` |
| `positional.js` | position-level style+strength profiler | `--nodes 8000` |
| `style.js` | game-level style metrics (captures, trades…) | `--games 3` |
| `match.js` | rule-enforced match, `--cpl` mode | `--a X --b Y` |
| `gen-game.js` | records a full game to JSON for the viewer | `--our-nodes 5000` |
| `server.js` / `watch.sh` | serve the game viewer | `./chess/watch.sh` |
| `divide.js` | perft divide diff vs arbiter (bug isolation) | `"<FEN>" <depth>` |
| `nps.js` | nodes/sec vs Stockfish | — |

**`batch.js` is the important one.** It appends each finished game to
`chess/data/<tag>.jsonl` and resumes from that file, so a run spanning several
invocations yields one dataset. This is what makes VM spot instances viable later.

---

## 6. Data discipline (learned the hard way)

`chess/data/` holds JSONL, one game per line.

**Known-good dataset:** `base8.jsonl` — n=117, 72.2% vs SF@1320, CI ±8.1.
Config: current defaults, `nodes 5000` ours vs `40000` Stockfish, maxplies 200.

**Files deleted on purpose:** `probe.jsonl` and `ret0.jsonl` were discarded
because the JSONL format at the time did **not record which engine config
produced them**, so they could not be interpreted. This is now fixed — every row
carries a `cfg` object. **Never delete that field.**

**Hard-won methodology rules (violating these wasted most of a session):**
1. **n=4 and n=8 are noise.** One game = 25 or 12.5 points. A 4-game run swung
   from 13% to 38% to 0% with no code change. Four working search improvements
   were reverted on that basis and thrown away for nothing.
2. **n≥200 before believing anything.** At n=200 one game is 0.5 points → ±60 Elo
   resolution. At n=117 we have ±8 points (±72 Elo).
3. **Never compare timings across sessions.** See §7.
4. **Always report the confidence interval**, not a point estimate.

---

## 7. Machine characteristics — IMPORTANT

`/data/user/0/dev.lumen.app/files/projects/playground` runs on **ARM64, 6 usable
cores, 7.3 GB RAM**. Do not assume x86.

- **The CPU governor is `energy_step`** and cores sit between **728 MHz and
  1586 MHz** with a 2210 MHz max. Clock speed varies *per core* and *over time*.
- This is **power/energy throttling, not thermal**. Sustained load drops clocks.
- Consequence: **wall-clock measurements are unreliable; fixed `--nodes` is the
  only stable methodology.** Throughput has been observed from 308k to 526k nps
  for identical work.
- An earlier session concluded "thermal throttling of 15×"; that was wrong. It
  was mostly CPU contention from leftover engine processes. Both explanations
  are documented in `chess/BASELINE.md`; trust neither without re-measuring.

**Practical guidance:** prefix long runs with the `timeout` that fits the tool
window; prefer `batch.js` with `--seconds` so it exits cleanly and resumes.
Background processes (`nohup`, `setsid`, `disown`) **do not survive between tool
calls** in this environment — plan around that.

---

## 8. Docs already written

| File | Contents |
|---|---|
| `chess/REPORT.md` | Full project status report, honest about limits |
| `chess/BASELINE.md` | Measurements, Phase A progress table, the throttling correction |
| `chess/STYLE-RESULTS.md` | Style work, `styleband` design, the wrong-metric story |
| `chess/BUGS.txt` | Three bug reports with reproductions |
| `chess/WATCH.md` | Game viewer usage + the 12× speedup writeup |
| `chess/exp/PROTOCOL.md` | Subagent experiment protocol and results |
| `chess/exp/RESULTS.md` | Four evaluation architectures tested; none beat baseline |

---

## 9. The central unsolved problem

**The user does not think the engine looks distinctive.** Direct quote: *"it
doesnt look much distinct from stockfish tbh.. it jumped too hard on piece
trading tho.. this is not the cold calculative always thinks more steps ahead
game ive wanted to see."*

Three things were tried:

1. **Restriction / prophylaxis / space / contempt evaluation terms.**
   Measured by `styleband`: works (rank 0.449 → 0.076). But a watching human does
   not perceive it. Restriction is real and measurable but invisible in one game.

2. **`StyleRetention` rewritten** to penalise trades rather than reward holding
   material. Reduced captures 4/12 → 3/12 on a test set. **Effect on strength is
   NOT statistically established** — n=30 runs gave 75% / 80% / 65% for
   retention 0 / 8 / 16, i.e. all within noise.

3. **Phase A search work** bought +26% depth (median 5 → 6 plies at 8k nodes) and
   did not convert into strength or into perceived character.

**The likely truth:** "cold, deep, calculative" is a *search* property. Depth is
the currency, and Phase A's 38–40× node-inefficiency versus Stockfish was
addressed only partially. More evaluation terms will not produce that feeling.
The honest options are laid out in `chess/HANDOFF-NEXT.md`.

---

## 10. Things that were tried and reverted (do not repeat blindly)

Phase A added four search improvements, then reverted all four based on n=4
noise. **They may well have been correct.** Re-test properly at n≥200:

- log-scaled LMR table (replacing `1 + moves/8`)
- reverse futility pruning
- internal iterative deepening (this one did clobber `pv[ply]` — likely a real bug)
- history gravity (age towards 0 instead of `/= 8`)

Four evaluation architectures were built in `chess/exp/` (mobility, prophylaxis,
space, contempt) and **none beat baseline** at n=40. `space` and `contempt` are
the most promising. All four still exist as separate buildable copies.

---

## 11. Standing rules

1. Read before writing.
2. Verify everything you report — never claim a result you have not run.
3. Report confidence intervals and sample sizes.
4. Never weaken a guardrail (perft, tests, tactics) to make a number look better.
5. **Do not use subagents for engine code.** Subagents delivered 2 of 5 tasks
   this session; two produced working code with no wiring or fake tests. If used,
   give the deliverable FIRST and analysis second, and verify independently.
6. Say plainly when something is impossible. Beating Stockfish 19 is impossible
   here; the user knows and accepted this.

---

## 12. Transfer package (for the VM feature the user is adding)

`chess-transfer.tar.gz` (275 KB) sits in the playground root and contains
everything needed to rebuild on a VM: engine source, arbiter, all harness JS,
docs. Excluded: `target/`, the Stockfish binary (downloaded by the setup script),
`data/`, and `public/game.json`.

```sh
# rebuild the tarball after changes
tar czf chess-transfer.tar.gz --exclude=target --exclude=stockfish-19 \
    --exclude=data --exclude=public/game.json chess/

# on a fresh VM
scp chess-transfer.tar.gz user@vm:~ && ssh user@vm 'sh chess/setup-vm.sh'
```

`chess/setup-vm.sh` installs Node, Rust, build tools, downloads Stockfish for
x86-64, builds both Rust crates, and runs the verification gate. It refuses to
proceed silently if any check fails.

**VM choice warns against burstable instances** — B-series `s` variants in Azure,
`t`-series in AWS, `e2` in GCP. They use a CPU credit system and throttle on
sustained load, which is exactly the failure mode of the local dev box (see §7).
Use `*ms` or D/F-series.

Run long batches inside `tmux` so they survive SSH disconnects; `batch.js`
resumes from JSONL regardless.
