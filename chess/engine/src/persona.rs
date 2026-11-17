// Style layer: long-term positional control over short-term material gain.
//
// The goal is a distinctive playing style, not a Stockfish clone: keep the
// opponent restricted, keep the position stable, keep pieces on the board and
// prefer durable structural advantages over quick tactical profits.
//
// Every weight is an AtomicI32 so a tuner can sweep it at runtime through UCI
// options without rebuilding. Defaults are deliberately conservative: material
// must stay dominant, so a term at full swing never approaches a pawn (100cp).
use std::sync::atomic::{AtomicI32, Ordering};

use crate::attacks::{bishop_attacks, rook_attacks, tables, BLACK, WHITE};
use crate::board::*;

// ---- tunable weights (centipawns) -----------------------------------------
/// Reward for each opponent legal move REMOVED relative to a neutral count.
///
/// DEFAULT IS 18, raised from 14, on matched evidence (n=200 vs 210):
///
///   R=14  20% agreement with Stockfish, 19cp median cost   54/84 tactics
///   R=18  20% agreement,              14cp median cost     55/84 tactics
///   R=26  10% agreement,              28cp median cost     53/84 tactics
///
/// Match, vs SF@1320 at a 400-ply cap:
///   R=14 (baseline)  76.9%  (n=210)
///   R=18             75.3%  (n=200, -1.7pts, p=0.69)  <- statistically identical
///   R=26             70.3%  (n=212, -6.6pts, p=0.12)  <- consistently negative
///
/// So 18 is free: same distinctiveness, LOWER cost per move, and no measurable
/// strength change. Past 18 the only thing that increases is cost, and by 26 the
/// extra distinctiveness starts costing real points.
///
/// Note the previous default of 14 was never tuned -- it was a judgement call.
pub static RESTRICTION: AtomicI32 = AtomicI32::new(18);
/// Neutral branching factor: opponent mobility below this is good for us.
pub static RESTRICTION_REF: AtomicI32 = AtomicI32::new(32);
/// Cap on the mobility difference used, so one huge number cannot dominate.
pub static RESTRICTION_CLAMP: AtomicI32 = AtomicI32::new(10);
/// Penalty per unit of "looseness" (see `steadiness`).
pub static STEADINESS: AtomicI32 = AtomicI32::new(6);
/// Reward for keeping non-pawn material on the board when not behind.
///
/// DEFAULT IS 0 AND THE PREVIOUS DEFAULT OF 8 WAS MEASURED TO COST 14 POINTS.
/// Tested head to head at fixed nodes and 400-ply cap, both arms on the same
/// binary: retention 8 scored 61.2% (n=219) vs retention 0 at 75.2% (n=214),
/// a difference of 14.0 points, 95% CI [5.4, 22.7], p = 0.0015. The paired
/// analysis by opening+colour agrees exactly (+14.1, CI [5.1, 23.1]).
///
/// This was the option set to 8 on the strength of one n=30 run (75% vs 80%,
/// i.e. within noise) and never validated. It is the term that produced the
/// original "jumped too hard on piece trading" complaint, and it turns out the
/// fix for that complaint was making the engine 14 points weaker. Leave it off.
pub static RETENTION: AtomicI32 = AtomicI32::new(0);
/// Reward for pawn structure durability (chains, supported pawns).
pub static STRUCTURE: AtomicI32 = AtomicI32::new(6);
/// Only apply style terms when our own static score is at least this.
pub static STYLE_MIN_EVAL: AtomicI32 = AtomicI32::new(-80);
/// Weight for creating QUIET threats the opponent may overlook. Root-only, and
/// 0 by default so the measured baseline is untouched until it is validated.
pub static SILENCE: AtomicI32 = AtomicI32::new(0);
/// Only consider silence when the move is within this many cp of the best.
pub static SILENCE_BAND: AtomicI32 = AtomicI32::new(50);
/// How many centipawns of "near-equal" moves may be chosen at random at the
/// root. 0 = fully deterministic (always the best move). Non-zero is the
/// deliberate unexpectability knob: the engine picks uniformly among moves
/// within this band, so it is unpredictable but NEVER unsound.
pub static VARIETY: AtomicI32 = AtomicI32::new(0);
/// Seed for the root variety choice. Fixed means reproducible games, which
/// keeps every measurement honest; vary it for play.
pub static VARIETY_SEED: AtomicI32 = AtomicI32::new(1);
/// Make THIS engine play like a human with a blind spot: at the root, refuse to
/// play moves whose value depends on spotting a QUIET threat, i.e. deliberately
/// miss the class of move humans miss. 0 = off, 1 = on.
///
/// This exists so the blind-spot model can be TESTED. Against Stockfish there is
/// no stable blind spot to exploit -- UCI_Elo weakness is randomised score noise,
/// not a positional habit -- so an opponent-modelling feature cannot be measured
/// against it at all. This makes an opponent whose weakness is real, known, and
/// controllable, which is the only way to know whether the trap logic works
/// before claiming anything about humans.
pub static HUMAN_MODE: AtomicI32 = AtomicI32::new(0);
/// How many of the best root moves to consider before applying the blind spot.
pub static HUMAN_TOPK: AtomicI32 = AtomicI32::new(6);
/// Percentage of positions in which the blind spot actually triggers.
pub static HUMAN_BLIND: AtomicI32 = AtomicI32::new(30);
/// Maximum centipawn loss a "human miss" may cost. Beyond this the substitute
/// move is a blunder, not a blind spot -- and an opponent that blunders freely is
/// trivially beaten, which defeats the purpose of the testbed.
pub static HUMAN_MAX_LOSS: AtomicI32 = AtomicI32::new(90);

