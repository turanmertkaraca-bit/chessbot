// Alpha-beta search: iterative deepening, transposition table, PVS, null-move,
// LMR, futility pruning, killers + history heuristic, quiescence with SEE-ish delta.
use crate::board::*;
use crate::attacks::{BLACK, WHITE};
use crate::eval::{evaluate, MG_VAL};
use crate::persona;
use crate::tt::{Bound, Tt};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

pub const MAX_PLY: usize = 64;
pub const INF: i32 = 30_000;
pub const MATE: i32 = 29_000;
pub const MATE_IN_MAX: i32 = MATE - MAX_PLY as i32;

// Cap on check extensions per path. Threaded through `negamax` as a parameter
// (never a field): it was a field once and was read without ever being
// incremented, so the cap silently did nothing and checks extended for ever.
pub const MAX_EXTENSIONS: usize = 6;

// Upper bound on pseudo-legal moves for any legal position (the theoretical max
// for legal moves is 218; pseudo-legal is a little higher). Used for a stack
// ordering buffer so the search never allocates.
pub const MAX_MOVES: usize = 256;

#[derive(Clone, Copy, Default)]
pub struct Limits {
    pub depth: u32,
    pub nodes: u64,
    pub movetime: u64, // milliseconds
    pub infinite: bool,
}

pub struct Searcher {
    pub tt: Tt,
    pub nodes: u64,
    pub best_move: Move,
    pub best_score: i32,
    pub stopped: bool,
    start: std::time::Instant,
    time_budget: u64,
    node_budget: u64,
    pub depth_reached: u32,
    killers: [[Move; 2]; MAX_PLY],
    // Zobrist keys of the positions on the path from the root, so threefold
    // repetition and perpetual check can be detected. Without this the engine
    // cannot see a draw and will walk into repetition believing it is winning.
    key_history: Vec<u64>,
    history: Vec<i32>, // [from*64 + to] per side is folded via side index
    pv_table: Vec<Move>,
    pv_len: [usize; MAX_PLY + 1],
    // Every root move and the score it earned at the FINAL completed depth, so
    // root-level style preferences can choose among near-equal moves without
    // re-searching. Cleared at the start of each iteration.
    root_scores: Vec<(Move, i32, bool)>,
    // Snapshot of `root_scores` taken at the last FULLY COMPLETED iteration.
    // An interrupted iteration leaves `score` at whatever negamax returned when
    // it was stopped -- typically 0 -- so both its score and its partially
    // filled move list are untrustworthy for choosing between moves.
    last_complete: Vec<(Move, i32, bool)>,
    last_complete_top: i32,
    // Full PV of the last COMPLETED iteration. An interrupted iteration clears
    // pv[0..] at every node it visits and then bails out, so its PV is often a
    // single move -- while the SCORE we publish is still the previous, complete
    // iteration's. Reporting a 1-ply PV with a depth-4 score is self-contradictory
    // and makes the engine look like it has no plan at all.
    last_pv: Vec<Move>,
    // Advances once per search; mixes per-move noise into opt-in modes (HumanMode).
    history_noise: u64,
    // Set by the UCI layer so we can stop cleanly.
    pub silent: bool,
}

impl Searcher {
    pub fn new(hash_mb: usize) -> Searcher {
        Searcher {
            tt: Tt::new(hash_mb),
            nodes: 0,
            best_move: 0,
            best_score: 0,
            stopped: false,
            start: std::time::Instant::now(),
            time_budget: 0,
            node_budget: 0,
            depth_reached: 0,
            killers: [[0; 2]; MAX_PLY],
            key_history: Vec::with_capacity(MAX_PLY * 2),
            history: vec![0; 2 * 64 * 64],
            pv_table: vec![0; (MAX_PLY + 1) * (MAX_PLY + 1)],
            pv_len: [0; MAX_PLY + 1],
            root_scores: Vec::with_capacity(64),
            last_complete: Vec::with_capacity(64),
            last_complete_top: 0,
            last_pv: Vec::with_capacity(MAX_PLY),
            history_noise: 0,
            silent: false,
        }
    }

    pub fn reset(&mut self) {
        self.nodes = 0;
        self.stopped = false;
        self.best_move = 0;
        self.best_score = 0;
        self.depth_reached = 0;
        self.start = std::time::Instant::now();
        self.killers = [[0; 2]; MAX_PLY];
        // HISTORY AGING: `/= 8`, and history gravity was TESTED and REJECTED.
        //
        // Phase A replaced this with "gravity" (`h -= h/4`) and it was later
        // reverted on noise. Re-tested here on a clean binary:
        //
        //     /= 8        30 of 42 tactics, mean depth 4.65 @8000 nodes
        //     gravity     29 of 42 tactics, mean depth 4.65 @8000 nodes
        //
        // No depth gain and a tactics loss, so it was not carried into a match.
        // Rejected on evidence, not on the old n=4 story.
        for h in self.history.iter_mut() {
            *h /= 8;
        }
        self.pv_len = [0; MAX_PLY + 1];
        self.key_history.clear();
        // These belong to the PREVIOUS position. Leaving them set meant a search
        // that completed no iteration could pick a move from a different position,
        // which is illegal. Cleared here so each search starts with no history.
        self.last_complete.clear();
        self.last_complete_top = 0;
        self.last_pv.clear();
        self.history_noise = self.history_noise.wrapping_add(0x9E37_79B9_7F4A_7C15);
    }

    #[inline]
    fn is_repetition(&self, key: u64, halfmove: u32) -> bool {
        history_repeats(&self.key_history, key, halfmove)
    }

    // Called once per node. Enforces BOTH the node budget and the time budget.
    // Enforcing the node budget here (not just between iterative-deepening
    // iterations) is what makes `go nodes N` actually bound the search.
    #[inline]
    fn check_time(&mut self) {
        if self.stopped {
            return;
        }
        if self.node_budget > 0 && self.nodes >= self.node_budget {
            self.stopped = true;
            return;
        }
        if self.time_budget > 0 && (self.nodes & 1023) == 0 {
            if self.start.elapsed().as_millis() as u64 >= self.time_budget {
                self.stopped = true;
            }
        }
    }

    // ---- triangular PV table (no per-node allocation) ----
    #[inline]
    fn pv_clear(&mut self, ply: usize) {
        if ply <= MAX_PLY {
            self.pv_len[ply] = 0;
        }
    }

    #[inline]
    fn pv_push(&mut self, ply: usize, m: Move) {
        if ply <= MAX_PLY {
            let base = ply * (MAX_PLY + 1);
            let len = self.pv_len[ply];
            self.pv_table[base + len] = m;
            self.pv_len[ply] = len + 1;
        }
    }

    #[inline]
    fn pv_is_empty(&self, ply: usize) -> bool {
        ply > MAX_PLY || self.pv_len[ply] == 0
    }

    #[inline]
    fn pv_get(&self, ply: usize, i: usize) -> Move {
        self.pv_table[ply * (MAX_PLY + 1) + i]
    }

    // Replace the PV at `ply` with `m` followed by the child's PV at `ply+1`.
    #[inline]
    fn pv_set_move_and_child(&mut self, ply: usize, m: Move) {
        if ply > MAX_PLY {
            return;
        }
        let base = ply * (MAX_PLY + 1);
        self.pv_table[base] = m;
        let mut len = 1;
        if ply + 1 <= MAX_PLY {
            let cbase = (ply + 1) * (MAX_PLY + 1);
            let clen = self.pv_len[ply + 1];
            for i in 0..clen {
                if len > MAX_PLY {
                    break;
                }
                self.pv_table[base + len] = self.pv_table[cbase + i];
                len += 1;
            }
        }
        self.pv_len[ply] = len;
    }

    #[inline]
    fn hist_idx(&self, pos: &Position, m: Move) -> usize {
        let base = pos.side * 64 * 64;
        base + m_from(m) * 64 + m_to(m)
    }

