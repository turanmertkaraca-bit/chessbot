# SESSION RESULTS — efficiency, correctness, and a 13-point bug

Everything below was measured on this box at fixed node counts, with the
determinism guard on (`distinctGames` == `games` in every figure quoted).

---

## 1. The headline: `StyleRetention` was costing 14 points

`StyleRetention` defaulted to 8. It was set on one n=30 run (75% vs 80% — noise)
and never validated. Measured head to head, both arms on the same binary:

| Arm | n | Score | 95% CI |
|---|---|---|---|
| `StyleRetention=8` | 219 | 61.2% | [54.7, 67.6] |
| `StyleRetention=0` | 214 | **75.2%** | [69.5, 81.0] |

**Difference +14.0 pts, CI [5.4, 22.7], p = 0.0015.** Paired by opening+colour:
+14.1, CI [5.1, 23.1]. Default changed to **0**.

This is the term that produced the original "jumped too hard on piece trading"
complaint. The fix for that complaint made the engine 14 points weaker, and
nobody had measured it.

---

## 2. Corrected baseline, and where the old 72.2% came from

The 200-ply cap was **inflating** the score, not just truncating games:

| Subset | n | Our score |
|---|---|---|
| Games ending ≤200 plies | 91 | 73.6% |
| Games running past 200 plies | 25 | **38.0%** |

Games that ran long scored 38% but were counted as 50% draws. Cap-draws were
25% of all games at `--maxplies 200`, and **3.8%** at 400. Default is now 400
(natural game length: median 109 plies, p90 272, p95 354 — the cap was cutting
the tail it was meant to protect).

---

## 3. Efficiency: +48% nodes/sec, behaviour identical

`evaluate(pos)` was called inside the per-move loop of futility pruning — a full
evaluation *per quiet move*, when `pos` never changes in that loop.

| Build | nps |
|---|---|
| before (per-move `evaluate`) | 190,174 |
| after (hoisted) | **281,690** |

Byte-identical moves on all test positions. Interleaved runs to cancel clock
drift.

Second win: `score_moves` returned a fresh `Vec` at **every node**; it now writes
into a caller-provided stack buffer (`MAX_MOVES = 256`). ~+7% on top, same moves.

**Measured, and it refuted my own estimate:** the style layer's per-leaf
`gen_pseudo` costs **~2%** (277,778 vs 283,688 nps), not the "2–5× the rest of
eval" I had claimed from reading the code. Estimates from reading are not
measurements.

---

## 4. Correctness bugs fixed

**a) Quiescence stand-pat while in check.** `qsearch` returned the static eval
even when the side to move was in check — a position that cannot occur, scored
with the evaluator's optimism. As a result a checking line looked like it had
fizzled out at the horizon. Now: no stand-pat in check, no SEE/delta pruning of
evasions, and **no legal evasion returns `-MATE + ply`** instead of `alpha`.

**b) Double check extension.** The extension existed in both `negamax` (on
entry) and `recurse` (when the child was in check), so every check along a path
extended **twice**. Also, `negamax` never incremented the counter, so
`MAX_EXTENSIONS` was dead code and its documented cap never engaged. Now single,
counted, and capped. Effect at 8000 nodes: **0.00 plies** — this makes reported
depth honest, it does not make the engine deeper. Stated plainly because it is
easy to file a correctness fix as a strength fix.

**c) `score cp 0` on interrupted iterations.** At fixed node budgets the final
iteration is nearly always cut off, `negamax` returns 0, and the engine published
`score cp 0` with a truncated PV while discarding a real score (155 / 59 / 54
observed on one position at 2000 / 6000 / 20000 nodes). Every score-reading
tool was poisoned by this. **The "ACPL 0.0" in `STYLE-RESULTS.md` is this bug,
not a perfect engine.**