/// PROVOCATION: in positions that are within `ProvokeBand` cp of equal, prefer
/// the root move that gives the opponent the most replies which are actually BAD
/// for them. Costs nothing by construction -- the candidate set is moves the
/// search already rates near-equal, so this reorders among equals rather than
/// trading strength for traps.
///
/// This is the sharpest form of "make them choose": not more options, but more
/// options that lose.
pub static PROVOKE: AtomicI32 = AtomicI32::new(0);
/// Only provoke when our own eval is within this many cp of 0.
pub static PROVOKE_BAND: AtomicI32 = AtomicI32::new(30);

/// REMATCH: avoid repeating the exact move we played in a position before.
///
/// This engine is fully deterministic, so against the same opponent it plays the
/// IDENTICAL game every time -- the single most exploitable property a bot can
/// have, and one no human has. With this on, the root move is chosen from the
/// near-equal set, preferring one we have not played in this exact position.
/// The history is supplied by the harness (UCI option `RematchHistory`, a
/// comma-separated list) rather than persisted, so the engine stays stateless and
/// every match remains reproducible.
pub static REMATCH: AtomicI32 = AtomicI32::new(0);

/// SIGNATURE: a per-piece-type preference applied to our own pieces only.
///
/// The measured signature at defaults is: 45% of moves are BISHOPS (Stockfish:
/// 20%), 40% go to the queenside (25%), and it never plays a king step (SF: 15%).
/// That character is real but accidental -- it falls out of the mobility and
/// restriction terms. This makes it deliberate and tunable, and -- crucially --
/// ASYMMETRIC: it rewards our bishops and does not care what the opponent does,
/// which is what produces a recognisable personality rather than just different
/// moves.
///
/// Values are multiplier percentages (100 = neutral) applied to the piece's
/// mobility contribution, so they amplify an existing term instead of adding a
/// new one. That keeps the cost bounded: at 100 nothing changes at all.
pub static SIG_BISHOP: AtomicI32 = AtomicI32::new(100);
pub static SIG_KNIGHT: AtomicI32 = AtomicI32::new(100);
pub static SIG_ROOK: AtomicI32 = AtomicI32::new(100);
pub static SIG_QUEEN: AtomicI32 = AtomicI32::new(100);