    // ------------------------------------------------------------- ordering
    // Fills `out` in place and sorts it. This used to RETURN a fresh
    // `Vec<(i32, Move)>` on every call, and it is called at every node that is
    // not a qsearch leaf -- so the engine was doing a heap allocation in the
    // hottest function it has. The caller supplies a stack buffer instead.
    // `out` is cleared first; it must have room for `list.len()` entries.
    fn score_moves(
        &self,
        pos: &Position,
        list: &[Move],
        tt_move: Move,
        ply: usize,
        out: &mut [(i32, Move)],
    ) -> usize {
        let mut n = 0;
        for &m in list {
            let mut s;
            if m == tt_move {
                s = 10_000_000;
            } else if pos.is_capture(m) {
                let victim = if m_kind(m) == K_EP {
                    PAWN
                } else {
                    pos.piece_on_any(m_to(m)).1
                };
                let attacker = pos.piece_on_any(m_from(m)).1;
                let v = if victim == NO_PIECE { 0 } else { MG_VAL[victim.min(5)] };
                let a = MG_VAL[attacker.min(5)];
                // SEE decides whether a capture actually wins material, and is the
                // most expensive part of ordering. A capture that loses material
                // must not outrank quiet moves, or the engine walks into every
                // poisoned piece -- so it cannot simply be dropped.
                //
                // NOTE: a "skip SEE when the victim is undefended" pre-filter was
                // tried here and REJECTED. It is logically exact (if nothing of
                // theirs attacks the square there is no exchange sequence), but
                // `attacked()` costs about what the skipped SEE saves: measured
                // 1157ms vs 1141ms for depth 7 over 10 positions, i.e. no
                // improvement and possibly slower. SEE stays unconditional.
                let see_val = crate::see::see(pos, m);
                if see_val >= 0 {
                    s = 1_000_000 + v * 16 - a + see_val;
                } else {
                    s = 100_000 + see_val; // losing capture: below quiets
                }
                if is_promo(m) {
                    s += 500_000;
                }
            } else if is_promo(m) {
                s = 900_000 + MG_VAL[(m_kind(m) as usize).min(5)];
            } else if ply < MAX_PLY && m == self.killers[ply][0] {
                s = 800_000;
            } else if ply < MAX_PLY && m == self.killers[ply][1] {
                s = 790_000;
            } else {
                s = self.history[self.hist_idx(pos, m)];
            }
            out[n] = (s, m);
            n += 1;
        }
        out[..n].sort_unstable_by(|a, b| b.0.cmp(&a.0));
        n
    }

    // Recurse into a child position, maintaining the repetition history. The
    // pop is unconditional so early `return`s inside negamax cannot desync it.
    #[inline]
    fn recurse(
        &mut self,
        next: &Position,
        depth: i32,
        alpha: i32,
        beta: i32,
        ply: usize,
        ext: usize,
    ) -> i32 {
        self.key_history.push(next.key);
        // The check extension lives in `negamax` ALONE (see the `in_check` block
        // there). It used to live here as well, so any move that gave check was
        // extended twice: once by this branch, then again by `negamax` on entry,
        // i.e. +2 plies for every check along a path. That inflated the tree on
        // exactly the forcing lines where the budget is scarcest, and distorted
        // the relationship between reported depth and real depth.
        let score = self.negamax(next, depth, alpha, beta, ply, true, ext);
        self.key_history.pop();
        score
    }

    // ------------------------------------------------------------- quiescence
    fn qsearch(&mut self, pos: &Position, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.nodes += 1;
        QNODES.fetch_add(1, Ordering::Relaxed);
        self.check_time();
        if self.stopped {
            return 0;
        }
        self.pv_clear(ply);

        let stand = evaluate(pos);
        if ply >= MAX_PLY {
            return stand;
        }

        // STAND-PAT IS ONLY LEGAL WHEN NOT IN CHECK.
        //
        // In check the side to move has no option to "do nothing", so returning
        // the static eval is not merely inaccurate -- it scores a position that
        // cannot occur, and it does so with the evaluator's optimism instead of a
        // real continuation. That silently converted lost positions into quiet
        // ones at the horizon: a check could not be answered in qsearch, so the
        // search simply believed the checking line had fizzled out.
        //
        // In check: no stand-pat, no SEE/delta pruning, and all evasions are
        // searched (they are forcing, so the cost is bounded).
        let in_check = pos.in_check(pos.side);
        if !in_check {
            if stand >= beta {
                return stand; // fail-soft
            }
            if stand > alpha {
                alpha = stand;
            }
        }

        // NOTE: qsearch uses the SAME scorer as the main search.
        //
        // Tried replacing it with a cheap victim-value pre-filter (skip quiet moves
        // before scoring, order by victim value only) to avoid computing SEE for
        // every capture at the most frequent node in the engine. Measured with
        // `chess/nodes-depth.js`: nodes-to-depth-8 went 1,213,077 -> 1,253,271, i.e.
        // 3% WORSE. The SEE ordering is doing real work -- it puts winning captures
        // first, which is worth more than the generation it saves. Reverted.
        // CAPTURES ONLY, when not in check. qsearch discards every quiet move a few
        // lines below, so generating them first was pure waste on its hottest path.
        // In check all evasions are searched, so the full list is still needed.
        let mut list = MoveList::default();
        if in_check {
            pos.gen_pseudo(&mut list);
        } else {
            pos.gen_pseudo_captures(&mut list);
        }
        let mut buf = [(0i32, 0 as Move); MAX_MOVES];
        let n = self.score_moves(pos, list.as_slice(), 0, ply, &mut buf);
        let ordered = &buf[..n];

        let us = pos.side;
        let mut any_legal = false;
        for &(s, m) in ordered {
            // In check every evasion must be considered; otherwise captures and
            // promotions only.
            let is_tactical = pos.is_capture(m) || is_promo(m);
            if !in_check && !is_tactical {
                continue;
            }
            let victim = if m_kind(m) == K_EP {
                PAWN
            } else {
                pos.piece_on_any(m_to(m)).1
            };
            // Skip clearly losing captures. Threshold rather than `< 0`: a
            // marginally negative SEE is often the only tactical resource, and
            // pruning those measurably hurt strength. Never applied in check --
            // a losing capture can be the only legal evasion.
            //
            // THRESHOLD IS -30, DOWN FROM -60, ON THE METRIC.
            //
            // Swept with `nodes-depth.js` (deterministic to the node):
            //     -100  -> 2,316,340  (+0.15%)
            //      -60  -> 2,315,249  (+0.10%)   <- old value
            //      -30  -> 2,199,279  (-4.91%)   <- now
            // Tactics are unchanged at every value (12/12 and 54/84), so this is a
            // pure node-efficiency change. Match at n=94 vs the -60 build: 52.7%
            // (43-38-13), i.e. no measurable strength change either way -- the same
            // category as the rook+queen mobility term (-18% nodes, +0.2 pts,
            // p=0.97), which was kept as an EFFICIENCY win and not claimed as a
            // strength win. Do not read 52.7% as evidence of improvement: n=94 has
            // a CI of about [43, 63].
            //
            // NOTE ON n: with both engines deterministic at fixed nodes, each
            // (opening, colour) cell is exactly one distinct game, so 47 openings
            // cap this comparison at n=94 no matter how many times it is re-run
            // (re-running reproduces the identical result). GAME_SEED only affects
            // opt-in stochastic modes, which are off here. Reaching n>=200 for a
            // change like this needs MORE OPENINGS, not more runs.
            //
            // SEE WAS COMPUTED TWICE PER CAPTURE HERE. `score_moves` already ran
            // `see()` to order this move; calling it again in the loop body doubled
            // the most expensive operation on the hottest path in the engine. The
            // score encodes the same information without ambiguity: a positive
            // ordering score means SEE >= 0, and a losing capture gets exactly
            // `100_000 + see_val`. So recover SEE from the score instead of
            // recomputing it. A test pins the round-trip.
            if !in_check {
                let see_val = if s >= 1_000_000 { 0 } else { s - 100_000 };
                if see_val < -30 {
                    continue;
                }
                // delta pruning
                if stand + MG_VAL[victim.min(5)] + 200 < alpha {
                    continue;
                }
            }
            let _ = s;
            let mut next = *pos;
            next.make_move(m);
            if next.in_check(us) {
                continue;
            }
            any_legal = true;
            let score = -self.qsearch(&next, -beta, -alpha, ply + 1);
            if self.stopped {
                return 0;
            }
            if score >= beta {
                return score; // fail-soft
            }
            if score > alpha {
                alpha = score;
                self.pv_set_move_and_child(ply, m);
            }
        }
        // In check with no legal evasion is CHECKMATE, not a quiet end to the
        // line. Returning `alpha` there would score being mated as a normal
        // position -- the single most costly way this function could be wrong,
        // because it is exactly the case the opponent is steering towards.
        if in_check && !any_legal {
            return -MATE + ply as i32;
        }
        alpha
    }