**d) Root repetition.** A test asserted that a root position seen twice must
score as a draw. Investigating *why the score was 12* showed the root is
deliberately never scored as a draw (the caller needs a move), so the test had
been passing only because `StyleRetention=8` happened to subtract enough
centipawns to slip under a hard-coded `score <= 10`. Test rewritten to assert a
property (`score <= no_history`) rather than a constant. The comment documents
the `ply > 0` choice.

---

## 5. Harness bugs

**Opening/colour confound.** `jobsFor` used `g % openings.length` for the
opening and `g % 2` for the colour. With 10 openings (even) those cycles are
commensurate, so openings 0,2,4,6,8 were played *only* as White and 1,3,5,7,9
*only* as Black — destroying the colour-reversal control `openings.epd`'s own
header promises. Fixed to adjacent pairing; verified both colours per opening for
any opening count, and 320 games split exactly 160/160.

**Determinism.** The engine is fully deterministic at fixed nodes (games
reproduced byte-identically across separate runs). Every row now stores a
move-sequence `gameHash`, and `report()` warns when rows are not independent.
Without this, a head-to-head A-vs-B of two builds would silently report n=200
from ~10 distinct games.

**`report()`** now also flags cap-draws and colour spread, instead of printing a
valid-looking score for a dataset it should refuse.

---

## 6. Test efficiency: a tactics suite that actually measures something

`tactics.epd` has 12 positions (~±20pt CI) and one known-ambiguous entry. Built
`chess/tactics2.epd`: random legal playouts (arbiter-verified), Stockfish
depth-14 to find a forced mate or a large edge, then filtered so that

1. static material balance is within ±2 — the position is **not already won**;
2. **exactly one** legal move reaches the reference material gain.

Both filters matter. The first version skipped them and produced 61 of 91
"material" rows with **multiple winning moves** — tests that mark correct play as
FAIL, the same bug class as `tactics.epd`'s `f1f7`/`g1g7`. One generated row was
already +7 for us, so "wins 3 material" was meaningless there.

Final suite: **42 positions**, unambiguous and undecided.

| nodes | score |
|---|---|
| 20,000 | 29/42 (69.0%) |
| 50,000 | 31/42 (73.8%) |

It now **responds to depth**, which the old suite did not. That is the property
that makes it usable for screening search changes cheaply.

---

## 7. Rounded result

| Build | n | Score vs SF@1320 |
|---|---|---|
| `base400` (start of session) | 260 | 64.4% [58.6, 70.2] |
| `final` (all fixes) | 283 | **77.9% [73.1, 82.7]** |

**+13.5 pts, CI [5.9, 21.1], p = 0.0005**; paired +13.5, CI [6.8, 20.3].

Guardrails at every step: 0 warnings, 12 tests, 26/26 perft, tactics 11/12.

---

## 8. Not established / not done

- **`StyleSilence` (the silent-move / blind-spot feature) has no strength
  effect.** Built, wired, default off. Root-only, band-gated, three
  implementations. Measured 64.4% vs 66.7% (+2.3 pts, CI [−6.0, 10.7], p=0.59).
  Root cause measured: across 28 middlegame positions only **9 have any move
  that creates a new winning threat**, best rank 3. The trigger is structurally
  too rare at this node budget.
- **E1+E3 alone** (before the retention fix) gave +5.5 pts, p=0.17 — suggestive,
  not significant, and superseded by the combined result.
- **Q2 untouched**: log-scaled LMR, reverse futility, IID, history gravity. All
  four remain absent from the tree. `search.rs` still *says* LMR is log-scaled
  while the code is `1 + moves/8`.
- **Q3 not reached.** No contempt/win-draw policy, no opponent profiling.
- **E7 `target-cpu=native`** still unset and unmeasured.
- **Docs not updated**: `HANDOFF.md`, `STYLE-RESULTS.md`, `BASELINE.md` still
  quote 72.2% and style defaults that no longer hold.

## 9. Do not repeat

