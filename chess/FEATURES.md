# FEATURES — what is actually built

Every option here defaults to the measured-good configuration, so the shipped
engine is unchanged. All are runtime-switchable via UCI.

**Verification: `./chess/gate.sh` PASS** — 0 warnings, 14 tests, 26/26 perft,
tactics 12/12, epd audit 0 problems, tactics2 54/84. Nodes-to-depth-8 unchanged at
**1,213,077** (so none of these cost depth when off).

---

## Built and working

### 1. `Provoke` (0/1, default 0) + `ProvokeBand` (0-200, default 30)

In positions within `ProvokeBand` cp of equal, prefer the root move that leaves the
opponent the most replies that are actually bad for them.

**Safe by construction.** Candidates come only from moves the completed iteration
already scored within the band of the best *and* within the band of equal (0.00).
It reorders balanced positions; it cannot turn a win into a loss. If we are better
than +band it does nothing — there is nothing to provoke about.

Uses a **static** threat count (`persona::provocation_of`), not a search, because
searching each opponent reply would cost more depth than the term could win back.

Measured: changes the move on **2 of 28** middlegame positions. Conservative.

### 2. `Criticality` (0/1, default 0)

Prints `info string criticality N` per search — a cheap signal of whether the
position is sharp (many commitments, long PV) or quiet. Read-only: it reports, it
does not change play. Exists so the signal can be correlated with outcome *before*
anything is built on it.

### 3. `Rematch` (0/1, default 0)

Prefers a near-equal root move that has NOT been played before in this exact
position. The engine is fully deterministic, so against the same opponent it
replays the identical game — the most exploitable property a bot can have.
Disabled by default and needs harness support to supply the history.

### 4. `Variety` / `VarietySeed` / `VarietyMaxBand`

Random choice among near-equal root moves. Measured effect on opponent choice:
**reply spread 4.5 → 5.67** (`chess/entropy.js`). Costs ~7 tactics positions at
band 30, zero at default.

### 5. `HumanMode` / `HumanBlind` / `HumanTopK`

Not a playing feature — a **testbed**. An opponent that deliberately misses quiet
threats at a controllable rate. The only way to measure opponent-modelling ideas,
because Stockfish's weakness is randomised noise with nothing to exploit.

### 6. `Contempt` (-150..150, default 0)

Makes a draw worth non-zero. Works mechanically (draw rate 2.9% → 0.9%) but has
**never improved a match score**, and the measured ceiling is low: draws are only
**4.8%** of games pooled over n=896, and roughly half are insufficient material.

---

## Measured and rejected — do not re-add on faith

| Feature | Constructed evidence | Match |
|---|---|---|
| `StyleRetention` > 0 | avoids trades, lengthens games 106 → 154 plies | **−14.0 pts** |
| Reverse futility | tactics +1, depth +0.4 | −6.7 pts |
| Endgame king-drive | KQ 45→23 plies | −1.7 pts (kept, correctness only) |
| History gravity | tactics −1 | not carried |
| IID | no change | not carried |
| Cheap qsearch ordering | — | 3% more nodes |
| Counter-move | — | 5% more nodes |

**The pattern: constructed tests do not predict match strength in this engine.**
Six terms have now confirmed it.

---

## Described but NOT built (need honesty about why)

- **Clock-based time management.** Untestable in this harness by design — the
  methodology is fixed-node precisely because the box throttles unpredictably.
  Anything that only costs the *opponent time* is invisible to every measurement.
- **Persistent plans across moves.** `reset()` clears all state per move. Feasible
  to add, but fresh search usually beats stale intent; it would likely cost Elo.
- **Fortress construction.** Needs tablebases or a dedicated static detector that
  does not exist here.
- **Opponent profiling with decay.** Designed in conversation only. Needs the
  per-opponent store, and its value depends on data that does not exist yet.

---

## The lever that actually matters

Measured: **5,000 nodes → 65%, 40,000 nodes → 90%** against the same opponent.
The engine is **search-limited, not eval-limited**. That is why six evaluation
terms failed and why the −18% node reduction (rook+queen mobility) was worth
keeping at flat match score.

Nothing in the feature list above beats more depth. Use `chess/nodes-depth.js`
(deterministic to the node) to screen any change before spending a match on it.

### The one exception, and it is a big one

The "search-limited, not eval-limited" conclusion was measured on an eval whose
piece-square tables were **vertically inverted** (`FINDINGS.md` §1b). On that eval,
adding terms could not help, because the base it was built on was corrupt: it
believed advancing a pawn was bad and that castling was unsafe. Fixing the
orientation was worth **+381 Elo** and took SF@1320 from ~77% to **94.5% (n=220)**.

So the revised statement is: **search is the binding constraint on a CORRECT eval.**
The corollary is the practical lesson — when six eval terms in a row fail to help,
that is evidence the eval is *broken*, not evidence that eval does not matter. The
prior session concluded the latter. Check the foundation before abandoning the
architecture.

Current efficiency baseline after that fix: **2,312,870** nodes to depth 8, up from
1,385,981, because the correct eval is more expensive per node. That is the number
to beat now.