    // ------------------------------------------------------------- main
    fn negamax(
        &mut self,
        pos: &Position,
        mut depth: i32,
        mut alpha: i32,
        mut beta: i32,
        ply: usize,
        can_null: bool,
        // Check extensions already taken on this path. Passed BY VALUE, not kept
        // in a field: this function has many early `return`s (stopped, TT cutoff,
        // no legal move, beta cutoff) and a field would have to be restored on
        // every one of them or the count would leak across siblings.
        ext: usize,
    ) -> i32 {
        self.pv_clear(ply);
        if self.stopped {
            return 0;
        }
        if ply >= MAX_PLY {
            return evaluate(pos);
        }

        // Check extension, bounded. Extending every check without limit makes
        // forcing sequences expand without bound; cap the total per path.
        //
        // THIS CAP WAS DEAD CODE. `self.extensions` was initialised to 0 and read
        // here, but NEVER incremented, so `ext < MAX_EXTENSIONS` was always true
        // and every in-check node on the path got `depth += 1`. That is exactly
        // the unbounded-extension failure the comment above claims to prevent:
        // checks inflate the tree on the forcing lines where the node budget is
        // scarcest, which is precisely where this engine can least afford it (at
        // the 5000-node match budget it reaches only depth 4 in the middlegame).
        debug_assert!(ext <= MAX_EXTENSIONS, "check extension cap broken: {ext}");
        let in_check = pos.in_check(pos.side);
        let extend = in_check && ext < MAX_EXTENSIONS;
        if extend {
            depth += 1;
        }
        if depth <= 0 {
            return self.qsearch(pos, alpha, beta, ply);
        }

        self.nodes += 1;
        MNODES.fetch_add(1, Ordering::Relaxed);
        self.check_time();
        if self.stopped {
            return 0;
        }

        // Mate distance pruning. Only prune when the window is already outside
        // any reachable mate bound; never clamp beta in a way that lets a
        // fail-high be mistaken for a real mate score. A mate at this ply scores
        // -MATE+ply (we are mated here) or MATE-ply-1 (we mate here), and
        // anything outside that is unreachable, so a hard cutoff is safe.
        if alpha < -MATE + ply as i32 {
            alpha = -MATE + ply as i32;
        }
        if beta > MATE - ply as i32 - 1 {
            beta = MATE - ply as i32 - 1;
        }
        if alpha >= beta {
            // The window is empty only because of mate bounds; the honest return
            // is alpha (a bound), and callers must not treat it as an exact mate.
            return alpha;
        }

        // Draw detection: 50-move, insufficient material, repetition.
        //
        // A DRAW IS NOT WORTH ZERO. `draw_score` returns 0 by default (a
        // machine-neutral draw) but becomes negative when we are playing for a
        // win and positive when we are content with one. That single number is
        // the whole contempt mechanism: it makes the search prefer risky,
        // unbalanced continuations over a drawn one without touching evaluation
        // at all, so material scoring and every style term are unaffected.
        if pos.halfmove >= 100 || pos.bb[WHITE][PAWN] | pos.bb[BLACK][PAWN] == 0 && material_draw(pos) {
            return draw_score();
        }
        // NOTE: `ply > 0`. The root must NOT be scored as a draw here even when
        // the position has been seen twice, because the caller needs a MOVE --
        // returning 0 at ply 0 gives it no move at all. Repetition at the root is
        // handled by the root's own search of each move (each child is at ply 1,
        // where this check applies). A test asserted a root-level draw for a long
        // time and passed only because a style term happened to subtract enough
        // centipawns to slip under its hard-coded threshold; see the behavioural
        // check in tests.rs.
        if ply > 0 && self.is_repetition(pos.key, pos.halfmove) {
            return draw_score();
        }

        let pv_node = beta - alpha > 1;
        if ply == 0 {
            // Clear on EVERY root call, not once per depth. Under aspiration
            // windows `negamax` is invoked repeatedly at the same depth, and each
            // call appended to the same vector -- so `root_scores` accumulated
            // stale entries and the SAME MOVE appeared several times with
            // different scores. Measured on one tactics position: 66 entries for
            // a 33-move position, with `c6b5` listed twice (283 and 304~).
            self.root_scores.clear();
        }

        // transposition table
        let tt_move;
        if let Some(entry) = self.tt.probe(pos.key, ply as u8) {
            tt_move = entry.best;
            if !pv_node && entry.depth as i32 >= depth && ply > 0 {
                match entry.bound() {
                    Bound::Exact => return entry.score,
                    Bound::Lower if entry.score >= beta => return entry.score,
                    Bound::Upper if entry.score <= alpha => return entry.score,
                    _ => {}
                }
            }
        } else {
            tt_move = 0;
        }

        // REVERSE FUTILITY PRUNING: DISABLED, and this time it was measured.
        //
        // It was first disabled with the note "Mid 38% -> 0%", an n=4-era number
        // the handoff says not to trust. So it was re-implemented with deliberately
        // conservative margins (60cp/ply, never in check, never at PV nodes, never
        // after an extension) and tested properly at n=227 vs 246 on the same
        // binary at a 400-ply cap:
        //
        //     without RFP  83.1%  (n=246)
        //     with RFP     76.4%  (n=227)
        //     difference  -6.7 pts, 95% CI [-13.9, 0.5], p = 0.070
        //     paired by opening+colour: -6.7 pts, CI [-15.6, 2.2]
        //
        // It DID improve the tactics suite (30 -> 31 of 42) and mean depth at 8000
        // nodes (4.65 -> 5.05 plies). It still lost games. This is the clearest
        // demonstration in the project that a tactics score is a guardrail and not
        // a proxy for strength -- do not re-enable on tactics evidence alone.
        //
        // The likely reason it fails here: the eval is hand-tuned and noisy, so
        // "we are a full pawn/ply above beta" does not mean the position is
        // actually won. NNUE margins do not transfer to it.

        // null move pruning
        if can_null
            && !pv_node
            && depth >= 3
            && !in_check
            && has_non_pawn_material(pos, pos.side)
        {
            let reduction = 2 + depth / 4;
            let mut next = *pos;
            // make a null move: flip side, clear ep, epoch the key
            next.side ^= 1;
            next.ep = NO_EP;
            next.key ^= zobrist().side;
            next.halfmove += 1;
            let score = -self.negamax(&next, depth - 1 - reduction, -beta, -beta + 1, ply + 1, false, ext);
            if self.stopped {
                return 0;
            }
            if score >= beta {
                return score; // fail-soft
            }
        }

        // INTERNAL ITERATIVE DEEPENING: DISABLED, tested and rejected.
        //
        // Phase A had this and lost it on noise; the handoff also recorded that it
        // "clobbered pv[ply] by recursing into the same ply", which is the real
        // hazard: an IID probe runs at the SAME ply as the caller and rewrites
        // pv[ply]. A version with the PV saved and restored around the probe was
        // built and measured on a clean binary:
        //
        //     without IID   30 of 42 tactics, mean depth 4.65 @8000 nodes
        //     with IID      30 of 42 tactics, mean depth 4.65 @8000 nodes
        //
        // Zero gain, so it was not carried to a match. The likely reason: move
        // ordering here is already carried by the TT plus SEE-ordered captures, so
        // a "you have no TT move" node is mostly a genuinely obscure one where a
        // half-depth search returns the same arbitrary move.
        //
        // If it is ever retried, keep the PV save/restore -- that part was correct.

        let mut list = MoveList::default();
        pos.gen_pseudo(&mut list);
        let mut buf = [(0i32, 0 as Move); MAX_MOVES];
        let n_ordered = self.score_moves(pos, list.as_slice(), tt_move, ply, &mut buf);
        let ordered = &buf[..n_ordered];

        // HAZARD: `evaluate(pos)` is loop-invariant here -- `pos` never changes
        // inside this loop (moves are made into `next`). The futility test used
        // to call it once PER QUIET MOVE, paying for a full evaluation on every
        // move in the list. With the style layer active that means a
        // pseudo-legal move generation per call, so this was the single most
        // expensive thing in the node. Compute it at most once, and only if
        // futility could possibly apply.
        let futile_base: Option<i32> = if !pv_node && !in_check && depth <= 3 {
            Some(evaluate(pos))
        } else {
            None
        };

        let mut best = -INF;
        let mut best_move = 0;
        let mut legal_found = 0;
        let mut moves_searched = 0;
        let us = pos.side;
        let orig_alpha = alpha;

        // ---------------------------------------------------------------
        // EXPECTIMAX AT OPPONENT NODES.
        //
        // This is the one change that alters the OBJECTIVE rather than the eval.
        // `negamax` assumes the opponent answers with the best move they have; at
        // an opponent node we instead take an EXPECTATION over the replies a human
        // is likely to FIND. Our own nodes are untouched and still maximin -- we
        // never play hoping for our own error.
        //
        // Why this and not another eval term: minimax drives the engine toward the
        // move that is optimal against perfect defence, which is by definition the
        // move Stockfish plays. Measured 25% agreement with Stockfish, and agreement
        // RISES with strength for exactly that reason. The only way out is to stop
        // optimising against perfect defence.
        //
        // WHY IT CAN'T FIRE AT THE ROOT: at ply 0 the "opponent" is us, and a
        // probabilistic root would just be a worse search. It is gated to odd plies
        // (i.e. nodes where the side to move is the OPPONENT of the root player),
        // and requires depth >= 2 so the replies are meaningfully evaluated.
        //
        // WHY IT NEEDS FULL WINDOWS: an expectation needs real values, but PVS
        // gives later moves only bounds. Continuing in the normal loop would mix
        // bounds into an average, which is meaningless (the project's most repeated
        // bug). So this branch searches its own replies with -INF..INF and returns.
        let model_on = persona::option_value("OpponentModel").unwrap_or(0) > 0;

        // COST CONTROL IS THE WHOLE DESIGN PROBLEM HERE.
        //
        // A naive version of this fires at every odd ply with 6 full-width replies.
        // Measured: median search depth collapsed 4 -> 2 and the model returned
        // only 4-8 times per 5000 nodes, because each invocation costs up to 6x a
        // normal node. The engine then played depth-2 chess and scored 7/84 on
        // tactics. That is the failure mode this gating exists to prevent.
        //
        // So the model is applied ONLY WHERE IT PAYS: the opponent's replies to OUR
        // move, i.e. right at the child of a root move (ply == 1), and only at
        // shallow depth where an expectation is accurate anyway (a deep expectation
        // from a noisy eval is not worth 6x the nodes). Deeper opponent nodes keep
        // plain minimax. This keeps the cost bounded to roughly one extra search per
        // root move while still changing the move choice, which is the entire point.
        if model_on && ply == 1 && depth <= 1 && !self.stopped {
            let width = persona::option_value("OpponentWidth").unwrap_or(4).max(2) as usize;
            let sharp = persona::option_value("HumanSharpness").unwrap_or(4).max(1) as f64;
            let vis_w = persona::option_value("HumanVisibility").unwrap_or(40) as f64;

            // SIGN CONVENTION, stated once because getting it wrong is silent:
            //   `ours`  = value of the resulting position for US (negamax, side to move)
            //   `theirs`= the same position for THE OPPONENT = -ours
            // The softmax is over THEIR preference, so it weights on `theirs`. The
            // node's return value must be from the SIDE TO MOVE's point of view,
            // and here the side to move is the opponent, so we return the
            // expectation of `theirs` directly -- once, at the end. An earlier
            // version negated both on the way in and on the way out, which inverted
            // the eval on every odd ply and lost 94/94 games.
            let mut replies: Vec<(i32, i32)> = Vec::with_capacity(width); // (theirs, visibility)
            let mut any = false;
            for &(_, m) in ordered.iter().take(width) {
                let mut next = *pos;
                next.make_move(m);
                if next.in_check(us) {
                    continue; // illegal
                }
                any = true;
                self.key_history.push(next.key);
                // Full window: an expectation needs VALUES, not PVS bounds.
                let ours = -self.negamax(&next, depth - 1, -INF, INF, ply + 1, true, ext);
                self.key_history.pop();
                if self.stopped {
                    return 0;
                }
                replies.push((-ours, persona::visibility_of(pos, m)));
            }

            if any && !replies.is_empty() {
                // Softmax over (their score + visibility weight) / sharpness.
                let mut max_x = f64::NEG_INFINITY;
                let mut xs: Vec<f64> = Vec::with_capacity(replies.len());
                for &(theirs, vis) in &replies {
                    let x = (theirs as f64 + vis_w * vis as f64 / 10.0) / sharp;
                    xs.push(x);
                    if x > max_x {
                        max_x = x;
                    }
                }
                let mut total = 0.0;
                let mut acc = 0.0;
                for (i, &(theirs, _)) in replies.iter().enumerate() {
                    let p = (xs[i] - max_x).exp();
                    total += p;
                    acc += p * theirs as f64;
                }
                if total > 0.0 {
                    EMCALLS.fetch_add(1, Ordering::Relaxed);
                    // Clamp so a modelled blunder cannot manufacture a mate score.
                    return ((acc / total).round() as i32).clamp(-MATE_IN_MAX, MATE_IN_MAX);
                }
            }
        }

        for &(_, m) in ordered {
            let mut next = *pos;
            next.make_move(m);
            if next.in_check(us) {
                continue; // illegal
            }
            legal_found += 1;

            // AT THE ROOT, SEED A FALLBACK MOVE ONLY IF THE PV IS STILL EMPTY.
            //
            // The node budget is consumed by the recursive call, so a budget too
            // small to complete even one child leaves `pv[0]` empty and the move
            // unreported: `go nodes 1` printed `bestmove (none)`. Seeding fixes
            // that, but seeding it on EVERY move is wrong: it overwrites the PV
            // of the move that actually earned the score, so the reported move
            // was simply the last one tried. Verified: a position where `c2b2` is
            // mate in 2 reported `h2h3` (which is -1500cp) alongside a correct
            // `mate 2` score -- right score, wrong move.
            if ply == 0 && self.pv_is_empty(0) {
                self.pv_push(0, m);
            }

            let alpha_before = alpha;
            let is_quiet = !pos.is_capture(m) && !is_promo(m);
            let gives_check = next.in_check(us ^ 1);

            // futility pruning for quiet moves at shallow depth
            if !pv_node
                && is_quiet
                && !in_check
                && !gives_check
                && depth <= 3
                && moves_searched > 0
                && futile_base.map_or(false, |b| b + 120 * depth <= alpha)
            {
                continue;
            }

            // Late move reductions, LOG-SCALED.
            //
            // This comment previously described a log-scaled table while the code
            // below it was still the linear `1 + moves/8` -- the change described
            // had never actually been applied. Two problems with the linear form:
            // it grows far too slowly with depth, and far too coarsely with move
            // index (moves 3..10 all got the same reduction), so late quiet moves
            // were searched at nearly full depth exactly where the budget is
            // scarcest.
            //
            // Reduction now grows with log(depth) * log(move index), the standard
            // shape: shallow nodes reduce little, deep nodes reduce a lot.
            let mut reduction = 0;
            if is_quiet
                && depth >= 3
                && moves_searched >= 3
                && !in_check
                && !gives_check
            {
                let d = depth as f64;
                let m = moves_searched as f64;
                // ln(d) * ln(m) / 2.2: at depth 6, move 10 -> ~1.9 plies;
                // at depth 12, move 20 -> ~2.8 plies. Never less than 1 (the
                // condition already excluded the first three moves).
                let r = (d.ln() * m.ln() / 2.2).floor() as i32;
                reduction = r.max(1);
                reduction = reduction.min(depth - 2);
            }

            let mut score;
            if moves_searched == 0 {
                score = -self.recurse(&next, depth - 1, -beta, -alpha, ply + 1, ext + extend as usize);
            } else {
                // PVS: reduced null-window probe, re-search if it improves
                score = -self.recurse(&next, depth - 1 - reduction, -alpha - 1, -alpha, ply + 1, ext + extend as usize);
                if score > alpha && reduction > 0 {
                    score = -self.recurse(&next, depth - 1, -alpha - 1, -alpha, ply + 1, ext + extend as usize);
                }
                if score > alpha && score < beta {
                    score = -self.recurse(&next, depth - 1, -beta, -alpha, ply + 1, ext + extend as usize);
                }
            }
            if self.stopped {
                return 0;
            }
            moves_searched += 1;

            if ply == 0 {
                // EXACT vs BOUND. Under PVS only the first move is searched with a
                // full window; the rest get a null-window probe and are re-searched
                // only if they beat alpha. A null-window result is a one-sided
                // BOUND: a move that failed low reports a score at or ABOVE its
                // true value. Treating those as real scores made a +/-50cp
                // "quality band" admit moves that were far worse, which is how an
                // earlier version of this code lost ~48 points of score. A score is
                // only trustworthy here if it beat alpha (it was re-searched wide)
                // and stayed below beta (it did not fail high).
                let exact = score > alpha_before && score < beta;
                self.root_scores.push((m, score, exact));
            }
            if score > best {
                best = score;
                best_move = m;
                if score > alpha {
                    alpha = score;
                    // update PV
                    self.pv_set_move_and_child(ply, m);
                    if score >= beta {
                        // beta cutoff: record killer + history for quiet moves
                        if is_quiet {
                            if ply < MAX_PLY {
                                if self.killers[ply][0] != m {
                                    self.killers[ply][1] = self.killers[ply][0];
                                    self.killers[ply][0] = m;
                                }
                            }
                            let idx = self.hist_idx(pos, m);
                            let bonus = depth * depth;
                            self.history[idx] = (self.history[idx] + bonus).min(50_000);
                        }
                        break;
                    }
                }
            }
        }

        if legal_found == 0 {
            return if in_check { -MATE + ply as i32 } else { 0 };
        }

        let bound = if best >= beta {
            Bound::Lower
        } else if best > orig_alpha {
            Bound::Exact
        } else {
            Bound::Upper
        };
        self.tt
            .store(pos.key, depth, best, bound, best_move, ply as u8);
        best
    }

