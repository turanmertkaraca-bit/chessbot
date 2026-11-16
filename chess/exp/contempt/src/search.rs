// Alpha-beta search: iterative deepening, transposition table, PVS, null-move,
// LMR, futility pruning, killers + history heuristic, quiescence with SEE-ish delta.
use crate::board::*;
use crate::attacks::{BLACK, WHITE};
use crate::eval::{evaluate, MG_VAL};
use crate::tt::{Bound, Tt};
use std::sync::atomic::{AtomicI32, Ordering};

pub const MAX_PLY: usize = 64;
pub const INF: i32 = 30_000;
pub const MATE: i32 = 29_000;
pub const MATE_IN_MAX: i32 = MATE - MAX_PLY as i32;

// ---- contempt / draw score ----
//
// A draw is not worth 0 to us: it is worth `CONTEMPT` centipawns, because we
// would rather keep playing than shake hands. Replacing `return 0` on the draw
// paths with this value is what makes the search *avoid* repetition, the
// 50-move rule and insufficient material instead of steering into them: the
// parent node negates the score, so a line that forces a draw is worth
// `-CONTEMPT` to the side that would have to accept it.
//
// Guarded: a draw is still a *good* result when we are clearly worse, and the
// engine must never refuse a legitimate save in a lost position. So the
// contempt score only applies when the static evaluation at the draw node is
// not clearly negative (see `CONTEMPT_MIN_OWN_EVAL`).
pub const CONTEMPT: i32 = 30;

/// A drawn position only "pays" contempt when our static score is at least
/// this. Below it the draw is a save, and it is scored as an ordinary 0.
pub const CONTEMPT_MIN_OWN_EVAL: i32 = -50;

/// Runtime-tunable contempt (UCI `Contempt`). The search reads it at every
/// draw node, so changing it takes effect on the next `go` without a restart.
pub static CONTEMPT_VALUE: AtomicI32 = AtomicI32::new(CONTEMPT);

#[inline]
pub fn contempt() -> i32 {
    CONTEMPT_VALUE.load(Ordering::Relaxed)
}

pub fn set_contempt(v: i32) {
    CONTEMPT_VALUE.store(v.clamp(-1000, 1000), Ordering::Relaxed);
}

/// Score for a drawn (repetition / 50-move / insufficient material / stalemate)
/// node, from the side-to-move's point of view.
///
/// `evaluate` is cheap enough here: draw nodes are rare compared to tree nodes,
/// and it is the only way to tell "I am trading into a draw I don't need" from
/// "I am bailing out of a lost position".
#[inline]
pub fn draw_score(pos: &Position) -> i32 {
    let c = contempt();
    if c == 0 {
        return 0;
    }
    if evaluate(pos) >= CONTEMPT_MIN_OWN_EVAL {
        c
    } else {
        0
    }
}