- Do not re-enable `StyleRetention` without an n≥200 match. It cost 14 points.
- Do not trust the old 72.2% figure; it was a cap artefact.
- Do not measure style/trap features against Stockfish — its weakness is
  randomised (MultiPV≥4 plus score noise), so there is no stable tendency to
  exploit. Use a synthetic opponent with a planted weakness.
- Do not compare build-vs-build head to head without `gameHash`; the engine is
  deterministic and you will get duplicate games.

---

## 10. Second pass — Q2 answered, and two more wins

### `target-cpu=native` — +18.7% nodes/sec
Measured interleaved: 223,214 -> 264,901 nps, byte-identical moves. Added
`chess/engine/.cargo/config.toml`. Safe for the VM because `setup-vm.sh` builds
from source on the target; the binary is NOT portable between microarchitectures
and is documented as such.

### Log-scaled LMR — KEPT (the only Phase A change that survived)
The comment had claimed "log-scaled" since Phase A while the code was still
`1 + moves/8`. The described change had never been applied. Now
`ln(depth) * ln(move) / 2.2`.

| | before | after |
|---|---|---|
| `tactics2.epd` @50k | 29/42 | **30/42** |
| `tactics.epd` (old, 12) | 11/12 | **12/12** |
| match | 77.9% (n=283) | **83.1% (n=246)** |

The old suite going 11/12 -> 12/12 means it now solves the `f1f7`/`g1g7` pair that
had failed since session one. LMR vs previous build: +5.2 pts, CI [-1.5, 11.9],
p=0.13 -- positive but not independently significant, kept because tactics and the
old suite both moved the right way.

### Reverse futility pruning — REJECTED, and this matters
Re-implemented with conservative margins (60cp/ply, never in check, never at PV
nodes). It **improved tactics** (30 -> 31 of 42) and **improved mean depth**
(4.65 -> 5.05 plies @8000 nodes). It still lost games:

| Arm | n | Score |
|---|---|---|
| without RFP | 246 | 83.1% |
| with RFP | 227 | 76.4% |

**-6.7 pts, CI [-13.9, 0.5], p = 0.070.** Paired: -6.7, CI [-15.6, 2.2]. Reverted.

This is the clearest demonstration in the project that **tactics is a guardrail,
not a proxy for strength** -- exactly the lesson `exp/RESULTS.md` drew about
`contempt` (12/12 tactics, still 23%) and it applied again here. Anyone
re-enabling RFP on tactics evidence is repeating a measured mistake.

### History gravity — REJECTED
`h -= h/4` instead of `/= 8`: tactics 30 -> 29, depth unchanged. Not carried to a
match. Rejected on evidence, not on the old n=4 story.

### Internal iterative deepening — REJECTED
Rebuilt with the `pv[ply]` hazard properly guarded (PV saved and restored around
a probe at the SAME ply -- that part of the Phase A report was correct). Result:
tactics 30/42 either way, depth 4.65 either way. Zero gain, so not carried to a
match.

**Q2 is therefore closed: 1 of 4 kept (LMR), 3 of 4 rejected, all on evidence
rather than the old n=4 noise.**

---

## 11. Final state after the second pass

| Build | n | vs SF@1320 |
|---|---|---|
| `base400` (session start) | 260 | 64.4% [58.6, 70.2] |
| `q2final` (shipped) | 223 | **78.5% [73.1, 83.9]** |

**+14.1 pts, CI [6.1, 22.0], p = 0.0005**; paired +14.1, CI [6.9, 21.2].

Guardrails at every step: 0 warnings, 12 tests, 26/26 perft, `tactics2.epd`
30/42, old `tactics.epd` 12/12.

### Still not done
- Contempt / play-for-a-win-vs-draw policy: designed, not built.
- Opponent profiling, reply-prediction deepening, blindspot metric: designed, not built.
- `StyleSilence`: built, default off, no strength effect (p=0.59).
- No write-up of the opponent-modelling plan in `chess/`.
