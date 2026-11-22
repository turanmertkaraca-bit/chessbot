// Evaluation: material + piece-square tables + tapered king safety + passed pawns.
// Hand-tuned (not NNUE), which is the main reason this engine is far weaker than
// Stockfish — it must compensate with search efficiency at low node counts.
use crate::board::*;
use crate::attacks::{file_of, tables, BLACK, WHITE};

pub const MG_VAL: [i32; 6] = [100, 320, 330, 500, 900, 20000];

#[inline]
fn persona_knight() -> i32 {
    crate::persona::option_value("SigKnight").unwrap_or(100)
}
#[inline]
fn persona_bishop() -> i32 {
    crate::persona::option_value("SigBishop").unwrap_or(100)
}
#[inline]
fn persona_rook() -> i32 {
    crate::persona::option_value("SigRook").unwrap_or(100)
}
#[inline]
fn persona_queen() -> i32 {
    crate::persona::option_value("SigQueen").unwrap_or(100)
}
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
                // THE PSTs ARE PRINTED RANK-8-FIRST, SO THE INDEX MUST BE MIRRORED.
                //
                // `PST_MG`/`PST_EG` are the standard PeSTO tables, and PeSTO prints
                // them with rank 8 as the FIRST row: `PST_EG[PAWN][0..8]` is a8..h8
                // and `PST_EG[PAWN][48..56]` is a1..h1. `sq` here is a1=0 (LERF), so
                // reading `PST[piece][sq]` directly reads the table UPSIDE DOWN.
                //
                // This was the largest defect in the engine, and it was invisible to
                // a colour-symmetry check because BOTH colours were wrong in the same
                // direction: white used `sq` and black used `mirror(sq)`, so both read
                // the same wrong table slot, `eval(fen) == -eval(mirror(fen))` still
                // held exactly, and the bug survived every symmetry test.
                //
                // Measured directly -- a lone pawn walked up the e-file with kings in
                // the corners, before the fix:
                //
                //   white pawn e2 387   e3 301   e4 253   e5 263   e6 295   e7 348
                //
                // i.e. ADVANCING A PAWN COST 134 CENTIPAWNS and the pawn had to reach
                // the 7th just to return to its starting value, because the pawn
                // table's rank-7 row (`98,134,61,95,68,126,34,-11`) was landing on
                // rank 2. The same inversion put the middlegame king-safety row on
                // rank 7, so the engine had no idea castling was safe -- measured:
                // ZERO castles in 59 opportunities across eight games, and still zero
                // at 40,000 nodes, which is how this was found.
                //
                // VALUE: +381.7 Elo in a 20-game head-to-head against the identical
                // binary (90.0%), and 90.0% again with colours swapped, so it is not
                // a colour artefact. Against Stockfish@1320: 94.3%, n=168, CI
                // [90.9, 97.8], 168 distinct games -- up from ~77% before.
                //
                // COST, stated honestly: nodes-to-depth-8 rises 1,385,992 -> 2,312,870
                // (+67%) and median depth at the 5,000-node match budget drops 4 -> 3.
                // A more realistic eval makes the tree more expensive per ply. The
                // matches say that trade is overwhelming, but it is a real trade, so
                // any future node-efficiency work must be measured against the
                // post-fix baseline of 2,312,870, not the old 1,385,981.
                let idx = if color == WHITE { mirror(sq) } else { sq };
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
        let mut nmob = 0i32;
        let mut nb = pos.bb[color][KNIGHT];
        while nb != 0 {
            let sq = nb.trailing_zeros() as usize;
            nb &= nb - 1;
            nmob += (t.knight[sq] & !own).count_ones() as i32;
        }
        let mut bmob = 0i32;
        let mut bb = pos.bb[color][BISHOP];
        while bb != 0 {
            let sq = bb.trailing_zeros() as usize;
            bb &= bb - 1;
            bmob += (crate::attacks::bishop_attacks(sq, pos.all) & !own).count_ones() as i32;
        }
        // ROOK AND QUEEN MOBILITY WAS MISSING ENTIRELY.
        //
        // Only knights and bishops were counted. Rooks and queens -- the pieces
        // that actually determine whether a position is active or passive -- had
        // no mobility term at all, so the eval could not tell a rook on an open
        // file from the same rook boxed behind its own pawns. That is exactly the
        // kind of positional judgement the long-game losses need: measured, games
        // >=140 plies score ~51% against ~87% for shorter ones, and long losses
        // average 230 plies, i.e. slow positional grind-downs rather than tactical
        // collapses.
        //
        // Rooks are counted at the knight/bishop rate; queens at half, because a
        // queen's raw move count is large and double-counts squares it already
        // controls, and full weight made the term dominate material.
        let mut rmob = 0i32;
        let mut rr = pos.bb[color][ROOK];
        while rr != 0 {
            let sq = rr.trailing_zeros() as usize;
            rr &= rr - 1;
            rmob += (crate::attacks::rook_attacks(sq, pos.all) & !own).count_ones() as i32;
        }
        let mut qmob = 0i32;
        let mut qq = pos.bb[color][QUEEN];
        while qq != 0 {
            let sq = qq.trailing_zeros() as usize;
            qq &= qq - 1;
            let att = crate::attacks::rook_attacks(sq, pos.all)
                | crate::attacks::bishop_attacks(sq, pos.all);
            qmob += (att & !own).count_ones() as i32;
        }

        // Signature multipliers, applied to OUR own pieces only (see persona).
        // Asymmetry is the point: a preference that applies to one side produces
        // a recognisable style, whereas a symmetric term just changes both sides
        // equally and cancels out.
        //
        // The multipliers are percentages (100 = neutral), so the defaults are a
        // no-op and the term can only add character on request.
        // KNIGHT and BISHOP get separate multipliers, so 100 really is neutral for
        // both. (Averaging them into one factor made the defaults non-neutral:
        // nodes-to-depth-8 moved 1,213,077 -> 1,314,026 at "neutral", which is how
        // this was caught.)
        let (w_n, w_b, w_r, w_q) = if color == pos.side {
            (
                persona_knight(),
                persona_bishop(),
                persona_rook(),
                persona_queen(),
            )
        } else {
            (100, 100, 100, 100)
        };
        let v = (nmob * w_n / 100) * 2
            + (bmob * w_b / 100) * 2
            + (rmob * w_r / 100) * 2
            + (qmob * w_q / 100);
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

    // DRIVE THE ENEMY KING TO THE EDGE WHEN WINNING AN ENDGAME.
    //
    // Measured weakness: K+R vs K often failed to mate inside 150 plies, while
    // K+Q vs K took 45. The eval had no term that makes progress once material is
    // won -- the king-and-pawn terms only care about OUR king, so shuffling was
    // scored the same as driving the enemy king to the rim.
    //
    // Standard fix, applied only when we are clearly ahead and few pieces remain:
    // reward (a) pushing the enemy king toward the edge, and (b) bringing our own
    // king closer, which is required to deliver mate. Both are scaled by how much
    // material advantage we hold, so a normal middlegame is untouched.
    let phase_w = phase_weight(pos);
    if phase_w < 80 {
        // Material lead measured the same way as the rest of eval (MG_VAL is in
        // centipawns), from the side to move's point of view.
        let big = 400;
        let lead = {
            let mut v = 0;
            for c in [WHITE, BLACK] {
                let mut w = 0;
                for p in 0..5 {
                    w += (pos.bb[c][p].count_ones() as i32) * MG_VAL[p];
                }
                v += if c == WHITE { w } else { -w };
            }
            if pos.side == WHITE { v } else { -v }
        };
        if lead > big {
            let ek = pos.king_sq(pos.side ^ 1);
            let ok = pos.king_sq(pos.side);
            let ef = (ek % 8) as i32;
            let er = (ek / 8) as i32;
            // Chebyshev distance from the enemy king to the nearest edge (0 = on rim)
            let edge = (ef.min(7 - ef)).min(er.min(7 - er));
            // centre of the board is index 3/4; more central = worse for a mating net
            let push_bonus = (3 - edge) * 14;
            let of = (ok % 8) as i32;
            let or = (ok / 8) as i32;
            let dist = ((of - ef).abs()).max((or - er).abs());
            let close_bonus = (7 - dist) * 8;
            let v = push_bonus + close_bonus;
            mg += if pos.side == WHITE { v } else { -v };
        }
    }

    let pp = passed_pawns(pos);
    eg += pp;

    let score = (mg * phase + eg * (256 - phase)) / 256;

    // tempo
    let tempo = 10;
    let base = if pos.side == WHITE {
        score + tempo
    } else {
        -(score - tempo)
    };

    // Style layer. Applied last, and only when we are not clearly worse: style
    // must never talk the engine into ignoring a losing position's threats.
    if crate::persona::style_active() && base >= crate::persona::style_min_eval() {
        base + crate::persona::style_bonus(pos)
    } else {
        base
    }
}
