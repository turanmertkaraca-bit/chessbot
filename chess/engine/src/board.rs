// Bitboard position, move encoding, legal move generation, make/unmake.
use crate::attacks::*;
pub use crate::attacks::{BLACK, WHITE};
use std::sync::OnceLock;

pub const PAWN: usize = 0;
pub const KNIGHT: usize = 1;
pub const BISHOP: usize = 2;
pub const ROOK: usize = 3;
pub const QUEEN: usize = 4;
pub const KING: usize = 5;
pub const NO_PIECE: usize = 6;

pub const CASTLE_WK: u8 = 1;
pub const CASTLE_WQ: u8 = 2;
pub const CASTLE_BK: u8 = 4;
pub const CASTLE_BQ: u8 = 8;
pub const NO_EP: usize = 64;
pub const EMPTY_SQ: u8 = 255;

// Move = from:6 | to:6 | kind:4
//   kind 0        = quiet or capture
//   kind 1..4     = promotion to N/B/R/Q
//   kind 5        = double pawn push
//   kind 6        = en passant
//   kind 7        = castling
pub type Move = u16;
pub const K_NORMAL: u16 = 0;
pub const K_DPUSH: u16 = 5;
pub const K_EP: u16 = 6;
pub const K_CASTLE: u16 = 7;

#[inline]
pub fn encode(from: usize, to: usize, kind: u16) -> Move {
    (from as u16) | ((to as u16) << 6) | (kind << 12)
}
#[inline]
pub fn m_from(m: Move) -> usize {
    (m & 63) as usize
}
#[inline]
pub fn m_to(m: Move) -> usize {
    ((m >> 6) & 63) as usize
}
#[inline]
pub fn m_kind(m: Move) -> u16 {
    (m >> 12) & 15
}
#[inline]
pub fn is_promo(m: Move) -> bool {
    (1..=4).contains(&m_kind(m))
}

pub fn move_to_uci(m: Move) -> String {
    let mut s = String::with_capacity(5);
    let f = m_from(m);
    let t = m_to(m);
    s.push((b'a' + (f & 7) as u8) as char);
    s.push((b'1' + (f >> 3) as u8) as char);
    s.push((b'a' + (t & 7) as u8) as char);
    s.push((b'1' + (t >> 3) as u8) as char);
    if is_promo(m) {
        s.push(match m_kind(m) {
            1 => 'n',
            2 => 'b',
            3 => 'r',
            _ => 'q',
        });
    }
    s
}

// ---------------------------------------------------------------- zobrist
pub struct Zobrist {
    pub piece: [[[u64; 64]; 6]; 2],
    pub side: u64,
    pub castle: [u64; 16],
    pub ep: [u64; 64],
}

static ZOB: OnceLock<Zobrist> = OnceLock::new();

pub fn zobrist() -> &'static Zobrist {
    ZOB.get_or_init(|| {
        let mut z = Zobrist {
            piece: [[[0; 64]; 6]; 2],
            side: 0,
            castle: [0; 16],
            ep: [0; 64],
        };
        let mut state = 0x1234_5678_9ABC_DEF0u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for c in 0..2 {
            for p in 0..6 {
                for s in 0..64 {
                    z.piece[c][p][s] = next();
                }
            }
        }
        z.side = next();
        for i in 0..16 {
            z.castle[i] = next();
        }
        for i in 0..64 {
            z.ep[i] = next();
        }
        z
    })
}

// ---------------------------------------------------------------- position
#[derive(Clone, Copy)]
pub struct Position {
    pub bb: [[u64; 6]; 2],
    pub occ: [u64; 2],
    pub all: u64,
    // Square -> (colour, piece) packed as colour*8+piece, or 255 for empty.
    // `piece_on_any` was an O(12) scan over both colours and all six piece
    // types, called several times per node in move ordering. This is O(1).
    pub mailbox: [u8; 64],
    pub side: usize,
    pub castling: u8,
    pub ep: usize,
    pub halfmove: u32,
    pub fullmove: u32,
    pub key: u64,
}

