// Evaluation: material + piece-square tables + tapered king safety + passed pawns
// + space and pawn structure.
// Hand-tuned (not NNUE), which is the main reason this engine is far weaker than
// Stockfish — it must compensate with search efficiency at low node counts.
use crate::board::*;
use crate::attacks::{file_of, rank_of, tables, BLACK, WHITE};

pub const MG_VAL: [i32; 6] = [100, 320, 330, 500, 900, 20000];
pub const EG_VAL: [i32; 6] = [120, 300, 330, 550, 950, 20000];

// ---------------------------------------------------------------- space + pawn
// structure weights (centipawns).
//
// Material must stay dominant: MG_VAL[PAWN] == 100. Every weight here is small,
// and the pawn-structure terms are additionally hard-capped per side, so the
// engine can never justify giving up a pawn for structure or space.
//
// The pawn-structure penalties are added to BOTH the middlegame and the
// endgame score (a wrecked structure hurts at every phase); space is added to
// the middlegame score only, so the final mg/eg taper removes it in the
// endgame automatically.

/// Space: cp per safe central square (files b..g, ranks 2-4 relative to us)
/// behind our own pawn line that the opponent does not control.
/// Range 0..=36 (18 eligible squares); typical middlegame 10..24.
const SPACE_PER_SQUARE: i32 = 2;

/// Hard cap on the space term, equal to all 18 eligible squares at full weight.
/// Range 0..=36 cp.
const SPACE_MAX: i32 = 18 * SPACE_PER_SQUARE;

/// Doubled pawns: penalty per extra pawn on a file.
/// Range 0..=32 (4 extra pawns); typical 8..16.
const DOUBLED_PAWN: i32 = 8;

/// Isolated pawns: penalty per pawn with no friendly pawn on an adjacent file.
/// Range 0..=48 (4 isolated pawns is the maximum for one side); typical 12..24.
const ISOLATED_PAWN: i32 = 12;

/// Backward pawns: penalty per pawn that lags behind its neighbours on a
/// half-open file and cannot be defended by a pawn.
/// Range 0..=32 (4 such pawns); typical 0..16.
const BACKWARD_PAWN: i32 = 8;

/// Pawn islands: penalty per island after the first.
/// Range 0..=18 (at most 4 islands with 8 pawns); typical 0..12.
const PAWN_ISLAND: i32 = 6;

/// Hard cap on the summed pawn-structure penalty for one side. Guarantees the
/// structure terms together stay well under a pawn even in a pathological
/// position (e.g. 4 isolated + 4 doubled + 4 backward pawns sums to 136).
/// Range 0..=56 cp.
const PAWN_STRUCTURE_CAP: i32 = 56;

const FILE_A: u64 = 0x0101_0101_0101_0101;
const FILE_H: u64 = 0x8080_8080_8080_8080;

/// Space areas: files b..g on ranks 2-4 for white, mirrored (ranks 5-7) for black.
const SPACE_AREA_WHITE: u64 = 0x0000_0000_7E7E_7E00;
const SPACE_AREA_BLACK: u64 = 0x007E_7E7E_0000_0000;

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

// ---------------------------------------------------------------- space / pawns
// Every helper below is pure bitboard arithmetic: no move generation, no SEE, no
// allocation. They run at every leaf node, so each one is a handful of shifts,
// masks and popcounts.

/// Squares attacked by the pawns in `pawns` belonging to `color`.
#[inline]
fn pawn_attacks_bb(color: usize, pawns: u64) -> u64 {
    if color == WHITE {
        ((pawns & !FILE_A) << 7) | ((pawns & !FILE_H) << 9)
    } else {
        ((pawns & !FILE_A) >> 9) | ((pawns & !FILE_H) >> 7)
    }
}

/// Smear every set bit across its whole file. Six shifts; turns "there is a pawn
/// somewhere on this file" into "this whole file is covered".
#[inline]
fn file_fill(b: u64) -> u64 {
    let mut y = b;
    y |= y << 8;
    y |= y << 16;
    y |= y << 32;
    y |= y >> 8;
    y |= y >> 16;
    y |= y >> 32;
    y
}

/// Ranks strictly in front of `r` from `color`'s point of view.
#[inline]
fn front_ranks(color: usize, r: i32) -> u64 {
    if color == WHITE {
        (1u64 << (8 * r + 8)).wrapping_sub(1) ^ u64::MAX // all ranks > r
    } else {
        (1u64 << (8 * r)).wrapping_sub(1) // r == 0 -> 0
    }
}