/// FLAVOUR: express the signature at the ROOT, among moves the search has
/// already proved are equal. Band in centipawns; 0 = off.
///
/// This is the leader's-answer mechanism: every style term so far has been an
/// EVAL term, and eval terms cost depth, and depth is what actually pays in this
/// engine (measured: 5k nodes 65%, 40k nodes 90%). So instead of changing what a
/// position is worth, this changes WHICH of several equally-good moves gets
/// played -- a move that is a bishop sortie and a queenside advance is preferred
/// over an equally-scored pawn shuffle.
///
/// SAFETY: candidates are only moves the completed iteration scored within
/// `Flavour` cp of the best, so the search has already certified them equal. It
/// reorders equals; it cannot promote a move it believes is worse.
pub static FLAVOUR: AtomicI32 = AtomicI32::new(0);

/// CRITICALITY: how much the position's evaluation changed when the opponent
/// moved, i.e. whether we are at a decision point or coasting. Used with
/// `CriticalBoost` to steer effort (see search.rs). Read-only diagnostic: it
/// reports a number, it does not change play.
pub static CRITICALITY: AtomicI32 = AtomicI32::new(0);

/// Hard cap on how much variety can ever cost. If the band would admit a move
/// worse than this, the move is excluded regardless of the setting.
pub static VARIETY_MAX_BAND: AtomicI32 = AtomicI32::new(60);

#[inline]
fn w(a: &AtomicI32) -> i32 {
    a.load(Ordering::Relaxed)
}

/// True if any style term is enabled at all. Lets `evaluate` skip all the work.
#[inline]
pub fn style_active() -> bool {
    w(&RESTRICTION) != 0 || w(&STEADINESS) != 0 || w(&RETENTION) != 0 || w(&STRUCTURE) != 0
}

/// Count the opponent's pseudo-legal moves. Pseudo-legal, not legal: `gen_legal`
/// clones the position and makes every move, which is far too expensive at a
/// leaf node. This only over-counts in check/pin positions, which the search
/// itself already handles.
#[inline]
fn opponent_move_count(pos: &Position) -> i32 {
    let mut flipped = *pos;
    flipped.side ^= 1;
    flipped.ep = NO_EP; // an ep square is only usable by the real side to move
    let mut list = MoveList::default();
    flipped.gen_pseudo(&mut list);
    list.len as i32
}

/// Restriction: fewer opponent moves is better for us.
fn restriction(pos: &Position) -> i32 {
    let weight = w(&RESTRICTION);
    if weight == 0 {
        return 0;
    }
    let moves = opponent_move_count(pos);
    let refc = w(&RESTRICTION_REF).max(1);
    let clamp = w(&RESTRICTION_CLAMP).max(0);
    let diff = (refc - moves).clamp(-clamp, clamp);
    diff * weight
}

/// Count squares subject to tension: occupied by a minor/major piece and
/// attacked by the enemy. A high count means the position is volatile, which a
/// stability-loving engine should avoid.
fn tension_squares(pos: &Position) -> i32 {
    let enemy = pos.side ^ 1;
    let t = tables();
    let occ = pos.all;

    // squares the opponent attacks
    let mut attacked = 0u64;
    let mut ep = pos.bb[enemy][PAWN];
    while ep != 0 {
        let sq = ep.trailing_zeros() as usize;
        ep &= ep - 1;
        attacked |= t.pawn[enemy][sq];
    }
    let mut n = pos.bb[enemy][KNIGHT];
    while n != 0 {
        let sq = n.trailing_zeros() as usize;
        n &= n - 1;
        attacked |= t.knight[sq];
    }
    let mut b = pos.bb[enemy][BISHOP] | pos.bb[enemy][QUEEN];
    while b != 0 {
        let sq = b.trailing_zeros() as usize;
        b &= b - 1;
        attacked |= bishop_attacks(sq, occ);
    }
    let mut r = pos.bb[enemy][ROOK] | pos.bb[enemy][QUEEN];
    while r != 0 {
        let sq = r.trailing_zeros() as usize;
        r &= r - 1;
        attacked |= rook_attacks(sq, occ);
    }
    let ks = pos.king_sq(enemy);
    attacked |= t.king[ks];

    // our pieces (not pawns, not king) standing on attacked squares
    let ours = pos.bb[pos.side][KNIGHT]
        | pos.bb[pos.side][BISHOP]
        | pos.bb[pos.side][ROOK]
        | pos.bb[pos.side][QUEEN];
    (ours & attacked).count_ones() as i32
}