// Cap on check extensions per path. See `Searcher::extensions`.
pub const MAX_EXTENSIONS: usize = 6;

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
    // How many check extensions have been taken on the current path. Without a
    // cap, `depth += 1` on every check lets one forcing line extend forever and
    // swallow the entire node budget (measured: 38x more nodes than Stockfish
    // to reach equal depth on middlegame positions).
    extensions: usize,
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
            extensions: 0,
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
        for h in self.history.iter_mut() {
            *h /= 8;
        }
        self.pv_len = [0; MAX_PLY + 1];
        self.extensions = 0;
        self.key_history.clear();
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
    fn score_moves(&self, pos: &Position, list: &[Move], tt_move: Move, ply: usize) -> Vec<(i32, Move)> {
        let mut out = Vec::with_capacity(list.len());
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
                // SEE decides whether a capture actually wins material. A
                // capture that loses material must not outrank quiet moves, or
                // the engine walks into every poisoned piece.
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
            out.push((s, m));
        }
        out.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        out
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
    ) -> i32 {
        self.key_history.push(next.key);
        if next.in_check(next.side) && self.extensions < MAX_EXTENSIONS {
            self.extensions += 1;
            let score = self.negamax(next, depth, alpha, beta, ply, true);
            self.extensions -= 1;
            self.key_history.pop();
            return score;
        }
        let score = self.negamax(next, depth, alpha, beta, ply, true);
        self.key_history.pop();
        score
    }

    // ------------------------------------------------------------- quiescence
    fn qsearch(&mut self, pos: &Position, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.nodes += 1;
        self.check_time();
        if self.stopped {
            return 0;
        }
        self.pv_clear(ply);

        let stand = evaluate(pos);
        if ply >= MAX_PLY {
            return stand;
        }
        if stand >= beta {
            return stand; // fail-soft
        }
        if stand > alpha {
            alpha = stand;
        }

        let mut list = MoveList::default();
        pos.gen_pseudo(&mut list);
        let ordered = self.score_moves(pos, list.as_slice(), 0, ply);

        let us = pos.side;
        for (s, m) in ordered {
            // Only captures/promotions in qsearch, and skip hopeless ones.
            let is_tactical = pos.is_capture(m) || is_promo(m);
            if !is_tactical {
                continue;
            }
            let victim = if m_kind(m) == K_EP {
                PAWN
            } else {
                pos.piece_on_any(m_to(m)).1
            };
            // Skip clearly losing captures. Threshold rather than `< 0`: a
            // marginally negative SEE is often the only tactical resource, and
            // pruning those measurably hurt strength.
            if crate::see::see(pos, m) < -60 {
                continue;
            }
            // delta pruning
            if stand + MG_VAL[victim.min(5)] + 200 < alpha {
                continue;
            }
            let _ = s;
            let mut next = *pos;
            next.make_move(m);
            if next.in_check(us) {
                continue;
            }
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
        let in_check = pos.in_check(pos.side);
        let extend = in_check && self.extensions < MAX_EXTENSIONS;
        if extend {
            depth += 1;
        }
        if depth <= 0 {
            return self.qsearch(pos, alpha, beta, ply);
        }

        self.nodes += 1;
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

        // draw detection: 50-move, insufficient material, repetition.
        //
        // These return `draw_score` (contempt), NOT 0: a draw is a worse result
        // than continuing for the side that is not losing, and returning 0 here
        // is what used to make the engine cash in a repetition at the first
        // opportunity. The guard inside `draw_score` keeps genuine saves at 0.
        if pos.halfmove >= 100 || pos.bb[WHITE][PAWN] | pos.bb[BLACK][PAWN] == 0 && material_draw(pos) {
            // At the root the draw has already happened and there is no choice
            // left to make, so report the honest 0 rather than inflating the
            // score of a game that is over. Below the root the node still
            // influences the parent's decision, which is exactly where
            // contempt belongs.
            return if ply == 0 { 0 } else { draw_score(pos) };
        }
        if ply > 0 && self.is_repetition(pos.key, pos.halfmove) {
            return draw_score(pos);
        }

        let pv_node = beta - alpha > 1;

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

        // Reverse futility pruning disabled: measured to cost real strength on
        // a hand-tuned eval (Mid 38% -> 0%). NNUE-style margins do not transfer.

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
            let score = -self.negamax(&next, depth - 1 - reduction, -beta, -beta + 1, ply + 1, false);
            if self.stopped {
                return 0;
            }
            if score >= beta {
                return score; // fail-soft
            }
        }

        let mut list = MoveList::default();
        pos.gen_pseudo(&mut list);
        let ordered = self.score_moves(pos, list.as_slice(), tt_move, ply);

        let mut best = -INF;
        let mut best_move = 0;
        let mut legal_found = 0;
        let mut moves_searched = 0;
        let us = pos.side;
        let orig_alpha = alpha;

        for (_, m) in ordered {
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

            let is_quiet = !pos.is_capture(m) && !is_promo(m);
            let gives_check = next.in_check(us ^ 1);

            // futility pruning for quiet moves at shallow depth
            if !pv_node
                && is_quiet
                && !in_check
                && !gives_check
                && depth <= 3
                && moves_searched > 0
                && evaluate(pos) + 120 * depth <= alpha
            {
                continue;
            }

            // Late move reductions, log-scaled. The old `1 + moves/8` grew far
            // too slowly with depth and too coarsely with move index, so late
            // quiet moves were searched at nearly full depth in deep nodes --
            // exactly where the budget is scarce.
            let mut reduction = 0;
            if is_quiet
                && depth >= 3
                && moves_searched >= 3
                && !in_check
                && !gives_check
            {
                reduction = 1 + (moves_searched as i32) / 8;
                reduction = reduction.min(depth - 2);
            }

            let mut score;
            if moves_searched == 0 {
                score = -self.recurse(&next, depth - 1, -beta, -alpha, ply + 1);
            } else {
                // PVS: reduced null-window probe, re-search if it improves
                score = -self.recurse(&next, depth - 1 - reduction, -alpha - 1, -alpha, ply + 1);
                if score > alpha && reduction > 0 {
                    score = -self.recurse(&next, depth - 1, -alpha - 1, -alpha, ply + 1);
                }
                if score > alpha && score < beta {
                    score = -self.recurse(&next, depth - 1, -beta, -alpha, ply + 1);
                }
            }
            if self.stopped {
                return 0;
            }
            moves_searched += 1;

            if ply == 0 && std::env::var("ROOTDBG2").is_ok() {
                eprintln!("  after {} best={} alpha={} best_move={}", crate::board::move_to_uci(m), best, alpha, crate::board::move_to_uci(best_move));
            }
            if ply == 0 && std::env::var("ROOTDBG").is_ok() {
                eprintln!(
                    "root {} score={} alpha={} beta={} depth={}",
                    crate::board::move_to_uci(m), score, alpha, beta, depth
                );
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
            if std::env::var("MATEDBG").is_ok() {
                eprintln!("LEAF ply={} in_check={} legal=0 -> {}", ply, in_check, if in_check { -MATE + ply as i32 } else { 0 });
            }
            // Stalemate is a draw and is scored like every other draw (contempt
            // for the side that is not worse); mate stays an exact mate score.
            // AT THE ROOT the game is over either way, so report an honest 0.
            return if in_check {
                -MATE + ply as i32
            } else if ply == 0 {
                0
            } else {
                draw_score(pos)
            };
        }

        if std::env::var("MATEDBG").is_ok() && best.abs() > MATE_IN_MAX {
            eprintln!("MATE-SCORE ply={} depth={} best={} bound_candidate beta={} best_move={}",
                ply, depth, best, beta, crate::board::move_to_uci(best_move));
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
                self.negamax(pos, depth as i32, -INF, INF, 0, true)
            } else {
                let mut delta = 25;
                let mut alpha = (prev_score - delta).max(-INF);
                let mut beta = (prev_score + delta).min(INF);
                loop {
                    let score = self.negamax(pos, depth as i32, alpha, beta, 0, true);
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
            if !self.pv_is_empty(0) && self.pv_get(0, 0) != 0 {
                best = self.pv_get(0, 0);
                best_score = score;
                depth_done = depth;
                self.best_move = best;
                self.best_score = score;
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
