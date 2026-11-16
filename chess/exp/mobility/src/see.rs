// Static Exchange Evaluation.
//
// Answers: if both sides keep recapturing on one square, who comes out ahead?
// Used to order captures and to skip losing captures in quiescence. Captures
// were previously ordered by MVV-LVA alone, which cannot tell a winning capture
// from one that loses the piece back.
//
// Implementation is the standard swap-list algorithm: repeatedly take the least
// valuable attacker of the target square, negate through the accumulated gains.

use crate::attacks::*;
use crate::board::*;

const SEE_VAL: [i32; 6] = [100, 320, 330, 500, 900, 20_000];

#[inline]
fn piece_value(p: usize) -> i32 {
    SEE_VAL[p.min(5)]
}

/// All pieces of `color` attacking `sq`, given an arbitrary occupancy `occ`.
#[inline]
fn attackers_with_occ(pos: &Position, sq: usize, color: usize, occ: u64) -> u64 {
    let t = tables();
    let mut a = 0u64;
    a |= t.pawn[color ^ 1][sq] & pos.bb[color][PAWN];
    a |= t.knight[sq] & pos.bb[color][KNIGHT];
    a |= t.king[sq] & pos.bb[color][KING];
    a |= rook_attacks(sq, occ) & (pos.bb[color][ROOK] | pos.bb[color][QUEEN]);
    a |= bishop_attacks(sq, occ) & (pos.bb[color][BISHOP] | pos.bb[color][QUEEN]);
    a
}

/// Static exchange evaluation of `m` from the mover's point of view.
/// Positive = winning material, negative = losing material. 0 for quiet moves.
pub fn see(pos: &Position, m: Move) -> i32 {
    let from = m_from(m);
    let to = m_to(m);
    let kind = m_kind(m);
    let us = pos.side;

    // En passant: the captured pawn is beside `to`, not on it. Treat as a simple
    // pawn-for-pawn trade; EP is very rarely losing and not worth a full swap.
    if kind == K_EP {
        return piece_value(PAWN);
    }

    let (_, victim) = pos.piece_on_any(to);
    if victim == NO_PIECE {
        return 0; // quiet move: no material swing to score
    }

    // gain[i] = material swing after the i-th capture in the sequence.
    let mut gain = [0i32; 32];
    gain[0] = piece_value(victim);

    // The piece that ends up standing on `to` for the side that just moved.
    let mut on_square = if is_promo(m) {
        let promoted = m_kind(m) as usize;
        gain[0] += piece_value(promoted) - piece_value(PAWN);
        promoted
    } else {
        pos.piece_on_any(from).1
    };

    // Occupancy after the initial move.
    let mut occ = (pos.all & !(1u64 << from)) | (1u64 << to);

    let mut side = us ^ 1;
    let mut depth = 1usize;

    loop {
        if depth >= gain.len() {
            break;
        }
        let mut attackers = attackers_with_occ(pos, to, side, occ);
        // Remove any attacker that has already been captured/left the board.
        attackers &= occ;
        if attackers == 0 {
            break;
        }

        // Least valuable attacker.
        let mut attacker_piece = NO_PIECE;
        let mut attacker_sq = 0usize;
        for p in 0..6 {
            let bb = attackers & pos.bb[side][p];
            if bb != 0 {
                attacker_piece = p;
                attacker_sq = bb.trailing_zeros() as usize;
                break;
            }
        }
        if attacker_piece == NO_PIECE {
            break;
        }

        // This capture takes whatever currently stands on `to`.
        gain[depth] = piece_value(on_square) - gain[depth - 1];

        on_square = attacker_piece;
        occ &= !(1u64 << attacker_sq);
        side ^= 1;
        depth += 1;
    }

    // Negamax back through the swap list.
    while depth > 1 {
        depth -= 1;
        gain[depth - 1] = -(-gain[depth - 1]).max(gain[depth]);
    }
    gain[0]
}