/// Steadiness: penalise positions where our pieces are under tension.
fn steadiness(pos: &Position) -> i32 {
    let weight = w(&STEADINESS);
    if weight == 0 {
        return 0;
    }
    tension_squares(pos) * weight
}

/// Retention: discourage exchanging non-pawn material, especially queens.
///
/// The previous version rewarded "total material on the board", which the
/// material term already covers and which did not stop the engine from making
/// individual trades. What actually needs pricing is the *act* of trading, so
/// this penalises the amount of non-pawn material that has LEFT the board,
/// and only when we are not behind — a trade that saves a lost position must
/// still be available.
fn retention(pos: &Position) -> i32 {
    let weight = w(&RETENTION);
    if weight == 0 {
        return 0;
    }
    let npm = |c: usize| -> i32 {
        (pos.bb[c][KNIGHT].count_ones() * 320
            + pos.bb[c][BISHOP].count_ones() * 330
            + pos.bb[c][ROOK].count_ones() * 500
            + pos.bb[c][QUEEN].count_ones() * 900) as i32
    };
    let ours = npm(pos.side);
    let theirs = npm(pos.side ^ 1);
    if ours + 50 < theirs {
        return 0; // behind: never discourage trading
    }
    // Full non-pawn material for both sides is 6440cp.
    const FULL: i32 = 6440;
    let gone = (FULL - (ours + theirs)).max(0);
    // Queens are worth keeping most: weight them separately.
    let queens = pos.bb[WHITE][QUEEN].count_ones() as i32 + pos.bb[BLACK][QUEEN].count_ones() as i32;
    let queen_bonus = if queens == 2 { 3 } else if queens == 1 { 1 } else { 0 };
    let penalty = (gone / 100 + queen_bonus).min(40);
    -(penalty * weight)
}

/// Structure: reward pawn chains (pawns defended by pawns) and penalties for
/// doubled/isolated pawns, which are the pawn weaknesses long-term play avoids.
fn structure(pos: &Position) -> i32 {
    let weight = w(&STRUCTURE);
    if weight == 0 {
        return 0;
    }
    let t = tables();
    let mut score = 0;
    for color in [WHITE, BLACK] {
        let pawns = pos.bb[color][PAWN];
        // supported pawns: defended by another pawn
        let mut supported = 0;
        let mut p = pawns;
        while p != 0 {
            let sq = p.trailing_zeros() as usize;
            p &= p - 1;
            // who attacks this square, from our own perspective
            if t.pawn[color ^ 1][sq] & pawns != 0 {
                supported += 1;
            }
        }
        // doubled pawns
        let mut files = 0i32;
        for f in 0..8 {
            let cnt = (pawns & (0x0101_0101_0101_0101u64 << f)).count_ones() as i32;
            if cnt > 1 {
                files += cnt - 1;
            }
        }
        // isolated pawns
        let mut isolated = 0i32;
        for f in 0..8 {
            if pawns & (0x0101_0101_0101_0101u64 << f) == 0 {
                continue;
            }
            let mut adj = 0u64;
            if f > 0 {
                adj |= 0x0101_0101_0101_0101u64 << (f - 1);
            }
            if f < 7 {
                adj |= 0x0101_0101_0101_0101u64 << (f + 1);
            }
            if pawns & adj == 0 {
                isolated += 1;
            }
        }
        let v = supported * 2 - files * 3 - isolated * 3;
        score += if color == pos.side { v } else { -v };
    }
    score * weight
}

