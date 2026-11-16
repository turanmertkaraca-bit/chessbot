// Evaluation: material + piece-square tables + tapered king safety + passed pawns.
// Hand-tuned (not NNUE), which is the main reason this engine is far weaker than
// Stockfish — it must compensate with search efficiency at low node counts.
use crate::board::*;
use crate::attacks::{
    bishop_attacks, file_of, rook_attacks, tables, BLACK, WHITE,
};

pub const MG_VAL: [i32; 6] = [100, 320, 330, 500, 900, 20000];
pub const EG_VAL: [i32; 6] = [120, 300, 330, 550, 950, 20000];

// Piece-square tables, from white's perspective, a1 = index 0.
#[rustfmt::skip]
const PST_MG: [[i32; 64]; 6] = [
    // pawn
    [
         0,   0,   0,   0,   0,   0,   0,   0,
        98, 134,  61,  95,  68, 126,  34, -11,
        -6,   7,  26,  31,  65,  56,  25, -20,
       -14,  13,   6,  21,  23,  12,  17, -23,
       -27,  -2,  -5,  12,  17,   6,  10, -25,
       -26,  -4,  -4, -10,   3,   3,  33, -12,
       -35,  -1, -20, -23, -15,  24,  38, -22,
         0,   0,   0,   0,   0,   0,   0,   0,
    ],
    // knight
    [
       -167, -89, -34, -49,  61, -97, -15, -107,
        -73, -41,  72,  36,  23,  62,   7,  -17,
        -47,  60,  37,  65,  84, 129,  73,   44,
         -9,  17,  19,  53,  37,  69,  18,   22,
        -13,   4,  16,  13,  28,  19,  21,   -8,
        -23,  -9,  12,  10,  19,  17,  25,  -16,
        -29, -53, -12,  -3,  -1,  18, -14,  -19,
       -105, -21, -58, -33, -17, -28, -19,  -23,
    ],
    // bishop
    [
        -29,   4, -82, -37, -25, -42,   7,  -8,
        -26,  16, -18, -13,  30,  59,  18, -47,
        -16,  37,  43,  40,  35,  50,  37,  -2,
         -4,   5,  19,  50,  37,  37,   7,  -2,
         -6,  13,  13,  26,  34,  12,  10,   4,
          0,  15,  15,  15,  14,  27,  18,  10,
          4,  15,  16,   0,   7,  21,  33,   1,
        -33,  -3, -14, -21, -13, -12, -39, -21,
    ],
    // rook
    [
         32,  42,  32,  51, 63,  9,  31,  43,
         27,  32,  58,  62, 80, 67,  26,  44,
         -5,  19,  26,  36, 17, 45,  61,  16,
        -24, -11,   7,  26, 24, 35,  -8, -20,
        -36, -26, -12,  -1,  9, -7,   6, -23,
        -45, -25, -16, -17,  3,  0,  -5, -33,
        -44, -16, -20,  -9, -1, 11,  -6, -71,
        -19, -13,   1,  17, 16,  7, -37, -26,
    ],
    // queen
    [
        -28,   0,  29,  12,  59,  44,  43,  45,
        -24, -39,  -5,   1, -16,  57,  28,  54,
        -13, -17,   7,   8,  29,  56,  47,  57,
        -27, -27, -16, -16,  -1,  17,  -2,   1,
         -9, -26,  -9, -10,  -2,  -4,   3,  -3,
        -14,   2, -11,  -2,  -5,   2,  14,   5,
        -35,  -8,  11,   2,   8,  15,  -3,   1,
         -1, -18,  -9,  10, -15, -25, -31, -50,
    ],
    // king (middlegame)
    [
        -65,  23,  16, -15, -56, -34,   2,  13,
         29,  -1, -20,  -7,  -8,  -4, -38, -29,
         -9,  24,   2, -16, -20,   6,  22, -22,
        -17, -20, -12, -27, -30, -25, -14, -36,
        -49,  -1, -27, -39, -46, -44, -33, -51,
        -14, -14, -22, -46, -44, -30, -15, -27,
          1,   7,  -8, -64, -43, -16,   9,   8,
        -15,  36,  12, -54,   8, -28,  24,  14,
    ],
];

