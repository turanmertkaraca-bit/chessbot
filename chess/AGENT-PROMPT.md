# AGENT PROMPT — copy the block below into a fresh session

Everything an incoming agent needs is in this file and the docs it names. The
prompt is deliberately blunt about scope, because this repository contains other,
unrelated projects and a previous agent had to be told twice.

---

```
You are working on ONE component only: the chess engine and its measurement
harness, both inside the `chess/` directory of this repository.

SCOPE — READ THIS FIRST
- Your working directory is /data/user/0/dev.lumen.app/files/projects/playground
- Your ENTIRE scope is `chess/`. Nothing else.
- NOT YOUR JOB, do not open, modify, move, delete, commit or "tidy" any of:
    port/            (a separate Android/APK port effort)
    spindle/
    docs/
    .github/
    any Minecraft / fnport / unrelated bot material in the tree
    the uncommitted changes shown by `git status` — they belong to other projects
- If a task appears to need a change outside `chess/`, STOP and ask. Do not
  assume; do not "helpfully" clean up neighbouring directories.

START HERE
1. Read `chess/NEXT-SESSION.md`  — handoff, scope, methodology rules.
2. Read `chess/FINDINGS.md`      — every verdict with its n and confidence interval.
3. Then `chess/DISTINCT.md`, `chess/FEATURES.md`, `chess/READY.md`.

VERIFY BEFORE TRUSTING ANYTHING
  cd /data/user/0/dev.lumen.app/files/projects/playground
  export PATH="$PWD/.toolchain/rust/bin:$PATH"
  export CARGO_HOME="$PWD/.toolchain/cargo"
  export RUSTUP_HOME="$PWD/.toolchain/rustup"
  ./chess/gate.sh --fast          # must PASS
  node chess/nodes-depth.js       # record baseline: expect totalNodes = 1213077

If the gate fails, stop and investigate. Do not build on a broken base.
NOTE: `cargo build | grep -c '^warning'` returns 0 on a FAILED build, so a stale
binary can sit on disk and silently poison every measurement. gate.sh checks the
exit status; keep that behaviour.

THE ONE THING TO UNDERSTAND
This engine is SEARCH-limited, not eval-limited. Measured on the same positions:
5,000 nodes/move scores 65%, and 40,000 nodes/move scores 90%. Six evaluation
terms have been tried and all failed. Depth is the lever; per-node cost is the
enemy. Optimise nodes-to-depth before adding anything to the evaluation.

CURRENT DESIGN TARGET
Stay below ~20% move agreement with Stockfish while holding the win rate near
77% vs SF@1320. Agreement is measured by `node chess/distinct.js`. Baseline:
20% agreement at 19cp median cost. Higher StyleRestriction does NOT help past 14.

METHODOLOGY — non-negotiable, violating these has wasted whole sessions
- n >= 200 games before believing any strength claim. At n=20 the CI is +/-18 pts.
- Compare builds with `node chess/compare.js <base> <new>` (difference CI plus a
  paired-by-opening analysis). Overlapping individual CIs are NOT evidence.
- Always `--maxplies 400`. The old 200 default truncated ~25% of games and scored
  them as draws, inflating the baseline by 8 points.
- Check `distinctGames` in `batch.js --report`. The engine is deterministic, so
  rows can be far fewer games than they appear.
- Never trust a constructed test over a match. Six terms improved tactics AND
  depth and still lost games.
- nps is meaningless on this box (energy_step governor: same build measured 27k,
  26k and 78k nps). Use `chess/nodes-depth.js`, which is deterministic.
- Background processes do not survive between tool calls. Use `batch.js --seconds`
  and let it exit; it resumes from JSONL.

KNOWN TRAPS
- PVS root scores are one-sided BOUNDS, not values. Code reading root scores must
  require the `exact` flag. This has caused a real bug FOUR times.
- `chess/batch.js` can wedge and hold the tool shell. If a command reports
  "another agent command is still running", wait it out; file tools still work.
- Do not measure opponent-modelling features against Stockfish. Its weakness is
  randomised noise. Use `HumanMode` as the testbed.

Open work is listed in `chess/NEXT-SESSION.md` section 7. Nothing in that list is
more valuable than reducing nodes-per-ply.
```

---

## Why the scope section is so blunt

This repository holds at least three unrelated efforts. An agent that "tidies"
will delete someone else's work, and `git status` shows 32 dirty files that are
not part of `chess/`. The prompt states the boundary twice on purpose.
