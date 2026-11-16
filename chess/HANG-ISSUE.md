# KNOWN ISSUE — batch.js can hang and hold the tool shell

**Status: PARTIALLY FIXED (applied, not yet compiled/run).**
**Impact: has cost real session time twice.**

---

## What was applied

Two changes to `chess/batch.js`, both needing a syntax check and a smoke test
before they are trusted:

1. **Per-game hard deadline.** `playOne` is now a thin wrapper that races
   `playOneInner` against a `setTimeout` guard (default 240 s, `opts.hardTimeoutMs`
   to override). A wedged game resolves to
   `{ result: 'void', status: 'timeout', timedOut: true }` instead of blocking the
   whole process. This directly addresses the cause: the run-level `--seconds`
   deadline is only checked *between* games.

2. **`report()` no longer counts void rows as draws.** It filters to
   `1-0`/`0-1`/`1/2` and reports `voidGames` separately. Previously a `void` row
   fell into the `else d++` branch, so **a crash or hang silently scored half a
   point** — the same class of bug as the 200-ply cap, which inflated this
   project's baseline by 8 points.

## What is NOT fixed

**Reaping the abandoned game's engines.** When the guard wins the race,
`playOneInner` keeps running and still owns two engine processes. The obvious
`process.kill(-process.pid)` would kill the harness itself, and the timeout path
has no handles to the children. The correct fix is for `playOneInner` to register
its engines in a module-level set that the timeout path can close — deliberately
not attempted rather than attempted wrongly.

Consequence: a timed-out game can leak two engine processes (~250 MB with
Stockfish's NNUE). `report()` now surfaces `voidGames`, so this shows up as a
number instead of silent memory loss. `free -m` repeatedly showed ~5 GB used with
no visible engines earlier in this project, which is consistent with this leak.

**Verification still owed on the applied changes:**
- `node --check chess/batch.js`
- a smoke run: 4 games, short window, confirm it always exits and that `report()`
  shows `voidGames` if any game times out


A `batch.js` run stops making progress (JSONL stops growing) and never exits,
even though `--seconds` was given. Subsequent shell invocations fail with
`another agent command is still running`, so the whole tool surface is blocked
until the process dies. File reads and edits keep working, which is how progress
was possible at all.

## Why it happens

`batch.js` bounds itself with a wall-clock deadline:

```js
const deadline = Date.now() + (+arg('seconds', 540)) * 1000;
const worker = async () => {
  while (next < pending.length && Date.now() < deadline) {
    ...
    const r = await playOne({...});
```

Three ways that deadline is bypassed:

1. **The deadline is only checked between games.** Once `playOne` is entered it
   runs to completion. A single game can take arbitrarily long: `maxPlies` is 400,
   and a long endgame at 5000 nodes on a throttled core (728 MHz) is minutes.
2. **`Engine.search` waits up to 10 minutes per call** (`readUntil(..., 600000)`).
   If an engine wedges — which the king-capture panic used to cause — the await
   hangs for 10 minutes, and `playOne` retries three times, so **30 minutes** for
   one position.
3. **`uci.js` `quit()` only SIGKILLs after a 300 ms grace**, but if the process is
   `panic = "abort"`-dead or a wrapper (`with-options.js`, `sf-limit.js`) is mid
   relay, the child can survive and keep the parent's stdio open. `playOne` then
   awaits forever on a pipe that will never close.

The combination means one bad game can hold the shell for tens of minutes.

## Patch

Add a hard per-game timeout inside `playOne`, so a wedged game is abandoned and
recorded rather than blocking. Insert near the top of `playOne` in `chess/batch.js`:

```js
async function playOne(opts) {
  // HARD DEADLINE PER GAME. The run-level `--seconds` deadline is only checked
  // between games, so a single wedged game (a hung engine, or a 400-ply endgame
  // on a throttled core) could hold the whole process -- and the tool shell --
  // indefinitely. This bounds one game regardless of what the engines do.
  const HARD_MS = opts.hardTimeoutMs || 240000;
  return await Promise.race([
    playOneInner(opts),
    new Promise((resolve) => setTimeout(() => {
      try { /* engines are best-effort; children are SIGKILLed by Engine.quit */ } catch {}
      resolve({ result: 'void', plies: 0, status: 'timeout', illegal: false,
                gameHash: 'timeout', timedOut: true });
    }, HARD_MS)),
  ]);
}

async function playOneInner(opts) { /* the existing body */ }
```

Two follow-ups worth doing at the same time:

1. **`Engine.quit()` should kill the process GROUP**, not just the direct child.
   The wrappers spawn grandchildren (`node` -> `chessbot`); SIGKILLing only the
   node wrapper leaves the Rust engine alive holding memory. There is evidence of
   this in this project's history — `free -m` repeatedly showed ~5 GB used with no
   visible engine processes.
2. **`report()` should surface `status: "timeout"` and `result: "void"` counts.**
   Right now a `void` row is counted as a draw (it is neither `1-0` nor `0-1`),
   so **a crash or a hang inflates the score**. That is the same class of bug as
   the 200-ply cap, which scored truncated games as draws and inflated the
   baseline by 8 points.

## Verification for the patch

- Force the condition: run with `--games 4 --seconds 30 --maxplies 400` on a
  deliberately slow opponent and confirm the process always exits within
  `4 * HARD_MS` even if games are unfinished.
- Confirm a timed-out game is recorded with `timedOut: true` and that `report()`
  lists it separately rather than counting it as a draw.
- Confirm `distinctGames` is unaffected.

## Workaround until patched

Use short `--seconds` windows (300 or less), and re-invoke to resume — `batch.js`
resumes from JSONL, so nothing is lost. If the shell does lock, it recovers on its
own eventually; file reads and the `write`/`edit` tools still work in the meantime.