#[rustfmt::skip]
const PST_EG: [[i32; 64]; 6] = [
    // pawn
    [
         0,   0,   0,   0,   0,   0,   0,   0,
       178, 173, 158, 134, 147, 132, 165, 187,
        94, 100,  85,  67,  56,  53,  82,  84,
        32,  24,  13,   5,  -2,   4,  17,  17,
        13,   9,  -3,  -7,  -7,  -8,   3,  -1,
         4,   7,  -6,   1,   0,  -5,  -1,  -8,
        13,   8,   8,  10,  13,   0,   2,  -7,
         0,   0,   0,   0,   0,   0,   0,   0,
    ],
    // knight
    [
        -58, -38, -13, -28, -31, -27, -63, -99,
        -25,  -8, -25,  -2,  -9, -25, -24, -52,
        -24, -20,  10,   9,  -1,  -9, -19, -41,
        -17,   3,  22,  22,  22,  11,   8, -18,
        -18,  -6,  16,  25,  16,  17,   4, -18,
        -23,  -3,  -1,  15,  10,  -3, -20, -22,
        -42, -20, -10,  -5,  -2, -20, -23, -44,
        -29, -51, -23, -15, -22, -18, -50, -64,
    ],
    // bishop
    [
        -14, -21, -11,  -8, -7,  -9, -17, -24,
         -8,  -4,   7, -12, -3, -13,  -4, -14,
          2,  -8,   0,  -1, -2,   6,   0,   4,
         -3,   9,  12,   9, 14,  10,   3,   2,
         -6,   3,  13,  19,  7,  10,  -3,  -9,
        -12,  -3,   8,  10, 13,   3,  -7, -15,
        -14, -18,  -7,  -1,  4,  -9, -15, -27,
        -23,  -9, -23,  -5, -9, -16,  -5, -17,
    ],
    // rook
    [
        13, 10, 18, 15, 12,  12,   8,   5,
        11, 13, 13, 11, -3,   3,   8,   3,
         7,  7,  7,  5,  4,  -3,  -5,  -3,
         4,  3, 13,  1,  2,   1,  -1,   2,
         3,  5,  8,  4, -5,  -6,  -8, -11,
        -4,  0, -5, -1, -7, -12,  -8, -16,
        -6, -6,  0,  2, -9,  -9, -11,  -3,
        -9,  2,  3, -1, -5, -13,   4, -20,
    ],
    // queen
    [
         -9,  22,  22,  27,  27,  19,  10,  20,
        -17,  20,  32,  41,  58,  25,  30,   0,
        -20,   6,   9,  49,  47,  35,  19,   9,
          3,  22,  24,  45,  57,  40,  57,  36,
        -18,  28,  19,  47,  31,  34,  39,  23,
        -16, -27,  15,   6,   9,  17,  10,   5,
        -22, -23, -30, -16, -16, -23, -36, -32,
        -33, -28, -22, -43,  -5, -32, -20, -41,
    ],
    // king (endgame)
    [
        -74, -35, -18, -18, -11,  15,   4, -17,
        -12,  17,  14,  17,  17,  38,  23,  11,
         10,  17,  23,  15,  20,  45,  44,  13,
         -8,  22,  24,  27,  26,  33,  26,   3,
        -18,  -4,  21,  24,  27,  23,   9, -11,
        -19,  -3,  11,  21,  23,  16,   7,  -9,
        -27, -11,   4,  13,  14,   4,  -5, -17,
        -53, -34, -21, -11, -28, -14, -24, -43,
    ],
];

fn mirror(sq: usize) -> usize {
    sq ^ 56
}

// ---------------------------------------------------------------- prophylaxis
//
// "What would the opponent do with a free move?"
//
// `evaluate` is called from the side to move's point of view. A prophylactic
// score therefore has to look at the OTHER side: give them a conceptual null
// move and ask how much material their simplest, most direct idea -- capturing
// one of our pieces -- would win. It is the static version of a null-move
// search: `evaluate_after_pass_for_them - evaluate_now`.
//
// Chosen variant (Option A, cheap SEE approximation): collect every square the
// opponent attacks, keep the ones holding our pieces worth a minor or more, and
// price each with a one-exchange SEE approximation:
//
//   undefended victim          -> they win the full piece value `V`
//   defended victim, cheapest
//   attacker `A`               -> they win `V - A` (they trade into it)
//
// The maximum over all of those is the opponent's "best simple gain". Full
// `see()` is not called: it needs a `Position` with `side` flipped plus a full
// `gen_pseudo` (see the notes in `PROTOCOL`-style ordering below), and measured
// at ~9x the cost of this scan. This approximation only differs from SEE when
// there are three or more attackers on one square, which is rare at a leaf and
// is resolved by the search anyway.
//
// The result is a penalty in centipawns subtracted from the side to move.