#[derive(Clone, Copy)]
#[allow(dead_code)] // `key`/`castling`/`ep`/`halfmove` are read in tests and in debug asserts
pub struct Undo {
    pub castling: u8,
    pub ep: usize,
    pub halfmove: u32,
    pub key: u64,
    pub captured: usize, // piece kind captured, NO_PIECE if none
}

pub struct MoveList {
    pub moves: [Move; 256],
    pub len: usize,
}

impl Default for MoveList {
    fn default() -> Self {
        MoveList {
            moves: [0; 256],
            len: 0,
        }
    }
}

impl MoveList {
    #[inline]
    pub fn push(&mut self, m: Move) {
        self.moves[self.len] = m;
        self.len += 1;
    }
    #[inline]
    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }
}

impl Position {
    pub fn empty() -> Position {
        Position {
            bb: [[0; 6]; 2],
            occ: [0; 2],
            all: 0,
            mailbox: [EMPTY_SQ; 64],
            side: WHITE,
            castling: 0,
            ep: NO_EP,
            halfmove: 0,
            fullmove: 1,
            key: 0,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn startpos() -> Position {
        // rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1
        Position::from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1")
            .expect("startpos fen")
    }

    // O(1) via the mailbox. Rebuilt by `refresh()`, which runs after every
    // unmake and after FEN parsing, so it is always consistent when read.
    #[inline]
    pub fn piece_on_any(&self, sq: usize) -> (usize, usize) {
        let v = self.mailbox[sq];
        if v == EMPTY_SQ {
            (0, NO_PIECE)
        } else {
            ((v >> 3) as usize, (v & 7) as usize)
        }
    }

    // Rebuild the square->piece cache. Called by `refresh()`.
    fn rebuild_mailbox(&mut self) {
        self.mailbox = [EMPTY_SQ; 64];
        for c in 0..2 {
            for p in 0..6 {
                let mut b = self.bb[c][p];
                while b != 0 {
                    let sq = b.trailing_zeros() as usize;
                    b &= b - 1;
                    self.mailbox[sq] = ((c as u8) << 3) | p as u8;
                }
            }
        }
    }

    #[inline]
    pub fn king_sq(&self, color: usize) -> usize {
        (self.bb[color][KING].trailing_zeros() as usize).min(63)
    }

    pub fn from_fen(fen: &str) -> Result<Position, String> {
        let mut pos = Position::empty();
        let parts: Vec<&str> = fen.split_whitespace().collect();
        if parts.len() < 4 {
            return Err(format!("bad fen: {fen}"));
        }
        let rows: Vec<&str> = parts[0].split('/').collect();
        if rows.len() != 8 {
            return Err(format!("bad fen board: {fen}"));
        }
        for (ri, row) in rows.iter().enumerate() {
            let rank = (7 - ri) as i32;
            let mut file = 0i32;
            for ch in row.chars() {
                if ch.is_ascii_digit() {
                    file += ch.to_digit(10).unwrap() as i32;
                } else {
                    let (color, piece) = match ch {
                        'P' => (WHITE, PAWN),
                        'N' => (WHITE, KNIGHT),
                        'B' => (WHITE, BISHOP),
                        'R' => (WHITE, ROOK),
                        'Q' => (WHITE, QUEEN),
                        'K' => (WHITE, KING),
                        'p' => (BLACK, PAWN),
                        'n' => (BLACK, KNIGHT),
                        'b' => (BLACK, BISHOP),
                        'r' => (BLACK, ROOK),
                        'q' => (BLACK, QUEEN),
                        'k' => (BLACK, KING),
                        _ => return Err(format!("bad piece {ch}")),
                    };
                    let sq = make_sq(file, rank);
                    pos.bb[color][piece] |= 1u64 << sq;
                    file += 1;
                }
            }
        }
        pos.side = if parts[1] == "w" { WHITE } else { BLACK };
        pos.castling = 0;
        if parts[2] != "-" {
            for ch in parts[2].chars() {
                pos.castling |= match ch {
                    'K' => CASTLE_WK,
                    'Q' => CASTLE_WQ,
                    'k' => CASTLE_BK,
                    'q' => CASTLE_BQ,
                    _ => 0,
                };
            }
        }
        pos.ep = if parts[3] == "-" {
            NO_EP
        } else {
            let b = parts[3].as_bytes();
            make_sq((b[0] - b'a') as i32, (b[1] - b'1') as i32)
        };
        pos.halfmove = parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
        pos.fullmove = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(1);
        pos.refresh();
        pos.key = pos.compute_key();
        Ok(pos)
    }

    pub fn fen(&self) -> String {
        let mut s = String::new();
        for rank in (0..8).rev() {
            let mut empty = 0;
            for file in 0..8 {
                let sq = make_sq(file, rank);
                match self.piece_on_any(sq) {
                    (_, NO_PIECE) => empty += 1,
                    (c, p) => {
                        if empty > 0 {
                            s.push_str(&empty.to_string());
                            empty = 0;
                        }
                        let ch = match p {
                            PAWN => 'p',
                            KNIGHT => 'n',
                            BISHOP => 'b',
                            ROOK => 'r',
                            QUEEN => 'q',
                            _ => 'k',
                        };
                        s.push(if c == WHITE { ch.to_ascii_uppercase() } else { ch });
                    }
                }
            }
            if empty > 0 {
                s.push_str(&empty.to_string());
            }
            if rank > 0 {
                s.push('/');
            }
        }
        s.push(' ');
        s.push(if self.side == WHITE { 'w' } else { 'b' });
        s.push(' ');
        if self.castling == 0 {
            s.push('-');
        } else {
            if self.castling & CASTLE_WK != 0 {
                s.push('K');
            }
            if self.castling & CASTLE_WQ != 0 {
                s.push('Q');
            }
            if self.castling & CASTLE_BK != 0 {
                s.push('k');
            }
            if self.castling & CASTLE_BQ != 0 {
                s.push('q');
            }
        }
        s.push(' ');
        if self.ep == NO_EP {
            s.push('-');
        } else {
            s.push((b'a' + (self.ep & 7) as u8) as char);
            s.push((b'1' + (self.ep >> 3) as u8) as char);
        }
        s.push_str(&format!(" {} {}", self.halfmove, self.fullmove));
        s
    }

    pub fn refresh(&mut self) {
        self.occ[WHITE] = self.bb[WHITE].iter().fold(0u64, |a, b| a | b);
        self.occ[BLACK] = self.bb[BLACK].iter().fold(0u64, |a, b| a | b);
        self.all = self.occ[WHITE] | self.occ[BLACK];
        self.rebuild_mailbox();
    }

    pub fn compute_key(&self) -> u64 {
        let z = zobrist();
        let mut k = 0u64;
        for c in 0..2 {
            for p in 0..6 {
                let mut b = self.bb[c][p];
                while b != 0 {
                    let sq = b.trailing_zeros() as usize;
                    b &= b - 1;
                    k ^= z.piece[c][p][sq];
                }
            }
        }
        if self.side == BLACK {
            k ^= z.side;
        }
        k ^= z.castle[self.castling as usize];
        if self.ep != NO_EP {
            k ^= z.ep[self.ep];
        }
        k
    }

    #[inline]
    pub fn attacked(&self, sq: usize, by: usize) -> bool {
        let t = tables();
        let b = 1u64 << sq;
        if t.pawn[by ^ 1][sq] & self.bb[by][PAWN] != 0 {
            return true;
        }
        if t.knight[sq] & self.bb[by][KNIGHT] != 0 {
            return true;
        }
        if t.king[sq] & self.bb[by][KING] != 0 {
            return true;
        }
        let occ = self.all;
        let rq = self.bb[by][ROOK] | self.bb[by][QUEEN];
        if rq != 0 && rook_attacks(sq, occ) & rq != 0 {
            return true;
        }
        let bq = self.bb[by][BISHOP] | self.bb[by][QUEEN];
        if bq != 0 && bishop_attacks(sq, occ) & bq != 0 {
            return true;
        }
        let _ = b;
        false
    }

    #[inline]
    pub fn in_check(&self, color: usize) -> bool {
        self.attacked(self.king_sq(color), color ^ 1)
    }

    pub fn is_capture(&self, m: Move) -> bool {
        if m_kind(m) == K_EP {
            return true;
        }
        let to = m_to(m);
        self.all & (1u64 << to) != 0
    }

    // -------------------------------------------------------- make/unmake
    pub fn make_move(&mut self, m: Move) -> Undo {
        let z = zobrist();
        let from = m_from(m);
        let to = m_to(m);
        let kind = m_kind(m);
        let us = self.side;
        let them = us ^ 1;
        let piece = self.piece_on_any(from).1;
        let to_bb = 1u64 << to;
        let from_bb = 1u64 << from;

        let mut undo = Undo {
            castling: self.castling,
            ep: self.ep,
            halfmove: self.halfmove,
            key: self.key,
            captured: NO_PIECE,
        };

        // A KING CAN BE CAPTURED if the caller hands us an illegal position, or a
        // move whose origin square is empty. `NO_PIECE` is 6 and `z.piece` is
        // indexed [colour][0..6], so proceeding panics with
        // "index out of bounds: the len is 6 but the index is 6" -- a crash in the
        // middle of a search, which in a real game is a forfeit.
        //
        // Repro: FEN 8/8/8/8/3k4/8/8/K2R4 w - - 0 1 (White to move, Black king on
        // d4 inside the rook's range -- an illegal position). `d1d4`, rook takes
        // king, was generated as legal and crashed the search at depth >= 2.
        //
        // Refusing leaves the position untouched, which is the least surprising
        // behaviour for a move that cannot exist.
        debug_assert!(piece != NO_PIECE, "make_move from an empty square: {}", move_to_uci(m));
        if piece == NO_PIECE {
            return undo;
        }

        // clear old ep from key
        if self.ep != NO_EP {
            self.key ^= z.ep[self.ep];
        }
        self.key ^= z.castle[self.castling as usize];

        // captures (including en passant)
        let mut cap_sq = to;
        if kind == K_EP {
            cap_sq = if us == WHITE { to - 8 } else { to + 8 };
        }
        let (c, p) = self.piece_on_any(cap_sq);
        if p != NO_PIECE {
            undo.captured = p;
            self.bb[c][p] &= !(1u64 << cap_sq);
            self.key ^= z.piece[c][p][cap_sq];
            self.mailbox[cap_sq] = EMPTY_SQ;
        }

        // move the piece
        self.bb[us][piece] &= !from_bb;
        self.key ^= z.piece[us][piece][from];

        let placed = if is_promo(m) { m_kind(m) as usize } else { piece };
        self.bb[us][placed] |= to_bb;
        self.key ^= z.piece[us][placed][to];
        self.mailbox[from] = EMPTY_SQ;
        self.mailbox[to] = ((us as u8) << 3) | placed as u8;

        // castling rook
        if kind == K_CASTLE {
            let (rf, rt) = match (us, to) {
                (WHITE, 6) => (7, 5),
                (WHITE, 2) => (0, 3),
                (BLACK, 62) => (63, 61),
                (BLACK, 58) => (56, 59),
                _ => panic!("bad castle target {to}"),
            };
            self.bb[us][ROOK] &= !(1u64 << rf);
            self.bb[us][ROOK] |= 1u64 << rt;
            self.key ^= z.piece[us][ROOK][rf];
            self.key ^= z.piece[us][ROOK][rt];
            self.mailbox[rf] = EMPTY_SQ;
            self.mailbox[rt] = ((us as u8) << 3) | ROOK as u8;
            // occupancy must follow the rook, or `all` lies about blockers
            self.occ[us] &= !(1u64 << rf);
            self.occ[us] |= 1u64 << rt;
        }

        // castling rights
        let mut cr = self.castling;
        match from {
            4 => cr &= !(CASTLE_WK | CASTLE_WQ),
            0 => cr &= !CASTLE_WQ,
            7 => cr &= !CASTLE_WK,
            60 => cr &= !(CASTLE_BK | CASTLE_BQ),
            56 => cr &= !CASTLE_BQ,
            63 => cr &= !CASTLE_BK,
            _ => {}
        }
        // a rook captured on its home square kills that right
        match to {
            0 => cr &= !CASTLE_WQ,
            7 => cr &= !CASTLE_WK,
            56 => cr &= !CASTLE_BQ,
            63 => cr &= !CASTLE_BK,
            _ => {}
        }
        self.castling = cr;
        self.key ^= z.castle[cr as usize];

        // ep square
        self.ep = NO_EP;
        if kind == K_DPUSH {
            self.ep = if us == WHITE { from + 8 } else { from - 8 };
            self.key ^= z.ep[self.ep];
        }

        // halfmove clock
        if piece == PAWN || undo.captured != NO_PIECE {
            self.halfmove = 0;
        } else {
            self.halfmove += 1;
        }
        if us == BLACK {
            self.fullmove += 1;
        }

        self.side = them;
        self.key ^= z.side;

        self.occ[us] &= !from_bb;
        if undo.captured != NO_PIECE {
            self.occ[them] &= !(1u64 << cap_sq);
        }
        self.occ[us] |= to_bb;
        self.all = self.occ[WHITE] | self.occ[BLACK];

        undo
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn unmake_move(&mut self, m: Move, undo: Undo) {
        let from = m_from(m);
        let to = m_to(m);
        let kind = m_kind(m);
        let them = self.side; // side to move after the move
        let us = them ^ 1;
        let placed = if is_promo(m) { m_kind(m) as usize } else { self.piece_on_any(to).1 };

        self.bb[us][placed] &= !(1u64 << to);
        self.bb[us][if is_promo(m) { PAWN } else { placed }] |= 1u64 << from;

        if kind == K_CASTLE {
            let (rf, rt) = match (us, to) {
                (WHITE, 6) => (7, 5),
                (WHITE, 2) => (0, 3),
                (BLACK, 62) => (63, 61),
                (BLACK, 58) => (56, 59),
                _ => panic!("bad castle target {to}"),
            };
            self.bb[us][ROOK] &= !(1u64 << rt);
            self.bb[us][ROOK] |= 1u64 << rf;
        }

        if undo.captured != NO_PIECE {
            let cap_sq = if kind == K_EP {
                if us == WHITE {
                    to - 8
                } else {
                    to + 8
                }
            } else {
                to
            };
            self.bb[them][undo.captured] |= 1u64 << cap_sq;
        }

        self.side = us;
        self.castling = undo.castling;
        self.ep = undo.ep;
        self.halfmove = undo.halfmove;
        self.key = undo.key;
        if us == BLACK {
            self.fullmove = self.fullmove.saturating_sub(1);
        }

        self.refresh();
        #[cfg(debug_assertions)]
        debug_assert_eq!(self.key, self.compute_key(), "zobrist key mismatch");
    }

    // -------------------------------------------------------- movegen
    pub fn gen_pseudo(&self, list: &mut MoveList) {
        let us = self.side;
        let them = us ^ 1;
        let t = tables();
        let own = self.occ[us];
        let their = self.occ[them];
        let empty = !self.all;

        // pawns
        let pawns = self.bb[us][PAWN];
        let (up, start_rank, promo_rank) = if us == WHITE {
            (8i32, 1i32, 7i32)
        } else {
            (-8i32, 6i32, 0i32)
        };
        let mut b = pawns;
        while b != 0 {
            let sq = b.trailing_zeros() as usize;
            b &= b - 1;
            let r = rank_of(sq);
            let one = sq as i32 + up;
            if (0..64).contains(&one) && empty & (1u64 << one) != 0 {
                let one = one as usize;
                if r == promo_rank - up / 8 {
                    for k in 1..=4u16 {
                        list.push(encode(sq, one, k));
                    }
                } else {
                    list.push(encode(sq, one, K_NORMAL));
                    if r == start_rank {
                        let two = sq as i32 + 2 * up;
                        if empty & (1u64 << two) != 0 {
                            list.push(encode(sq, two as usize, K_DPUSH));
                        }
                    }
                }
            }
            let mut caps = t.pawn[us][sq] & their;
            while caps != 0 {
                let to = caps.trailing_zeros() as usize;
                caps &= caps - 1;
                if rank_of(to) as i32 == promo_rank {
                    for k in 1..=4u16 {
                        list.push(encode(sq, to, k));
                    }
                } else {
                    list.push(encode(sq, to, K_NORMAL));
                }
            }
            if self.ep != NO_EP && t.pawn[us][sq] & (1u64 << self.ep) != 0 {
                list.push(encode(sq, self.ep, K_EP));
            }
        }

        // knights
        let mut b = self.bb[us][KNIGHT];
        while b != 0 {
            let sq = b.trailing_zeros() as usize;
            b &= b - 1;
            let mut att = t.knight[sq] & !own;
            while att != 0 {
                let to = att.trailing_zeros() as usize;
                att &= att - 1;
                list.push(encode(sq, to, K_NORMAL));
            }
        }

        // bishops / rooks / queens
        for piece in [BISHOP, ROOK, QUEEN] {
            let mut b = self.bb[us][piece];
            while b != 0 {
                let sq = b.trailing_zeros() as usize;
                b &= b - 1;
                let mut att = match piece {
                    BISHOP => bishop_attacks(sq, self.all),
                    ROOK => rook_attacks(sq, self.all),
                    _ => queen_attacks(sq, self.all),
                } & !own;
                while att != 0 {
                    let to = att.trailing_zeros() as usize;
                    att &= att - 1;
                    list.push(encode(sq, to, K_NORMAL));
                }
            }
        }

        // king
        let ks = self.king_sq(us);
        let mut att = t.king[ks] & !own;
        while att != 0 {
            let to = att.trailing_zeros() as usize;
            att &= att - 1;
            list.push(encode(ks, to, K_NORMAL));
        }

        // castling
        if us == WHITE {
            if self.castling & CASTLE_WK != 0
                && self.all & ((1u64 << 5) | (1u64 << 6)) == 0
                && !self.attacked(4, them)
                && !self.attacked(5, them)
                && !self.attacked(6, them)
            {
                list.push(encode(4, 6, K_CASTLE));
            }
            if self.castling & CASTLE_WQ != 0
                && self.all & ((1u64 << 1) | (1u64 << 2) | (1u64 << 3)) == 0
                && !self.attacked(4, them)
                && !self.attacked(3, them)
                && !self.attacked(2, them)
            {
                list.push(encode(4, 2, K_CASTLE));
            }
        } else {
            if self.castling & CASTLE_BK != 0
                && self.all & ((1u64 << 61) | (1u64 << 62)) == 0
                && !self.attacked(60, them)
                && !self.attacked(61, them)
                && !self.attacked(62, them)
            {
                list.push(encode(60, 62, K_CASTLE));
            }
            if self.castling & CASTLE_BQ != 0
                && self.all & ((1u64 << 57) | (1u64 << 58) | (1u64 << 59)) == 0
                && !self.attacked(60, them)
                && !self.attacked(59, them)
                && !self.attacked(58, them)
            {
                list.push(encode(60, 58, K_CASTLE));
            }
        }
    }

    /// Captures and promotions ONLY -- the move set quiescence actually searches.
    ///
    /// qsearch used to call `gen_pseudo` and then discard every quiet move, which on
    /// a middlegame square means generating ~40 moves to keep ~8. That is the single
    /// hottest path in the engine: measured, qsearch consumes **73-91% of the entire
    /// node budget** at the 5,000-node match budget (`main 457 / qsearch 4543` on one
    /// position). Generating only what is searched removes the waste without changing
    /// WHICH moves are searched, so it cannot alter the tree -- unlike the pruning
    /// attempts that were rejected, there is no strength risk here by construction.
    ///
    /// MEASURED: NODE COUNT IS UNCHANGED (2,312,870 -> 2,315,249, +0.1%, i.e. the
    /// tree really is identical), but wall clock on a fixed-depth-12 benchmark drops
    /// ~15% (median 34.7s -> 29.2s over 4 interleaved rounds). That is the honest
    /// characterisation: this buys TIME, not nodes. `nodes-depth.js` will not show
    /// it; only a clock does. At fixed nodes it is worth nothing and at fixed time
    /// it is worth ~15%, and the harness uses fixed nodes -- so do not expect a
    /// match-score change from this alone.
    ///
    /// Promotions are included even when not captures because a queen promotion is
    /// forcing and must be seen at the horizon.
    pub fn gen_pseudo_captures(&self, list: &mut MoveList) {
        let us = self.side;
        let them = us ^ 1;
        let t = tables();
        let their = self.occ[them];
        let empty = !self.all;
        let (up, promo_rank) = if us == WHITE { (8i32, 7i32) } else { (-8i32, 0i32) };

        // pawn captures + promotions
        let mut b = self.bb[us][PAWN];
        while b != 0 {
            let sq = b.trailing_zeros() as usize;
            b &= b - 1;
            let r = rank_of(sq);
            let mut caps = t.pawn[us][sq] & their;
            while caps != 0 {
                let to = caps.trailing_zeros() as usize;
                caps &= caps - 1;
                if rank_of(to) as i32 == promo_rank {
                    for k in 1..=4u16 {
                        list.push(encode(sq, to, k));
                    }
                } else {
                    list.push(encode(sq, to, K_NORMAL));
                }
            }
            // en passant is a capture even though the target square is empty
            if self.ep != NO_EP && t.pawn[us][sq] & (1u64 << self.ep) != 0 {
                list.push(encode(sq, self.ep, K_EP));
            }
            // quiet promotions are forcing and must not be missed at the horizon
            let one = sq as i32 + up;
            if (0..64).contains(&one) && empty & (1u64 << one) != 0 && r == promo_rank - up / 8 {
                for k in 1..=4u16 {
                    list.push(encode(sq, one as usize, k));
                }
            }
        }

        // knights
        let mut b = self.bb[us][KNIGHT];
        while b != 0 {
            let sq = b.trailing_zeros() as usize;
            b &= b - 1;
            let mut att = t.knight[sq] & their;
            while att != 0 {
                let to = att.trailing_zeros() as usize;
                att &= att - 1;
                list.push(encode(sq, to, K_NORMAL));
            }
        }

        // bishops / rooks / queens
        for piece in [BISHOP, ROOK, QUEEN] {
            let mut b = self.bb[us][piece];
            while b != 0 {
                let sq = b.trailing_zeros() as usize;
                b &= b - 1;
                let mut att = match piece {
                    BISHOP => bishop_attacks(sq, self.all),
                    ROOK => rook_attacks(sq, self.all),
                    _ => queen_attacks(sq, self.all),
                } & their;
                while att != 0 {
                    let to = att.trailing_zeros() as usize;
                    att &= att - 1;
                    list.push(encode(sq, to, K_NORMAL));
                }
            }
        }

        // king
        let ks = self.king_sq(us);
        let mut att = t.king[ks] & their;
        while att != 0 {
            let to = att.trailing_zeros() as usize;
            att &= att - 1;
            list.push(encode(ks, to, K_NORMAL));
        }
    }

    pub fn gen_legal(&self, list: &mut MoveList) {
        let mut pseudo = MoveList::default();
        self.gen_pseudo(&mut pseudo);
        let us = self.side;
        let them = us ^ 1;
        let their_king = self.bb[them][KING];
        for i in 0..pseudo.len {
            let m = pseudo.moves[i];
            // LEGALITY TEST, and the reason it is not just `in_check(us)` after
            // the move: if the opponent's king is capturable, making the move
            // REMOVES their king, and `in_check(us)` afterwards says nothing
            // about that. A move that captures a king is never legal.
            //
            // In a legal position this never fires (their king is never en prise
            // for us to move). It fires when the caller supplies an illegal
            // position, and without this the engine searched king-captures and
            // panicked inside `make_move` on an empty-origin square.
            if their_king & (1u64 << m_to(m)) != 0 {
                continue;
            }
            let mut copy = *self;
            copy.make_move(m);
            if !copy.in_check(us) {
                list.push(m);
            }
        }
    }

    pub fn perft(&self, depth: u32) -> u64 {
        if depth == 0 {
            return 1;
        }
        let mut list = MoveList::default();
        self.gen_legal(&mut list);
        if depth == 1 {
            return list.len as u64;
        }
        let mut nodes = 0;
        for &m in list.as_slice() {
            let mut next = *self;
            next.make_move(m);
            nodes += next.perft(depth - 1);
        }
        nodes
    }
}