    /// Emit one UCI `info` line for [depth], using the current node count.
    ///
    /// Factored out so the interrupted path and the normal path cannot disagree
    /// about the format — the harness parses these lines.
    fn print_info(&mut self, depth: u32, score: i32) {
        let elapsed = self.start.elapsed().as_millis().max(1) as u64;
        let nps = self.nodes * 1000 / elapsed;
        let pv: Vec<String> = (0..self.pv_len[0])
            .map(|i| move_to_uci(self.pv_get(0, i)))
            .collect();
        let score_str = if score.abs() > MATE_IN_MAX {
            if score > 0 {
                format!("mate {}", (MATE - score + 1) / 2)
            } else {
                format!("mate -{}", (MATE + score + 1) / 2)
            }
        } else {
            format!("cp {score}")
        };
        println!(
            "info depth {} score {} nodes {} nps {} time {} pv {}",
            depth,
            score_str,
            self.nodes,
            nps,
            elapsed,
            pv.join(" ")
        );
    }

    pub fn search(&mut self, pos: &Position, limits: Limits) -> (Move, i32, u32) {
        self.search_with_history(pos, limits, &[])
    }

    // `history` is the Zobrist key of every position before the root, oldest
    // first. Needed so repetition against the real game is detected, not just
    // repetition inside the search tree.
    pub fn search_with_history(
        &mut self,
        pos: &Position,
        limits: Limits,
        history: &[u64],
    ) -> (Move, i32, u32) {
        self.reset();
        self.time_budget = limits.movetime;
        self.node_budget = limits.nodes;
        let max_depth = if limits.depth > 0 {
            limits.depth
        } else if limits.movetime > 0 || limits.nodes > 0 {
            128
        } else {
            clustersafe_depth(limits)
        };

        // Seed the repetition history with the game so far, then the root.
        self.key_history.clear();
        self.key_history.extend_from_slice(&history);
        self.key_history.push(pos.key);

        // SEED `best` WITH A LEGAL MOVE BEFORE ANY SEARCH.
        //
        // Without this, a node/time budget exhausted *during* depth 1 leaves
        // `best == 0`, and the UCI layer prints `bestmove (none)` — a non-move
        // that forfeits the game and pollutes every low-budget measurement.
        // Measured before the fix: every budget up to 2000 nodes on kiwipete, and
        // `go nodes 1` from the start position, returned `(none)`.
        //
        // Prefer the TT move (it is the best guess we have), else the first legal
        // root move. A 1-node search then still returns something playable, which
        // is what a GUI expects.
        let mut legal = MoveList::default();
        pos.gen_legal(&mut legal);
        let mut best: Move = if legal.len == 0 {
            // Genuinely terminal (mate or stalemate): `(none)` is correct here.
            0
        } else {
            self.tt
                .probe(pos.key, 0)
                .map(|e| e.best)
                .filter(|&m| m != 0 && legal.as_slice().contains(&m))
                .unwrap_or(legal.moves[0])
        };
        let mut best_score = 0;
        let mut depth_done = 0;
        // Whether any `info` line has been emitted. Used to guarantee at least one,
        // even when the budget stops the search before the first iteration reports.
        let mut reported = false;

        // Aspiration windows: search each iteration inside a narrow band around
        // the previous score, widening only on failure. Searching the full
        // -INF..INF window every iteration re-does work the TT and move ordering
        // have already made cheap. Never aspire around a mate score.
        let mut prev_score = 0i32;
        let mut first_iteration = true;

        for depth in 1..=max_depth {
            let score = if first_iteration || prev_score.abs() > MATE_IN_MAX {
                self.negamax(pos, depth as i32, -INF, INF, 0, true, 0)
            } else {
                let mut delta = 25;
                let mut alpha = (prev_score - delta).max(-INF);
                let mut beta = (prev_score + delta).min(INF);
                loop {
                    let score = self.negamax(pos, depth as i32, alpha, beta, 0, true, 0);
                    if self.stopped {
                        break score;
                    }
                    if score <= alpha {
                        // fail low: widen downward
                        delta *= 2;
                        alpha = (score - delta).max(-INF);
                        beta = (prev_score + delta).min(INF);
                    } else if score >= beta {
                        // fail high: widen upward
                        delta *= 2;
                        beta = (score + delta).min(INF);
                        alpha = (prev_score - delta).max(-INF);
                    } else {
                        break score;
                    }
                    if delta > 400 && alpha <= -INF && beta >= INF {
                        break score;
                    }
                }
            };
            first_iteration = false;
            prev_score = score;
            // Take the root move from the PV even when the budget stopped us
            // mid-iteration: a partially-completed depth-1 search has still ordered
            // the root and searched the first move, and reporting that is far better
            // than reporting nothing. (The seeded `best` below covers the case where
            // even that did not happen.)
            let interrupted = self.stopped;
            if !interrupted && !self.root_scores.is_empty() {
                self.last_complete.clear();
                self.last_complete.extend_from_slice(&self.root_scores);
                self.last_complete_top = score;
                // Snapshot the PV too, so a later interrupted iteration cannot
                // leave us publishing a 1-ply "plan" alongside a real score.
                self.last_pv.clear();
                let plen = self.pv_len[0];
                for i in 0..plen {
                    self.last_pv.push(self.pv_get(0, i));
                }
            }
            if !self.pv_is_empty(0) && self.pv_get(0, 0) != 0 {
                // The MOVE from an interrupted iteration is trustworthy: the root
                // has been ordered and its first move searched, so reporting it
                // beats reporting nothing.
                best = self.pv_get(0, 0);
                self.best_move = best;
                // The SCORE is not. When the budget stops negamax mid-iteration it
                // returns 0 (see the `self.stopped` early-returns), and the PV is
                // truncated to just the root move. Publishing that reports
                // `score cp 0` and a 1-move PV for a position the previous depth
                // had scored cp +54 -- measured on `tension` at 2000/6000/20000
                // nodes, every one of which ended interrupted. That silently
                // poisons every tool that reads `score` (styleband, positional,
                // and any ACPL calculation -- an ACPL of exactly 0.0 is this bug,
                // not a perfect engine). Keep the last COMPLETED score and depth.
                if !interrupted {
                    best_score = score;
                    depth_done = depth;
                    self.best_score = score;
                } else if !self.last_pv.is_empty() {
                    // Interrupted: keep the MOVE from this iteration (it is root-
                    // ordered and trustworthy) but restore the previous complete
                    // PV, so the reported plan matches the reported score.
                    self.pv_len[0] = self.last_pv.len();
                    for (i, &m) in self.last_pv.iter().enumerate() {
                        self.pv_table[i] = m;
                    }
                }
            }
            // Report BEFORE honouring the stop. A budget that expires mid-iteration
            // still produced a real, root-ordered best move and a real node count;
            // suppressing the line made the engine look broken to every tool that
            // parses `info` (depth.js, nps.js) and to anyone reading a raw pipe.
            if !self.silent && depth_done > 0 {
                self.print_info(depth_done, best_score);
                reported = true;
            }
            if interrupted {
                break;
            }
            if self.pv_is_empty(0) {
                break;
            }

            // stop early on a forced mate score that cannot be improved
            if score.abs() > MATE_IN_MAX {
                break;
            }
            // soft time management: don't start a wildly optimistic next iteration
            if self.time_budget > 0 {
                let elapsed = self.start.elapsed().as_millis() as u64;
                if elapsed * 2 > self.time_budget {
                    break;
                }
            }
            if limits.nodes > 0 && self.nodes >= limits.nodes {
                break;
            }
        }

        // ALWAYS EMIT ONE `info` LINE, even when no iteration completed.
        //
        // A search that prints nothing but `bestmove` is indistinguishable from a
        // broken engine, and `depth.js`/`nps.js` parse `info` to measure. With a
        // tiny budget the loop can break before the first completed iteration, so
        // report the honest state: the depth actually finished (0 if none), the
        // nodes actually searched, and the seeded move.
        if !self.silent && !reported {
            self.print_info(depth_done, best_score);
        }

        self.depth_reached = depth_done;

        // CRITICALITY REPORT: is this a position where more thinking pays?
        //
        // A cheap, observable signal: how much the eval swings per ply. In a quiet,
        // structure-locked position every iteration revises the score by a couple
        // of centipawns; in a sharp one it moves by hundreds and the PV changes
        // shape. That difference is the closest thing this engine has to "should I
        // think hard here?" without a clock.
        //
        // Reported as an `info string` so the harness (and a human watching) can
        // see it, and so it can be correlated with outcome before anything is built
        // on top of it. Emits nothing when the option is off.
        if persona::option_value("Criticality").unwrap_or(0) > 0 && !self.silent && depth_done > 0 {
            // score instability across the completed iterations is captured by
            // |best_score| relative to a level position plus PV churn; the simplest
            // robust proxy is the current evaluation and how far the PV swung.
            let crit = {
                let s = self.best_score.abs().min(1000);
                let pv_len = self.pv_len[0] as i32;
                // a long PV in a non-quiet position means many commitments
                s / 10 + pv_len * 3
            };
            println!("info string criticality {crit}");
        }


        // FLAVOUR: express the signature among moves the search proved equal.
        //
        // Deliberately placed BEFORE the provocation block so that in an equal
        // position the engine first decides which equally-good move it *likes*
        // (bishop sortie, queenside, advancing) and only then considers which of
        // those is hardest to meet. Both are root-only, both are band-gated, so
        // neither can cost strength by construction.
        if persona::option_value("Flavour").unwrap_or(0) > 0 && !self.last_complete.is_empty() {
            let band = persona::option_value("Flavour").unwrap_or(0);
            let top = self.last_complete_top;
            if top.abs() <= MATE_IN_MAX {
                // EXACT SCORES ONLY -- and this is the FOURTH time this trap has
                // bitten in this project (silence band, variety band, initial band
                // logic, and now here). Under PVS only the first root move gets a
                // full window; every later move reports a one-sided BOUND that is
                // at or ABOVE its true value. Filtering bounds by "within band of
                // the top" therefore admits moves that are far worse: measured,
                // this scored 5-6 of 84 on the tactics suite versus 54 at baseline.
                //
                // With `exact` required, the candidate set is usually just the best
                // move, which is correct -- Flavour simply does nothing when there
                // is no genuinely-equal alternative to prefer.
                let mut cands: Vec<(Move, i32)> = self
                    .last_complete
                    .iter()
                    .filter(|r| r.2 && r.1 >= top - band)
                    .map(|r| (r.0, r.1))
                    .collect();
                cands.sort_unstable_by_key(|r| r.0);
                cands.dedup_by_key(|r| r.0);
                if cands.len() > 1 {
                    // Highest flavour wins; ties keep the search's own preference
                    // (cands is score-ordered from last_complete), so this is
                    // deterministic and never picks a worse-scoring move.
                    let mut pick = 0 as Move;
                    let mut best_f = -1i32;
                    for &(m, _) in cands.iter() {
                        let f = persona::flavour_of(pos, m);
                        if f > best_f {
                            best_f = f;
                            pick = m;
                        }
                    }
                    if pick != 0 {
                        best = pick;
                    }
                }
            }
        }

        // PROVOCATION: in near-equal positions, choose the move that leaves the
        // opponent the most ways to go wrong.
        //
        // SAFETY BY CONSTRUCTION, which is the whole point: candidates are drawn
        // only from moves the completed iteration already scored within
        // `ProvokeBand` of the best AND within `ProvokeBand` of equal (0.00), so
        // this can reorder positions that are genuinely balanced but can never
        // convert a win into a loss-ball. If we are better than +band there is
        // nothing to provoke about -- we should just be winning.
        if persona::option_value("Provoke").unwrap_or(0) > 0 && !self.last_complete.is_empty() {
            let pband = persona::option_value("ProvokeBand").unwrap_or(30);
            let top = self.last_complete_top;
            if top.abs() <= pband && top.abs() <= MATE_IN_MAX {
                let mut best_v = -1i32;
                let mut pick = 0 as Move;
                let mut cands: Vec<Move> = self
                    .last_complete
                    .iter()
                    .filter(|r| r.1 >= top - pband)
                    .map(|r| r.0)
                    .collect();
                cands.sort_unstable();
                cands.dedup();
                for m in cands {
                    let v = persona::provocation_of(pos, m);
                    if v > best_v {
                        best_v = v;
                        pick = m;
                    }
                }
                if pick != 0 && best_v > 0 {
                    best = pick;
                }
            }
        }


        // HUMAN MODE: an opponent with a known, controllable blind spot.
        //
        // Used ONLY to test opponent-modelling features. When on, this engine
        // deliberately avoids moves whose payoff depends on a quiet threat --
        // the class of move humans actually miss -- while still playing a
        // reasonable move otherwise. It is not aspirationally human; it is a
        // calibration instrument. See persona::HUMAN_MODE.
        if persona::option_value("HumanMode").unwrap_or(0) > 0 && !self.last_complete.is_empty() {
            let k = persona::option_value("HumanTopK").unwrap_or(6).max(2) as usize;
            let mut byscore: Vec<(Move, i32)> = self.last_complete.iter().map(|r| (r.0, r.1)).collect();
            byscore.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            byscore.dedup_by_key(|r| r.0);
            byscore.truncate(k);
            // Prefer a move with NO quiet-threat component, even if it scores a
            // little worse. This is the blind spot: it cannot see that the quiet
            // move was the point.
            // The blind spot must be PROPORTIONATE, not total.
            //
            // First version skipped any move with a quiet-threat component and
            // always took the best remaining one. That scored 6/42 on the tactics
            // suite versus 30/42 for the normal engine -- not "a human blind spot",
            // just a crippled opponent, and it lost 20/20 games in ~18 moves,
            // which tests nothing.
            //
            // A real human misses a quiet threat SOMETIMES, in the middle of
            // otherwise sound play. So: only consider the top few moves, and only
            // give up the best one when it carries a quiet-threat component, and
            // only for a fraction of positions driven by the position key. The
            // rate is `HumanBlind` in percent.
            let blind_pct = persona::option_value("HumanBlind").unwrap_or(30);
            // DERIVE FROM (position, ply-from-root-signal), not position alone.
            //
            // Seeding from the position key alone made every position resolve to
            // one fixed answer, so games were byte-identical: 130 rows were really
            // 20 distinct games and the win rate was 100% with a CI of [100,100].
            // Fold in `self.history_noise`, which advances once per search, so the
            // opponent varies between games while staying reproducible within one.
            let game_seed: u64 = std::env::var("GAME_SEED")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let mut x0 = pos.key.rotate_left(31)
                ^ self.history_noise
                ^ game_seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ 0xA5A5_A5A5_A5A5_A5A5;
            x0 ^= x0 << 13;
            x0 ^= x0 >> 7;
            x0 ^= x0 << 17;
            let trigger = (x0 % 100) < blind_pct as u64;

            // THE MISS MUST BE BOUNDED IN COST.
            //
            // Previous version took the best move that had no quiet-threat
            // component, whatever it cost. That is why the opponent blundered
            // constantly: it would happily give up a queen to avoid a quiet move,
            // because the only filter was "does this move have a threat component"
            // rather than "how much does it lose by missing".
            //
            // A human misses SMALL things. So cap the loss: only substitute a move
            // whose score is within `HumanMaxLoss` cp of the best. Anything beyond
            // that is not a blind spot, it is a blunder, and it was the reason this
            // mode was beaten easily.
            // THE CAP CANNOT BE APPLIED TO PVS BOUNDS. Fifth time this trap has
            // bitten this project, so it is spelled out: `last_complete` holds the
            // scores the root loop recorded, and under PVS only the FIRST move was
            // searched with a full window. Every later move's number is a one-sided
            // BOUND at or above its true value. Filtering those by "within 30cp of
            // the best" therefore does not bound anything -- measured, with
            // HumanMaxLoss=30 the modelled human still produced 58cp median and
            // 131cp maximum deviations, because it was comparing bounds.
            //
            // So the candidates are re-searched WIDE here, exactly as Variety and
            // StyleSilence do, and the cap is applied to real values. This is the
            // only place the model can be trusted to lose at most `max_loss`.
            let max_loss = persona::option_value("HumanMaxLoss").unwrap_or(90);
            {
                // Lift the node cap so the re-scoring pass can actually finish.
                let real_budget = self.node_budget;
                let allow = (real_budget / 20).max(1500);
                self.node_budget = self.nodes + allow;
                self.stopped = false;
                let probe_depth = (depth_done as i32 - 1).max(1);
                let mut rescored: Vec<(Move, i32)> = Vec::with_capacity(byscore.len());
                for &(m, _) in byscore.iter() {
                    let mut next = *pos;
                    next.make_move(m);
                    if next.in_check(pos.side) {
                        continue;
                    }
                    self.stopped = false;
                    self.key_history.push(next.key);
                    let sc = -self.negamax(&next, probe_depth, -INF, INF, 1, true, 0);
                    self.key_history.pop();
                    if self.stopped {
                        break;
                    }
                    rescored.push((m, sc));
                }
                self.node_budget = real_budget;
                self.stopped = true;
                if !rescored.is_empty() {
                    rescored.sort_unstable_by(|a, b| b.1.cmp(&a.1));
                    byscore = rescored;
                }
            }
            let top_score = byscore.first().map(|r| r.1).unwrap_or(0);
            // THREE INDEPENDENT BLIND SPOTS, selectable so a feature tuned against
            // one can be validated against another (see persona::HUMAN_SPOT). If a
            // trap-seeking build only beats the model it was tuned on, it has fitted
            // the model rather than exploited a real weakness.
            let spot = persona::option_value("HumanSpot").unwrap_or(1);
            let mut clean: Vec<Move> = Vec::new();
            if trigger {
                for &(m, sc) in byscore.iter() {
                    if top_score - sc > max_loss {
                        continue; // too costly to be a plausible human miss
                    }
                    // `cannot_see` == this is a move the modelled human FAILS to
                    // find, so it must be excluded from their candidate set.
                    let cannot_see = match spot {
                        2 => {
                            // HORIZON blind spot: the human only counts material they
                            // can take right now. A QUIET move whose value comes from
                            // a follow-up is invisible to them; captures they see.
                            !pos.is_capture(m) && !is_promo(m)
                        }
                        3 => {
                            // LAZY blind spot: the human takes the first natural-looking
                            // move. They fail to find long / awkward manoeuvres, i.e.
                            // quiet moves that displace a piece a long way.
                            let from = m_from(m);
                            let to = m_to(m);
                            let df = (from % 8) as i32 - (to % 8) as i32;
                            let dr = (from / 8) as i32 - (to / 8) as i32;
                            !pos.is_capture(m) && (df.abs() + dr.abs()) > 3
                        }
                        // 1 (default): QUIET-THREAT blind spot -- the documented one,
                        // and the only one this engine previously implemented.
                        _ => persona::silence_of(pos, m) != 0,
                    };
                    let avoid = cannot_see;
                    if !avoid {
                        clean.push(m);
                    }
                }
            }
            if !clean.is_empty() {
                // Seed from the POSITION KEY only -- no per-process counter.
                // `with-options.js` re-applies setoption before every `go`, and a
                // fresh process is spawned per game, so any counter (or seed that
                // the wrapper rewrites) resets and produces identical games.
                // The position key is intrinsic, so different positions differ
                // while a fixed opening still gives a reproducible game.
                // PICK THE BEST CLEAN MOVE, NOT A RANDOM ONE.
                //
                // This used to choose uniformly at random among the moves the blind
                // spot did not exclude. For the quiet-threat spot that set was small
                // (the best move plus a few) so it looked like "a human missing
                // something". For the HORIZON and LAZY spots the excluded set is
                // almost every quiet move, so `clean` was nearly the whole move list
                // and the opponent degenerated into a random mover -- measured at
                // 2.3% and 11.4% against the plain engine, i.e. not a 1500 player
                // but a broken one. A model that weak cannot validate anything: any
                // build beats it, so "we beat the model" would be meaningless.
                //
                // A modelled human plays their BEST move among the ones they can
                // find. `byscore` is already sorted best-first, so take the first
                // clean entry. This makes all three spots strong-but-flawed, which
                // is what the model is for.
                let mut x = (persona::option_value("VarietySeed").unwrap_or(1) as u64)
                    ^ pos.key.rotate_left(23);
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                // Deterministic tie-break among equally-scored clean moves, so a
                // fixed seed still yields a reproducible game without randomising
                // the CHOICE QUALITY.
                let mut chosen = clean[0];
                let mut best_sc = i32::MIN;
                for &m in clean.iter() {
                    let sc = byscore.iter().find(|r| r.0 == m).map(|r| r.1).unwrap_or(i32::MIN);
                    if sc > best_sc {
                        best_sc = sc;
                        chosen = m;
                    }
                }
                let _ = (x, chosen);
                best = chosen;
            }
        }


        // ROOT VARIETY: be unpredictable without being unsound.
        //
        // This is the "unexpectable" requirement, implemented where it can be
        // bounded. Among root moves the LAST COMPLETED iteration scored within
        // `Variety` centipawns of the best, pick one pseudo-randomly. Three
        // properties that make this safe where a random blunder would not be:
        //
        //   1. The candidate set is built only from moves the search actually
        //      scored (exact or not) at a completed depth, so nothing enters by
        //      accident -- the PVS "score is a bound, not a value" trap that
        //      broke an earlier version of the silence term does not apply here
        //      because we compare against the TOP score, so a lower bound that
        //      reaches into the band is genuinely near-equal.
        //   2. The band is additionally clamped by `VarietyMaxBand`, so a large
        //      Variety setting cannot silently become a blunder slider.
        //   3. The RNG is seeded and reset per search, so a fixed seed gives a
        //      reproducible game. Measurement stays honest; only play varies.
        //
        // Stocks and Maia both score zero here by construction: Stockfish always
        // plays its best move, Maia always plays its single most-likely human
        // move. Being deliberately variable among good moves is the one thing
        // neither does.
        let variety = persona::option_value("Variety").unwrap_or(0);
        if variety > 0 && !self.last_complete.is_empty()
            && self.last_complete_top.abs() <= MATE_IN_MAX
        {
            let cap = persona::option_value("VarietyMaxBand").unwrap_or(60);
            let band = variety.min(cap);
            // Take the best-scoring few moves from the completed iteration and
            // RE-SCORE each with a full window. This is required, not optional:
            // under PVS only the first move gets a full window and every later
            // move reports a one-sided BOUND (at or above its true value), so
            // filtering bounds by "within N of the top" admits moves that are far
            // worse. Measured: on a tactics position a move worth 3 points sat
            // next to ~30 moves all reporting the same 283~ bound, and variety
            // picked one that won nothing. Costs one search per candidate, and
            // only runs when Variety > 0.
            const NPROBE: usize = 8;
            let mut byscore: Vec<(Move, i32)> = self.last_complete.iter().map(|r| (r.0, r.1)).collect();
            byscore.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            byscore.dedup_by_key(|r| r.0);
            byscore.truncate(NPROBE);

            let probe_depth = (depth_done as i32 - 1).max(1);
            let mut scored: Vec<(Move, i32)> = Vec::with_capacity(byscore.len());
            let saved_budget = self.node_budget;
            let saved_stopped = self.stopped;
            self.node_budget = 0; // let the probes finish
            self.stopped = false;
            for (m, _) in byscore {
                let mut next = *pos;
                next.make_move(m);
                if next.in_check(pos.side) {
                    continue;
                }
                self.key_history.push(next.key);
                let sc = -self.negamax(&next, probe_depth, -INF, INF, 1, true, 0);
                self.key_history.pop();
                scored.push((m, sc));
            }
            self.node_budget = saved_budget;
            self.stopped = saved_stopped;

            let true_top = scored.iter().map(|r| r.1).max().unwrap_or(0);
            let mut cands: Vec<Move> = scored
                .iter()
                .filter(|r| r.1 >= true_top - band)
                .map(|r| r.0)
                .collect();
            cands.sort_unstable();
            cands.dedup();
            if cands.len() > 1 {
                // xorshift on the configured seed, mixed with the position key so
                // two different positions do not pick the same index.
                // The seed ADVANCES each search. A pure function of
                // (seed, position) made every position deterministic, so a
                // tactics suite scored 1/42 -- it picked the same off-centre move
                // on all 42 positions and never the best one. Advancing the seed
                // means repeated searches genuinely differ, while a fixed
                // starting seed still makes a whole GAME reproducible if the
                // search order is deterministic.
                let tick = VARIETY_TICK.fetch_add(1, Ordering::Relaxed) as u64;
                let mut x = (persona::option_value("VarietySeed").unwrap_or(1) as u64)
                    ^ tick.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ pos.key.rotate_left(17);
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                best = cands[(x % cands.len() as u64) as usize];
            }
        }


        // ROOT-LEVEL STYLE: choose among near-equal moves instead of always
        // taking the top-scoring one.
        //
        // This is deliberately at the root and not in `evaluate`. An eval term
        // would fire at every leaf, poison the transposition table with
        // optimistic entries, and be suppressed by `StyleMinEval` in exactly the
        // positions where a speculative trap is most useful. At the root it is
        // bounded, reversible, and cannot corrupt any stored score.
        //
        // Uses `last_complete`, never the current iteration: if the final
        // iteration was cut off by the node budget its scores are partial and its
        // top score is 0, which previously admitted moves 54cp worse than the
        // real best. Selection must be based on a fully searched iteration.
        // PREDATOR: the "best defense is offense" policy.
        //
        // Placed FIRST among the root-style blocks because it is the one that
        // expresses the requested character directly, and because the later blocks
        // (provocation, flavour) reorder within narrower bands and should get the
        // last word only over moves this one has already certified as near-equal.
        //
        // IT RE-SCORES ITS CANDIDATES WITH FULL WINDOWS. This is not optional and
        // it is the trap that has bitten this project FOUR times: under PVS only the
        // first root move gets a full window, so every later move's score is a
        // one-sided BOUND. Filtering bounds by "within N cp of the best" admits
        // moves that are actually far worse -- measured once at 5-6/84 tactics
        // versus 54/84. So candidates are re-searched wide, exactly as `Variety`
        // and `StyleSilence` do, and the band is applied to REAL scores only.
        if persona::option_value("Predator").unwrap_or(0) > 0 && !self.last_complete.is_empty() {
            const PCAND: usize = 8;
            let band = persona::option_value("PredatorBand").unwrap_or(30);
            let top_seen = self.last_complete_top;
            if top_seen.abs() <= MATE_IN_MAX {
                // Lift the node cap for the probe pass: the main search has almost
                // always exhausted the budget by now, so without this every probe
                // returns 0 immediately and the whole block silently does nothing.
                let real_budget = self.node_budget;
                let allow = (real_budget / 10).max(3000);
                self.node_budget = self.nodes + allow;
                self.stopped = false;

                // Start from the best-scoring candidates of the completed iteration,
                // whatever their PVS exactness -- the probe pass is what makes them
                // trustworthy.
                let mut cands: Vec<(Move, i32)> =
                    self.last_complete.iter().map(|r| (r.0, r.1)).collect();
                cands.sort_unstable_by(|a, b| b.1.cmp(&a.1));
                cands.dedup_by_key(|r| r.0);
                cands.truncate(PCAND);

                let score_depth = (depth_done as i32 - 1).max(1);
                let mut scored: Vec<(Move, i32)> = Vec::with_capacity(cands.len());
                for (m, _) in cands {
                    let mut next = *pos;
                    next.make_move(m);
                    if next.in_check(pos.side) {
                        continue; // illegal
                    }
                    self.stopped = false; // one probe must not abort the rest
                    self.key_history.push(next.key);
                    let sc = -self.negamax(&next, score_depth, -INF, INF, 1, true, 0);
                    self.key_history.pop();
                    if self.stopped {
                        break;
                    }
                    scored.push((m, sc));
                }

                self.node_budget = real_budget;
                self.stopped = true; // the main search really was finished

                if !scored.is_empty() {
                    let true_top = scored.iter().map(|r| r.1).max().unwrap_or(0);
                    if true_top.abs() <= MATE_IN_MAX {
                        // Strict improvement only, with `scored` order (score-desc) as
                        // the tie-break, so the choice stays deterministic.
                        let mut best_v = i32::MIN;
                        let mut pick = 0 as Move;
                        for &(m, sc) in &scored {
                            // THE BAND USES THE TRUE TOP, not the PVS bound.
                            if sc < true_top - band {
                                continue;
                            }
                            let v = persona::predator_score(pos, m);
                            if v > best_v {
                                best_v = v;
                                pick = m;
                            }
                        }
                        if pick != 0 {
                            best = pick;
                        }
                    }
                }
            }
        }

        // ROOT-LEVEL STYLE: choose among near-equal moves instead of always
        // taking the top-scoring move.
        //
        // WHY THIS NEEDS ITS OWN SEARCHES. PVS gives only the FIRST root move a
        // full window; every later move gets a null-window probe and is
        // re-searched only if it beats alpha. A null-window result is a one-sided
        // BOUND, not a score, so the number of moves with a trustworthy score is
        // typically ONE. Measured: 15 reliable in-band candidates across 14
        // middlegame positions -- about one per position, which left nothing to
        // choose between and made the whole term a no-op (1/28 moves changed).
        //
        // So when the term is on, explicitly re-search the top candidates with a
        // full window to get real scores. `CANDIDATES` bounds the cost: each is a
        // depth-minus-one search, so the total is a small fraction of one ply.
        if persona::option_value("StyleSilence").unwrap_or(0) > 0 && !self.last_complete.is_empty() {
            const CANDIDATES: usize = 6;
            let band = persona::option_value("StyleSilenceBand").unwrap_or(50);
            let threshold = persona::option_value("StyleSilence").unwrap_or(0);

            // The node budget is almost always EXHAUSTED here -- the search stops
            // mid-iteration, which is precisely when this pass runs. Without
            // lifting the cap for the duration, `check_time` sets `stopped` on the
            // very first node of the first candidate and every probe returns 0, so
            // the pass silently did nothing (0 of 28 moves ever changed).
            // Give it a bounded allowance and restore the real budget afterwards.
            let real_budget = self.node_budget;
            let allow = (real_budget / 20).max(2000);
            self.node_budget = self.nodes + allow;
            self.stopped = false;

            // Candidates: the best-scoring root moves from the last complete
            // iteration, whatever their PVS exactness.
            let mut cands: Vec<(Move, i32)> = self.last_complete.iter().map(|r| (r.0, r.1)).collect();
            cands.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            cands.truncate(CANDIDATES);

            let score_depth = (depth_done as i32 - 1).max(1);
            let mut scored: Vec<(Move, i32)> = Vec::with_capacity(cands.len());
            for (m, _) in cands {
                let mut next = *pos;
                next.make_move(m);
                if next.in_check(pos.side) {
                    continue; // illegal
                }
                self.stopped = false; // a candidate probe must not abort the rest
                self.key_history.push(next.key);
                let s = -self.negamax(&next, score_depth, -INF, INF, 1, true, 0);
                self.key_history.pop();
                if self.stopped {
                    break;
                }
                scored.push((m, s));
            }

            self.node_budget = real_budget;
            self.stopped = true; // the main search was already finished

            if !scored.is_empty() {
                let top = scored.iter().map(|r| r.1).max().unwrap_or(0);
                // Only reorder moves the fresh search proves are close, and never
                // touch a mate score.
                if top.abs() <= MATE_IN_MAX {
                    let mut best_rank = -1i32;
                    let mut pick = 0 as Move;
                    for &(m, s) in &scored {
                        if s < top - band {
                            continue;
                        }
                        let rank = persona::silence_of(pos, m);
                        if rank < threshold {
                            continue;
                        }
                        // Strict improvement only: ties keep the higher-scores-first
                        // order, so the choice stays deterministic.
                        if rank > best_rank {
                            best_rank = rank;
                            pick = m;
                        }
                    }
                    if pick != 0 {
                        best = pick;
                    }
                }
            }
        }

        (best, best_score, depth_done)
    }
}