/// Hard cap of the prophylactic penalty. `MG_VAL[PAWN]` is 100, so the term can
/// never outweigh a pawn: material stays dominant and the engine cannot
/// self-destruct chasing hypothetical threats.
const PROPH_MAX: i32 = 40;

const FILE_A: u64 = 0x0101_0101_0101_0101;
const FILE_H: u64 = 0x8080_8080_8080_8080;

/// Squares attacked by the pawns in `pawns` of colour `color`.
#[inline]
fn pawn_attack_span(pawns: u64, color: usize) -> u64 {
    if color == WHITE {
        ((pawns << 7) & !FILE_H) | ((pawns << 9) & !FILE_A)
    } else {
        ((pawns >> 7) & !FILE_A) | ((pawns >> 9) & !FILE_H)
    }
}

/// Price one of our pieces standing on `sq` that the opponent attacks.
///
/// Returns the material the opponent wins by taking it: the full value when we
/// cannot recapture, `victim - cheapest_attacker` when we can. The two slider
/// attack sets are computed ONCE here and used both to find the least valuable
/// attacker and to test whether the square is defended (`pos.all` is the same
/// occupancy for both questions, so the second pair of magic lookups that a
/// separate `is_defended` would need is pure waste).
#[inline]
fn exchange_gain(pos: &Position, sq: usize, v: i32) -> i32 {
    let t = tables();
    let them = pos.side ^ 1;
    let us = pos.side;

    // ---- least valuable attacker (pawn, knight, bishop, rook, queen, king)
    // `pawn[them ^ 1][sq]` = squares a `them`-coloured pawn on `sq` would come
    // from, i.e. exactly the squares their pawns attack `sq` from.
    let pawn_att = t.pawn[them ^ 1][sq] & pos.bb[them][PAWN] != 0;
    let knight_att = t.knight[sq] & pos.bb[them][KNIGHT] != 0;
    let ba = bishop_attacks(sq, pos.all);
    let ra = rook_attacks(sq, pos.all);
    let bishop_att = ba & pos.bb[them][BISHOP] != 0;
    let rook_att = ra & pos.bb[them][ROOK] != 0;
    // Queens last: only relevant if nothing cheaper attacks the square.
    let queen_att = (ba | ra) & pos.bb[them][QUEEN] != 0;
    // A king "attacking" a defended piece wins nothing; it is ranked above the
    // queen so it never produces a gain on its own.
    let a = if pawn_att {
        MG_VAL[PAWN]
    } else if knight_att {
        MG_VAL[KNIGHT]
    } else if bishop_att {
        MG_VAL[BISHOP]
    } else if rook_att {
        MG_VAL[ROOK]
    } else if queen_att {
        MG_VAL[QUEEN]
    } else {
        return 0; // not attacked at all somehow; nothing to win
    };
    if a >= v {
        return 0; // trading a bigger piece for a smaller one is not a gain
    }

    // ---- can we recapture? (a piece never defends its own square, so no
    // self-defence can be counted by mistake)
    let defended = t.pawn[us ^ 1][sq] & pos.bb[us][PAWN] != 0
        || t.knight[sq] & pos.bb[us][KNIGHT] != 0
        || ba & (pos.bb[us][BISHOP] | pos.bb[us][QUEEN]) != 0
        || ra & (pos.bb[us][ROOK] | pos.bb[us][QUEEN]) != 0;

    if defended {
        v - a
    } else {
        v
    }
}

