# CRASH BUG — king capture panics the search

**Status: FIXED, with regression tests.**
**Severity: high** — in a real game this is a forfeit; in the harness it kills a
whole batch.

---

## Symptom

```
thread 'main' (21325) panicked at src/board.rs:460:9:
index out of bounds: the len is 6 but the index is 6
```

## Reproduction (100% deterministic)

```sh
./chess/engine/target/release/chessbot selfcheck "8/8/8/8/3k4/8/8/K2R4 w - - 0 1" 2
# panics at depth >= 2; depth 1 is fine
```

The position is **illegal**: Black's king stands on d4 inside the White rook's
range with White to move. `d1d4` — the rook capturing the king — was generated as
a legal move.

## Root cause

Two separate defects stacked:

1. **`gen_legal` used the wrong legality test.** It made each move and then asked
   `in_check(us)`. But when a move *captures the enemy king*, the opponent has no
   king left, so `in_check(us)` says nothing about it. The move passed.

2. **`make_move` indexed Zobrist tables with `NO_PIECE`.** For any move whose
   origin square is empty, `piece_on_any(from).1` returns `NO_PIECE` (`6`), and
   `zobrist().piece[colour][piece]` is `[2][6][64]`. Index 6 is out of bounds.

The capture path had a `p != NO_PIECE` guard, but `let piece = self.piece_on_any(from).1`
at the top of `make_move` had none.

## Impact

- **In a game:** an illegal position or a corrupted move crashes the engine. The
  GUI treats a dead engine as a loss on time.
- **In the harness:** an `Engine` process that dies mid-search makes `uci.js` throw,
  `playOne` retries three times, and after three failures the game is written as
  `result: "void"`. `report()` counts `void` rows as draws (they are neither `1-0`
  nor `0-1`), so **a crash inflates the score**.
- **Exposure was probably low** (legal positions never generate king captures), but
  the failure mode was silent and would have been recorded as a draw, not an error.

## Fix

**`board.rs` — `gen_legal`** now rejects any move that lands on the enemy king:

```rust
let their_king = self.bb[them][KING];
...
if their_king & (1u64 << m_to(m)) != 0 {
    continue;
}
```

**`board.rs` — `make_move`** returns the untouched `Undo` rather than panicking
when the origin square is empty:

```rust
debug_assert!(piece != NO_PIECE, "make_move from an empty square: {}", move_to_uci(m));
if piece == NO_PIECE {
    return undo;
}
```

## Verification

- `selfcheck` on the repro FEN now completes at depths 1, 2, 3 and 4
  (`totals: make=N fen=N`, matching).
- **Two regression tests added** (unit tests 12 -> 14):
  - `king_capture_position_does_not_panic`
  - `make_move_from_empty_square_is_inert`
- **No behavioural change in legal positions.** The king-capture filter was
  instrumented and measured across 16 positions searching to depth 8: it fired
  **zero** times. Nodes-to-depth-8 is byte-identical at **1,477,036**.
- Full gate passes: 0 warnings, 14 tests, 26/26 perft, tactics 12/12, epd audit 0
  problems, tactics2 54/84.

## Lesson

`in_check(us)` after a move is **not** a complete legality test — it cannot see a
king capture, because the capture removes the piece whose attack matters. Two
defences are now in place so either alone would prevent the panic.