/// Space: safe central squares (files b..g, ranks 2-4 for white and the mirror
/// for black) that are free of pawns and not attacked by an enemy pawn.
///
/// This is the standard Stockfish-style formulation: a square counts for us if
/// it is inside our own half-central box and the opponent's pawns do not cover
/// it, so their pawn advances squeeze us and ours claim ground. Enemy *piece*
/// attacks are deliberately ignored — testing them costs sliders per square,
/// which is far too much at leaf nodes, and enemy pawns are the structure that
/// actually decides who owns these squares.
#[inline]
fn space_score(pos: &Position, color: usize, enemy_pawn_attacks: u64) -> i32 {
    let area = if color == WHITE {
        SPACE_AREA_WHITE
    } else {
        SPACE_AREA_BLACK
    };
    let pawns = pos.bb[WHITE][PAWN] | pos.bb[BLACK][PAWN];
    let safe = area & !pawns & !enemy_pawn_attacks;
    (safe.count_ones() as i32 * SPACE_PER_SQUARE).min(SPACE_MAX)
}

/// Pawn-structure penalty for one side: doubled, isolated, backward, islands.
/// Always >= 0, and hard-capped at `PAWN_STRUCTURE_CAP` so the whole group can
/// never approach the value of a pawn.
fn pawn_structure(pos: &Position, color: usize, enemy_pawns: u64, enemy_pawn_attacks: u64) -> i32 {
    let own = pos.bb[color][PAWN];
    if own == 0 {
        return 0;
    }

    let file_occupancy = file_fill(own) & 0xFF; // one bit per occupied file
    let n_pawns = own.count_ones() as i32;
    let n_files = file_occupancy.count_ones() as i32;

    // ---- doubled: every pawn on a file beyond the first one.
    let mut pen = (n_pawns - n_files) * DOUBLED_PAWN;

    // ---- pawn islands: a new island starts on every occupied file whose
    // predecessor file is empty. Only the islands after the first cost anything.
    let islands = (file_occupancy & !((file_occupancy << 1) & 0xFF)).count_ones() as i32;
    if islands > 1 {
        pen += (islands - 1) * PAWN_ISLAND;
    }

    // ---- isolated: neither adjacent file has a friendly pawn anywhere.
    let adjacent = ((own & !FILE_H) << 1) | ((own & !FILE_A) >> 1);
    let isolated = own & !file_fill(adjacent);
    pen += isolated.count_ones() as i32 * ISOLATED_PAWN;

    // ---- backward: every friendly pawn on the adjacent files is strictly in
    // front of it, its own file has no friendly pawn in front (so no pawn can
    // ever come to defend it), and its stop square is covered by an enemy pawn,
    // so advancing loses material. Isolated pawns are excluded because they are
    // already charged above and are backward by construction.
    let mut b = own & !isolated;
    while b != 0 {
        let sq = b.trailing_zeros() as usize;
        b &= b - 1;
        let f = file_of(sq);
        let r = rank_of(sq);

        let mut adjacent_files = 0u64;
        if f > 0 {
            adjacent_files |= FILE_A << (f - 1);
        }
        if f < 7 {
            adjacent_files |= FILE_A << (f + 1);
        }
        // A friendly pawn on an adjacent file that is not ahead means we are not
        // the rearmost, i.e. not backward.
        if own & adjacent_files & !front_ranks(color, r) != 0 {
            continue;
        }
        // Half-open: no friendly pawn ahead on this file, an enemy pawn ahead.
        let own_file = FILE_A << f;
        if own & own_file & front_ranks(color, r) != 0 || enemy_pawns & own_file & front_ranks(color, r) == 0 {
            continue;
        }
        // The stop square must be covered by an enemy pawn.
        let stop = if color == WHITE {
            if r >= 7 {
                continue;
            }
            sq + 8
        } else {
            if r == 0 {
                continue;
            }
            sq - 8
        };
        if enemy_pawn_attacks & (1u64 << stop) == 0 {
            continue;
        }
        pen += BACKWARD_PAWN;
    }

    pen.min(PAWN_STRUCTURE_CAP)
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

    // Space (middlegame only: the mg/eg taper erases it in the endgame) and
    // pawn-structure penalties.
    let w_pawns = pos.bb[WHITE][PAWN];
    let b_pawns = pos.bb[BLACK][PAWN];
    let w_attacks = pawn_attacks_bb(WHITE, w_pawns);
    let b_attacks = pawn_attacks_bb(BLACK, b_pawns);

    let space = space_score(pos, WHITE, b_attacks) - space_score(pos, BLACK, w_attacks);
    mg += space;

    let structure = pawn_structure(pos, WHITE, b_pawns, b_attacks)
        - pawn_structure(pos, BLACK, w_pawns, w_attacks);
    mg -= structure;
    eg -= structure;

    let score = (mg * phase + eg * (256 - phase)) / 256;

    // tempo
    let tempo = 10;
    if pos.side == WHITE {
        score + tempo
    } else {
        -(score - tempo)
    }
}