/// Prophylactic penalty (>= 0, <= PROPH_MAX) for the side to move: how much the
/// opponent would win by simply grabbing the most valuable piece they attack,
/// if we handed them a free move.
pub(crate) fn prophylaxis(pos: &Position) -> i32 {
    let us = pos.side;
    let them = us ^ 1;
    let t = tables();
    let occ = pos.all;

    // Everything they attack. Slider rays stop at the first blocker, which is
    // always one of the pieces we are about to price.
    let mut hit = pawn_attack_span(pos.bb[them][PAWN], them) | t.king[pos.king_sq(them)];

    let mut b = pos.bb[them][KNIGHT];
    while b != 0 {
        let sq = b.trailing_zeros() as usize;
        b &= b - 1;
        hit |= t.knight[sq];
    }
    let mut b = pos.bb[them][BISHOP];
    while b != 0 {
        let sq = b.trailing_zeros() as usize;
        b &= b - 1;
        hit |= bishop_attacks(sq, occ);
    }
    let mut b = pos.bb[them][ROOK];
    while b != 0 {
        let sq = b.trailing_zeros() as usize;
        b &= b - 1;
        hit |= rook_attacks(sq, occ);
    }
    let mut b = pos.bb[them][QUEEN];
    while b != 0 {
        let sq = b.trailing_zeros() as usize;
        b &= b - 1;
        hit |= bishop_attacks(sq, occ) | rook_attacks(sq, occ);
    }

    // Our pawns and king are not "targets": pawn tension is permanent and would
    // swamp the term with noise, and the king cannot be won. Everything else
    // (knight and up) is worth defending, so it is priced.
    let mut targets = hit & (pos.bb[us][KNIGHT] | pos.bb[us][BISHOP] | pos.bb[us][ROOK] | pos.bb[us][QUEEN]);
    let mut worst = 0i32;
    while targets != 0 {
        let sq = targets.trailing_zeros() as usize;
        targets &= targets - 1;
        let (_, victim) = pos.piece_on_any(sq);
        if victim == NO_PIECE {
            continue;
        }
        let gain = exchange_gain(pos, sq, MG_VAL[victim.min(5)]);
        if gain > worst {
            worst = gain;
        }
    }

    // Scale the raw material gain down. A raw number here is NOT the real loss:
    // the side to move gets a move and can usually just step the attacked piece
    // away, so it is a tempo-grade cost, not a material one. Dividing by 10
    // turns the very common "pawn attacks my knight, I move it" case (raw 220)
    // into a 22cp nudge, a truly lost piece (raw 320) into 32cp, and a lost
    // queen into the cap. Range is therefore 0..=PROPH_MAX.
    (worst.min(400) / 10).min(PROPH_MAX)
}

#[inline]
fn phase_weight(pos: &Position) -> i32 {
    // 0 = pure endgame, 256 = pure middlegame
    let knight = (pos.bb[WHITE][KNIGHT] | pos.bb[BLACK][KNIGHT]).count_ones() as i32;
    let bishop = (pos.bb[WHITE][BISHOP] | pos.bb[BLACK][BISHOP]).count_ones() as i32;
    let rook = (pos.bb[WHITE][ROOK] | pos.bb[BLACK][ROOK]).count_ones() as i32;
    let queen = (pos.bb[WHITE][QUEEN] | pos.bb[BLACK][QUEEN]).count_ones() as i32;
    let p = knight + bishop + rook * 2 + queen * 4;
    (p * 256 / 24).clamp(0, 256)
}

#[inline]
fn pawn_shield_bonus(pos: &Position, king: usize, color: usize, phase: i32) -> i32 {
    // Reward pawns in front of an uncastled/castled king. Cheap proxy for safety.
    if phase < 64 {
        return 0; // negligible in the endgame
    }
    let t = tables();
    // Square directly in front of the king in our own attacking direction.
    let front = if color == WHITE {
        king as i32 + 8
    } else {
        king as i32 - 8
    };
    if !(0..64).contains(&front) {
        return 0;
    }
    let front = front as usize;
    // Pawns on the three squares immediately in front of the king block it.
    let ring = t.king[front] | (1u64 << front);
    let shield = (ring & pos.bb[color][PAWN]).count_ones() as i32;
    let enemy_pawns = pos.bb[color ^ 1][PAWN];
    let near = t.king[king] & enemy_pawns;
    let pressure = near.count_ones() as i32;
    let files = (file_of(king) as i32 - 3).abs();
    let center_penalty = if phase > 128 { files * 6 } else { 0 };
    shield * 8 - pressure * 12 - center_penalty
}

#[inline]
fn passed_pawns(pos: &Position) -> i32 {
    let mut score = 0;
    for color in [WHITE, BLACK] {
        let enemy = pos.bb[color ^ 1][PAWN];
        let mut mine = pos.bb[color][PAWN];
        while mine != 0 {
            let sq = mine.trailing_zeros() as usize;
            mine &= mine - 1;
            let f = file_of(sq);
            let r = (sq >> 3) as i32;
            // squares ahead on this and adjacent files
            let mut ahead = 0u64;
            let mut rr = r + 1;
            while rr < 8 {
                for df in [-1i32, 0, 1] {
                    let ff = f + df;
                    if (0..8).contains(&ff) {
                        let s = (rr * 8 + ff) as usize;
                        if color == BLACK {
                            let s2 = mirror(s);
                            ahead |= 1u64 << s2;
                        } else {
                            ahead |= 1u64 << s;
                        }
                    }
                }
                rr += 1;
            }
            let ahead = if color == BLACK {
                // build downward for black
                let mut a = 0u64;
                let mut rr = r - 1;
                while rr >= 0 {
                    for df in [-1i32, 0, 1] {
                        let ff = f + df;
                        if (0..8).contains(&ff) {
                            a |= 1u64 << ((rr * 8 + ff) as usize);
                        }
                    }
                    rr -= 1;
                }
                a
            } else {
                ahead
            };
            if ahead & enemy == 0 {
                let advance = if color == WHITE { r } else { 7 - r };
                let bonus = [0, 5, 10, 20, 35, 60, 100, 0][advance as usize];
                score += if color == WHITE { bonus } else { -bonus };
            }
        }
    }
    score
}