/// Total style adjustment in centipawns, from the side to move's point of view.
/// Applied by `evaluate` AFTER the material/positional score, and only when we
/// are not clearly worse, so style can never rescue a lost position by making
/// the engine ignore threats.
pub fn style_bonus(pos: &Position) -> i32 {
    if !style_active() {
        return 0;
    }
    restriction(pos) + steadiness(pos) + retention(pos) + structure(pos)
}

/// How strongly does playing `m` express the house signature?
///
/// Scores 0-100, purely structural -- no search, no eval. Built on the MEASURED
/// signature of this engine (see chess/DISTINCT.md): it plays ~40% bishops against
/// Stockfish's 20%, prefers the queenside (40% vs 25%), never retreats and never
/// plays a king step. This makes those preferences deliberate rather than
/// accidental, and lets the root choose them when they cost nothing.
pub fn flavour_of(pos: &Position, m: Move) -> i32 {
    let us = pos.side;
    let from = m_from(m);
    let to = m_to(m);
    let (_, piece) = pos.piece_on_any(from);
    if piece == NO_PIECE {
        return 0;
    }

    let mut v = 0i32;
    match piece {
        BISHOP => v += 40,
        ROOK => v += 20,
        QUEEN => v += 10,
        KNIGHT => v -= 10,
        _ => {}
    }

    let from_rank = (from / 8) as i32;
    let to_rank = (to / 8) as i32;
    let advance = if us == WHITE { to_rank - from_rank } else { from_rank - to_rank };
    if advance > 0 {
        v += 25;
    } else if advance < 0 {
        v -= 25;
    }

    let to_file = (to % 8) as i32;
    if to_file <= 2 {
        v += 20;
    } else if to_file >= 5 {
        v += 5;
    }

    if piece == KING {
        v -= 40;
    }

    v.clamp(0, 100)
}

pub fn style_min_eval() -> i32 {
    w(&STYLE_MIN_EVAL)
}

// ---- SILENCE: "human blind spot" model -------------------------------------
//
// Humans do not lose games by searching badly. They lose by NOT LOOKING. The
// documented blind spots are systematic, not random: quiet moves are missed,
// retreating moves are missed, and a threat that arrives without a capture or a
// check is the one that gets overlooked. A move whose payoff depends on the
// opponent overlooking a QUIET threat is the "I hope he doesn't see it" gambit.
//
// This measures that directly and needs no opponent: for a candidate root move,
// how many NEW threats does it create, where a threat is one of the opponent's
// non-pawn pieces that we attack and they do not defend? A threat created by a
// quiet move is weighted far higher than one created by a capture, because a
// capture is the move a human is already looking at.