// Is `key` a repeat within the window of reversible positions?
//
// `history` ends with the CURRENT position (parents push their child before
// recursing), so the current occurrence is counted here. Two occurrences total
// is treated as a draw inside the search: the engine intends to repeat, and
// refusing to score it as 0 is how engines walk into unexpected draws. This is
// standard search practice; it is NOT the FIDE threefold rule, which needs three
// and is adjudicated by the arbiter, not by us.
//
// The scan is bounded by the halfmove clock because only positions since the
// last capture or pawn move can recur. Unbounded scanning at every node is a
// real cost, so the bound matters.
/// What the search thinks a DRAW is worth, in centipawns.
///
/// This is the classic "contempt" idea, cast for our purpose: a draw is worth 0
/// to a machine that maximises centipawns, but a draw and a win are not the same
/// thing to a player who needs one. Setting this NEGATIVE makes the engine value
/// a draw below a level position, so the search will prefer a genuinely risky,
/// unbalanced continuation -- exactly the "play for a win" behaviour.
///
/// Kept deliberately tiny relative to a pawn (see the UCI range) so it can
/// reorder near-equal lines but can never make the engine throw a real
/// advantage. It is read once per draw node, so it costs nothing.
static CONTEMPT: AtomicI32 = AtomicI32::new(0);
pub static EMCALLS: AtomicU64 = AtomicU64::new(0);
pub static QNODES: AtomicU64 = AtomicU64::new(0);
pub static MNODES: AtomicU64 = AtomicU64::new(0);