pub fn evaluate(pos: &Position) -> i32 {
    let phase = phase_weight(pos);
    let mut mg = 0;
    let mut eg = 0;
    let t = tables();

    for color in [WHITE, BLACK] {
        for piece in 0..6 {
            let mut b = pos.bb[color][piece];
            while b != 0 {
                let sq = b.trailing_zeros() as usize;
                b &= b - 1;
                let idx = if color == WHITE { sq } else { mirror(sq) };
                let mgv = MG_VAL[piece] + PST_MG[piece][idx];
                let egv = EG_VAL[piece] + PST_EG[piece][idx];
                if color == WHITE {
                    mg += mgv;
                    eg += egv;
                } else {
                    mg -= mgv;
                    eg -= egv;
                }
            }
        }
    }

    // bishop pair
    for color in [WHITE, BLACK] {
        if pos.bb[color][BISHOP].count_ones() >= 2 {
            let v = 30;
            if color == WHITE {
                mg += v;
                eg += v;
            } else {
                mg -= v;
                eg -= v;
            }
        }
    }

    // rook on open / semi-open file
    for color in [WHITE, BLACK] {
        let own_pawns = pos.bb[color][PAWN];
        let their_pawns = pos.bb[color ^ 1][PAWN];
        let mut rooks = pos.bb[color][ROOK];
        while rooks != 0 {
            let sq = rooks.trailing_zeros() as usize;
            rooks &= rooks - 1;
            let f = file_of(sq);
            let file_mask = 0x0101_0101_0101_0101u64 << f;
            let semi = file_mask & own_pawns == 0;
            let open = semi && file_mask & their_pawns == 0;
            let v = if open {
                25
            } else if semi {
                12
            } else {
                0
            };
            if color == WHITE {
                mg += v;
            } else {
                mg -= v;
            }
        }
    }

    // mobility (very cheap: count knight+bishop moves)
    for color in [WHITE, BLACK] {
        let own = pos.occ[color];
        let mut mob = 0i32;
        let mut nb = pos.bb[color][KNIGHT];
        while nb != 0 {
            let sq = nb.trailing_zeros() as usize;
            nb &= nb - 1;
            mob += (t.knight[sq] & !own).count_ones() as i32;
        }
        let mut bb = pos.bb[color][BISHOP];
        while bb != 0 {
            let sq = bb.trailing_zeros() as usize;
            bb &= bb - 1;
            mob += (crate::attacks::bishop_attacks(sq, pos.all) & !own).count_ones() as i32;
        }
        let v = mob * 2;
        if color == WHITE {
            mg += v;
        } else {
            mg -= v;
        }
    }

    // king safety + passed pawns
    let mut kg = 0;
    for color in [WHITE, BLACK] {
        let ks = pos.king_sq(color);
        let v = pawn_shield_bonus(pos, ks, color, phase);
        kg += if color == WHITE { v } else { -v };
    }
    mg += kg;

    let pp = passed_pawns(pos);
    eg += pp;

    let score = (mg * phase + eg * (256 - phase)) / 256;

    // tempo
    let tempo = 10;
    let stm = if pos.side == WHITE {
        score + tempo
    } else {
        -(score - tempo)
    };

    // Prophylaxis: penalise what the opponent could grab if we passed. Applied
    // after the tempo term because it is already side-to-move relative, and only
    // as a penalty (>= 0) so it can never make a threatened position look good.
    stm - prophylaxis(pos)
}

/// Exposed for tests / tuning: the raw prophylaxis penalty for the side to move.
#[cfg_attr(not(test), allow(dead_code))]
pub fn prophylaxis_of(pos: &Position) -> i32 {
    prophylaxis(pos)
}