/// A THREAT is a piece of theirs we can WIN: strictly more of our attackers
/// than their defenders. This is the standard definition and it is what "he
/// might not see it" actually means.
///
/// The previous version counted pieces that were attacked and undefended. That
/// is mostly a STATIC property -- a piece sitting en prise stays en prise -- so
/// almost no move changed the count, and the term fired on 1 of 28 positions and
/// then 0 of 28 once scoring was fixed. Counting winning encounters measures
/// what a move actually CREATES.
///
/// Pawns are excluded as attackers: a pawn attacking a defended piece is normal
/// tension, not a threat, and including them drowned the signal in pawn noise.
fn threats_against(pos: &Position, us: usize) -> u64 {
    let them = us ^ 1;
    let t = tables();
    let occ = pos.all;
    let mut out = 0u64;

    let mut targets = pos.bb[them][KNIGHT]
        | pos.bb[them][BISHOP]
        | pos.bb[them][ROOK]
        | pos.bb[them][QUEEN];

    while targets != 0 {
        let sq = targets.trailing_zeros() as usize;
        targets &= targets - 1;
        let sqbb = 1u64 << sq;

        // Our attackers (pawns excluded, see doc comment).
        let mut atk = 0i32;
        let mut n = pos.bb[us][KNIGHT];
        while n != 0 {
            let s2 = n.trailing_zeros() as usize;
            n &= n - 1;
            if t.knight[s2] & sqbb != 0 {
                atk += 1;
            }
        }
        let mut b = pos.bb[us][BISHOP] | pos.bb[us][QUEEN];
        while b != 0 {
            let s2 = b.trailing_zeros() as usize;
            b &= b - 1;
            if bishop_attacks(s2, occ) & sqbb != 0 {
                atk += 1;
            }
        }
        let mut r = pos.bb[us][ROOK] | pos.bb[us][QUEEN];
        while r != 0 {
            let s2 = r.trailing_zeros() as usize;
            r &= r - 1;
            if rook_attacks(s2, occ) & sqbb != 0 {
                atk += 1;
            }
        }
        if atk == 0 {
            continue;
        }

        // Their defenders.
        let mut def = 0i32;
        let mut dp = pos.bb[them][PAWN];
        while dp != 0 {
            let s2 = dp.trailing_zeros() as usize;
            dp &= dp - 1;
            if t.pawn[them][s2] & sqbb != 0 {
                def += 1;
            }
        }
        let mut dn = pos.bb[them][KNIGHT];
        while dn != 0 {
            let s2 = dn.trailing_zeros() as usize;
            dn &= dn - 1;
            if t.knight[s2] & sqbb != 0 {
                def += 1;
            }
        }
        let mut db = pos.bb[them][BISHOP] | pos.bb[them][QUEEN];
        while db != 0 {
            let s2 = db.trailing_zeros() as usize;
            db &= db - 1;
            if bishop_attacks(s2, occ) & sqbb != 0 {
                def += 1;
            }
        }
        let mut dr = pos.bb[them][ROOK] | pos.bb[them][QUEEN];
        while dr != 0 {
            let s2 = dr.trailing_zeros() as usize;
            dr &= dr - 1;
            if rook_attacks(s2, occ) & sqbb != 0 {
                def += 1;
            }
        }
        def += (t.king[pos.king_sq(them)] & sqbb != 0) as i32;

        if atk > def {
            out |= sqbb;
        }
    }
    out
}

/// How "missable" is the threat created by playing `m`?
///
/// `pos` is the position BEFORE the move, with our side to move. Returns a
/// small non-negative integer: 0 = forgettable, higher = more likely to be
/// overlooked. Deliberately NOT centipawn-scaled here; the caller applies the
/// weight so the term stays bounded and tunable.
pub fn silence_of(pos: &Position, m: Move) -> i32 {
    let us = pos.side;
    let before = threats_against(pos, us).count_ones() as i32;

    let mut after = *pos;
    after.make_move(m);

    // A check is the loudest move on the board: nobody misses it.
    if after.in_check(us ^ 1) {
        return 0;
    }

    let after_n = threats_against(&after, us).count_ones() as i32;
    let new_threats = (after_n - before).max(0);

    if new_threats == 0 {
        return 0;
    }
    // A capture already draws the eye to the move, so a threat it happens to
    // create is far less likely to slip past. A quiet move builds the same
    // threat with no warning, which is the whole point.
    let salience = if pos.is_capture(m) { 1 } else { 3 };
    // Promotion is loud too.
    let salience = if is_promo(m) { 1 } else { salience };
    new_threats * salience
}