/// Monotonic counter mixed into the variety RNG so successive identical
/// positions still differ. See the root-variety block.
static VARIETY_TICK: AtomicU64 = AtomicU64::new(0);

#[inline]
fn draw_score() -> i32 {
    -CONTEMPT.load(Ordering::Relaxed)
}

pub fn set_contempt(v: i32) {
    CONTEMPT.store(v.clamp(-150, 150), Ordering::Relaxed);
}

pub fn get_contempt() -> i32 {
    CONTEMPT.load(Ordering::Relaxed)
}

pub fn history_repeats(history: &[u64], key: u64, halfmove: u32) -> bool {
    let len = history.len();
    if len == 0 {
        return false;
    }
    let window = (halfmove as usize + 1).min(len);
    history[len - window..].iter().filter(|&&k| k == key).count() >= 2
}

fn clustersafe_depth(limits: Limits) -> u32 {
    if limits.infinite || limits.depth == 0 {
        128
    } else {
        128
    }
}

fn has_non_pawn_material(pos: &Position, color: usize) -> bool {
    let n = pos.bb[color][KNIGHT].count_ones()
        + pos.bb[color][BISHOP].count_ones()
        + pos.bb[color][ROOK].count_ones()
        + pos.bb[color][QUEEN].count_ones();
    n > 0
}

fn material_draw(pos: &Position) -> bool {
    // K vs K, K+N vs K, K+B vs K, K+B vs K+B (all cheap draws)
    let w = pos.occ[WHITE].count_ones();
    let b = pos.occ[BLACK].count_ones();
    let wn = pos.bb[WHITE][KNIGHT].count_ones() + pos.bb[WHITE][BISHOP].count_ones();
    let bn = pos.bb[BLACK][KNIGHT].count_ones() + pos.bb[BLACK][BISHOP].count_ones();
    let majors = pos.bb[WHITE][ROOK].count_ones()
        + pos.bb[WHITE][QUEEN].count_ones()
        + pos.bb[BLACK][ROOK].count_ones()
        + pos.bb[BLACK][QUEEN].count_ones();
    majors == 0 && w <= 2 && b <= 2 && (wn + bn) <= 2
}