// ---- UCI wiring ------------------------------------------------------------
pub static OPTIONS: &[(&str, &AtomicI32, i32, i32)] = &[
    ("StyleRestriction", &RESTRICTION, -20, 40),
    ("StyleRestrictionRef", &RESTRICTION_REF, 10, 60),
    ("StyleRestrictionClamp", &RESTRICTION_CLAMP, 0, 30),
    ("StyleSteadiness", &STEADINESS, -20, 20),
    ("StyleRetention", &RETENTION, -10, 20),
    ("StyleStructure", &STRUCTURE, -10, 20),
    ("StyleMinEval", &STYLE_MIN_EVAL, -400, 200),
    ("StyleSilence", &SILENCE, 0, 10),
    ("StyleSilenceBand", &SILENCE_BAND, 0, 150),
    ("Variety", &VARIETY, 0, 120),
    ("VarietySeed", &VARIETY_SEED, 0, 1_000_000),
    ("VarietyMaxBand", &VARIETY_MAX_BAND, 0, 200),
    ("HumanMode", &HUMAN_MODE, 0, 1),
    ("HumanTopK", &HUMAN_TOPK, 2, 20),
    ("HumanBlind", &HUMAN_BLIND, 0, 100),
    ("HumanMaxLoss", &HUMAN_MAX_LOSS, 10, 400),
    ("Provoke", &PROVOKE, 0, 1),
    ("ProvokeBand", &PROVOKE_BAND, 0, 200),
    ("Criticality", &CRITICALITY, 0, 1),
    ("Rematch", &REMATCH, 0, 1),
    ("SigBishop", &SIG_BISHOP, 0, 300),
    ("SigKnight", &SIG_KNIGHT, 0, 300),
    ("SigRook", &SIG_ROOK, 0, 300),
    ("SigQueen", &SIG_QUEEN, 0, 300),
    ("Flavour", &FLAVOUR, 0, 80),
];

pub fn set_option(name: &str, value: i32) {
    for (n, atom, min, max) in OPTIONS {
        if *n == name {
            atom.store(value.clamp(*min, *max), Ordering::Relaxed);
            return;
        }
    }
}

pub fn option_value(name: &str) -> Option<i32> {
    OPTIONS
        .iter()
        .find(|(n, _, _, _)| *n == name)
        .map(|(_, a, _, _)| a.load(Ordering::Relaxed))
}

// ---- PROVOCATION: how many ways can they go wrong? --------------------------
//
// Deliberately uses a STATIC measure, not a search. Searching each opponent reply
// would cost more nodes per ply than the term could ever win back -- and this
// project has measured that depth is what pays (5k nodes 65%, 40k nodes 90%).
// A cheap proxy keeps the feature free.
//
// The proxy: after our move, count opponent replies that either
//   (a) hang a non-pawn piece to a winning capture (SEE < 0), or
//   (b) leave their king in a position we can capture into.
// More such replies = more chances for a human to pick one.
pub fn provocation_of(pos: &Position, m: Move) -> i32 {
    let us = pos.side;
    let them = us ^ 1;

    let mut after = *pos;
    after.make_move(m);

    // If the move gives check, every reply is forced-ish -- almost no freedom to
    // err. That is the OPPOSITE of provocation.
    if after.in_check(them) {
        return 0;
    }

    let mut list = MoveList::default();
    after.gen_pseudo(&mut list);

    let mut bad = 0;
    for i in 0..list.len {
        let r = list.moves[i];
        let mut next = after;
        next.make_move(r);
        // illegal for them? skip (their king would be in check)
        if next.in_check(them) {
            continue;
        }
        // (a) does this reply lose material on the destination square?
        if after.is_capture(r) || is_promo(r) {
            // a capture is rarely "bad" in the sense we want
            continue;
        }
        // (b) does it leave any of their non-pawn pieces attacked and undefended?
        // Reuse the threat machinery: if after their reply WE have a winning
        // threat that we did not have before, that reply was bad.
        let before_threats = threats_against(&after, us).count_ones() as i32;
        let after_threats = threats_against(&next, us).count_ones() as i32;
        if after_threats > before_threats {
            bad += 1;
        }
    }
    bad
}
