// Unit tests for the draw-detection and budget logic. These are the parts that
// are easy to get subtly wrong and hard to see by eye in a real game.
#[cfg(test)]
mod tests {
    use crate::board::Position;
    use crate::search::{Limits, Searcher};

    fn searcher() -> Searcher {
        let mut s = Searcher::new(8);
        s.silent = true;
        s
    }

    /// Contempt is a process-global (`AtomicI32`), and cargo runs tests on
    /// multiple threads in one process. Tests that read or write it must not
    /// interleave, so they take this lock. Poisoning is ignored: a panicking test
    /// already failed, and the value it restores matters more than the panic.
    fn contempt_lock() -> std::sync::MutexGuard<'static, ()> {
        use std::sync::{Mutex, OnceLock};
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    // The repetition rule, tested directly as a pure function. This is the
    // part that was wrong and it is not visible from the outside, so pin it.
    #[test]
    fn repetition_rule_counts_current_occurrence() {
        use crate::search::history_repeats;
        let a = 0xAAAAu64;
        let b = 0xBBBBu64;

        // history always ends with the current position
        // two occurrences of `a` (the last one is "current") -> draw
        assert!(history_repeats(&[a, b, a], a, 4), "2 occurrences must repeat");
        // one occurrence only -> not a draw
        assert!(!history_repeats(&[b, a], a, 4), "1 occurrence is not a repeat");
        // three occurrences -> still a draw
        assert!(history_repeats(&[a, b, a, b, a], a, 8), "3 occurrences repeat");
        // empty history is never a repeat
        assert!(!history_repeats(&[], a, 0), "empty history cannot repeat");
        // the window is bounded by the halfmove clock: if the only earlier
        // occurrence is older than the clock allows, it must be ignored
        // history len 4, halfmove 1 -> window 2 -> only the last 2 are scanned.
        assert!(
            !history_repeats(&[a, b, b, b], a, 1),
            "occurrence outside the reversible window must be ignored"
        );
    }

    // End-to-end: a position that already occurred twice used to be scored 0 by
    // the draw path, so the search cashed in the repetition. With contempt the
    // draw is worth `+CONTEMPT` to the side that is not worse, so the root score
    // is NON-ZERO and the engine prefers to keep playing.
    //
    // NOTE: this test previously asserted `score <= 10` ("a repetition is not an
    // advantage"). That encoded the old behaviour -- drawing == 0 cp. Contempt
    // deliberately breaks that equality, so the assertion is updated here. This
    // is the one place where changing an existing test is the intended outcome.
    #[test]
    fn repetition_against_game_history_score_is_not_a_win() {
        let _guard = contempt_lock();
        let pos = Position::startpos();
        let history = vec![pos.key, pos.key];
        let mut s = searcher();
        let (_mv, score, _d) = s.search_with_history(
            &pos,
            Limits {
                depth: 6,
                ..Default::default()
            },
            &history,
        );
        // Contempt replaced the 0: a drawn line is no longer free to take.
        assert_ne!(
            score, 0,
            "seeded repetition must no longer score an exact 0 (contempt)"
        );
        // It is still contempt, not a claimed advantage: material dominates.
        assert!(
            score < 100,
            "seeded repetition must not become a claimed win, got {score}"
        );
    }

    // The 50-move draw path must also return contempt instead of 0. Halfmove
    // >= 100 is checked at every node, so a search that can reach a fresh
    // (halfmove < 100) position must prefer it over the drawn one.
    #[test]
    fn draw_score_is_contempt_for_the_side_to_move() {
        use crate::search::{contempt, draw_score, CONTEMPT, CONTEMPT_VALUE};
        use std::sync::atomic::Ordering;
        let _guard = contempt_lock();
        // A calm, roughly equal position: the side to move is not worse, so the
        // draw is scored at +CONTEMPT.
        let pos = Position::from_fen("4k3/8/8/3q4/8/8/8/3QK3 w - - 0 1").expect("fen");
        let saved = CONTEMPT_VALUE.load(Ordering::Relaxed);
        crate::search::set_contempt(CONTEMPT);
        assert_eq!(draw_score(&pos), CONTEMPT, "draw must be worth contempt");
        // The sign is from the side to move: flipping side flips the caller, and
        // negamax negates, so the same +CONTEMPT is correct for both colours.
        let mut black = pos;
        black.side = crate::attacks::BLACK;
        assert_eq!(draw_score(&black), CONTEMPT);
        // Guard: when we are CLEARLY worse a draw is a save and must stay 0, so
        // contempt can never make the engine refuse a legitimate draw.
        let lost = Position::from_fen("4k3/8/8/3q4/8/8/8/4K3 w - - 0 1").expect("fen");
        assert!(
            draw_score(&lost) == 0 || crate::eval::evaluate(&lost) >= -50,
            "a hopeless position must not be given contempt"
        );
        // The `contempt` accessor must agree with the stored value, which is what
        // makes `setoption name Contempt` observable to the search.
        assert_eq!(contempt(), CONTEMPT);
        CONTEMPT_VALUE.store(saved, Ordering::Relaxed);
    }

    // The UCI `Contempt` option must actually change behaviour. Halfmove 99:
    // every quiet move hands the opponent a 50-move draw, so the drawn line is
    // the whole search. At contempt 0 the root score is the old 0; with contempt
    // the side that is not worse sees being forced into that draw as a LOSS of
    // `CONTEMPT` at the root (the child scores +CONTEMPT for the opponent).
    #[test]
    fn contempt_option_takes_effect_in_search() {
        use std::sync::atomic::Ordering;
        let _guard = contempt_lock();
        let pos = Position::from_fen("4k2q/8/8/8/8/8/8/3QK3 w - - 99 80").expect("fen");

        let search = || {
            let mut s = searcher();
            s.search(
                &pos,
                Limits {
                    depth: 6,
                    ..Default::default()
                },
            )
            .1
        };

        let saved = crate::search::CONTEMPT_VALUE.load(Ordering::Relaxed);
        crate::search::set_contempt(0);
        let flat = search();
        crate::search::set_contempt(300);
        let greedy = search();
        crate::search::CONTEMPT_VALUE.store(saved, Ordering::Relaxed);

        assert_eq!(flat, 0, "contempt 0 must restore the old draw == 0 score");
        assert_eq!(
            greedy, -300,
            "contempt must be reflected verbatim in a forced-draw score, got {greedy}"
        );
    }

    // Anti-simplification: with EQUAL material, a position with many pieces must
    // evaluate better for the side to move than a materially equal position with
    // few pieces. Both FENs are symmetric under 180-degree rotation, so the
    // piece-square, tempo and king terms cancel and only the anti-simplification
    // term differs.
    #[test]
    fn anti_simplification_prefers_keeping_pieces() {
        use crate::eval::evaluate;

        let rich = Position::from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1")
            .expect("fen");
        // Equal material, nothing but kings left: the maximal simplification.
        let bare = Position::from_fen("4k3/8/8/8/8/8/8/4K3 w - - 0 1").expect("fen");

        let rich_eval = evaluate(&rich);
        let bare_eval = evaluate(&bare);
        assert!(
            rich_eval > bare_eval,
            "many pieces must score better than few: {rich_eval} vs {bare_eval}"
        );

        // Same in black's turn, so the term is not white-specific.
        let mut rich_b = rich;
        rich_b.side = crate::attacks::BLACK;
        let mut bare_b = bare;
        bare_b.side = crate::attacks::BLACK;
        assert!(
            evaluate(&rich_b) > evaluate(&bare_b),
            "anti-simplification must be symmetric: {} vs {}",
            evaluate(&rich_b),
            evaluate(&bare_b)
        );

        // The term itself must stay small enough that material dominates it,
        // and must not reward the side that is behind on material.
        use crate::eval::anti_simplification;
        assert!(
            anti_simplification(&bare).abs() <= 30,
            "anti-simplification out of range: {}",
            anti_simplification(&bare)
        );
        let behind = Position::from_fen("4k3/8/8/8/8/8/8/2q1K3 w - - 0 1").expect("fen");
        assert_eq!(
            anti_simplification(&behind),
            0,
            "the side behind on material must not be paid to keep pieces"
        );
    }


    // Without that history the same search must NOT be a draw, proving the test
    // above is actually exercising the history and not passing vacuously.
    #[test]
    fn without_history_is_not_a_draw() {
        let pos = Position::startpos();
        let mut s = searcher();
        let (_mv, score, _d) = s.search(
            &pos,
            Limits {
                depth: 5,
                ..Default::default()
            },
        );
        assert_ne!(score, 0, "fresh startpos must not score as a draw");
    }

    // The node budget must bound the search. Before the fix this only bounded
    // between iterative-deepening iterations, so a small budget overshot badly.
    #[test]
    fn node_budget_is_respected() {
        for budget in [100u64, 1_000, 5_000] {
            let pos = Position::startpos();
            let mut s = searcher();
            s.search(
                &pos,
                Limits {
                    nodes: budget,
                    ..Default::default()
                },
            );
            assert!(
                s.nodes <= budget,
                "budget {budget} exceeded: searched {} nodes",
                s.nodes
            );
        }
    }

    // A depth-limited search must not be bounded by the node budget when no
    // budget was requested.
    #[test]
    fn no_budget_means_no_node_cap() {
        let pos = Position::startpos();
        let mut s = searcher();
        s.search(
            &pos,
            Limits {
                depth: 6,
                ..Default::default()
            },
        );
        assert!(s.nodes > 0, "search produced no nodes");
        assert!(s.nodes < 100_000, "unexpectedly expensive depth-6 search");
    }

    // Fifty-move rule: halfmove >= 100 is a draw regardless of material.
    #[test]
    fn fifty_move_rule_scores_zero() {
        let _guard = contempt_lock();
        // White is a queen up, but the halfmove clock is exhausted.
        let pos = Position::from_fen("7k/8/8/3Q4/8/8/6p1/6K1 w - - 100 80").expect("fen");
        let mut s = searcher();
        let (_mv, score, _d) = s.search(
            &pos,
            Limits {
                depth: 5,
                ..Default::default()
            },
        );
        assert_eq!(score, 0, "50-move rule must force a 0 score, got {score}");
    }

    // Zobrist keys must survive make/unmake. This is the invariant that made the
    // castling-occupancy bug visible; keep it pinned.
    #[test]
    fn key_survives_make_unmake() {
        let fens = [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        ];
        for fen in fens {
            let pos = Position::from_fen(fen).expect("fen");
            let mut list = crate::board::MoveList::default();
            pos.gen_legal(&mut list);
            for &m in list.as_slice() {
                let mut copy = pos;
                let undo = copy.make_move(m);
                assert_eq!(copy.key, copy.compute_key(), "key after {m:?} in {fen}");
                copy.unmake_move(m, undo);
                assert_eq!(copy.key, pos.key, "key restored after {m:?} in {fen}");
                assert_eq!(copy.fen(), pos.fen(), "fen restored after {m:?} in {fen}");
            }
        }
    }

    // SEE must get basic exchanges right. These are hand-verified cases.
    #[test]
    fn see_basic_exchanges() {
        use crate::see::see;

        // Free queen: white pawn can take an undefended queen -> +900.
        let pos = Position::from_fen("4k3/8/8/3q4/4P3/8/8/4K3 w - - 0 1").expect("fen");
        let m = crate::uci::parse_uci_move(&pos, "e4d5").expect("legal");
        assert_eq!(see(&pos, m), 900, "capturing an undefended queen wins 900");

        // Pawn takes pawn, recaptured by a pawn: net roughly even/slightly down.
        let pos2 = Position::from_fen("4k3/8/8/2p5/3P4/8/8/4K3 w - - 0 1").expect("fen");
        let m2 = crate::uci::parse_uci_move(&pos2, "d4c5").expect("legal");
        let v2 = see(&pos2, m2);
        assert!(v2 >= 0, "pawn takes pawn with no recapture should not lose, got {v2}");

        // Rook takes a defended pawn: rook (500) trades for pawn (100) -> loses.
        let pos3 = Position::from_fen("4k3/8/8/2p5/8/8/8/3RK3 w - - 0 1").expect("fen");
        let m3 = crate::uci::parse_uci_move(&pos3, "d1d8").expect("legal");
        // d8 is empty, so SEE should be 0 for a quiet move
        assert_eq!(see(&pos3, m3), 0, "quiet move has zero exchange value");

        // Queen takes a pawn defended by a pawn: 100 - 900 = -800.
        let pos4 = Position::from_fen("4k3/8/2p5/3p4/8/8/8/3QK3 w - - 0 1").expect("fen");
        let m4 = crate::uci::parse_uci_move(&pos4, "d1d5").expect("legal");
        assert!(see(&pos4, m4) < 0, "Qxp defended by a pawn must be negative, got {}", see(&pos4, m4));
    }

    // The mailbox is an O(1) cache used in move ordering. `make_move` updates it
    // incrementally but `unmake_move` rebuilds it via refresh(), so a desync is
    // possible. Verify it matches a full rebuild after every legal move.
    #[test]
    fn mailbox_matches_bitboards_after_every_move() {
        let fens = [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        ];
        for fen in fens {
            let pos = Position::from_fen(fen).expect("fen");
            let mut list = crate::board::MoveList::default();
            pos.gen_legal(&mut list);
            for &m in list.as_slice() {
                let mut copy = pos;
                copy.make_move(m);
                for sq in 0..64 {
                    let (c, p) = copy.piece_on_any(sq);
                    let expected = (0..2)
                        .flat_map(|cc| (0..6).map(move |pp| (cc, pp)))
                        .find(|&(cc, pp)| copy.bb[cc][pp] & (1u64 << sq) != 0);
                    match expected {
                        Some((ec, ep)) => {
                            assert_eq!((c, p), (ec, ep), "mailbox wrong at sq {sq} after {m:?} in {fen}");
                        }
                        None => assert_eq!(p, crate::board::NO_PIECE, "mailbox claims piece at {sq} after {m:?} in {fen}"),
                    }
                }
            }
        }
    }

    // Castling must move the rook in occupancy too, not just in the piece
    // bitboard. This was a real bug: `all` still thought the rook blocked h1.
    #[test]
    fn castling_updates_occupancy() {
        let pos = Position::from_fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1").expect("fen");
        let mut after = pos;
        // e1g1: king to g1, rook h1 -> f1
        let m = crate::uci::parse_uci_move(&pos, "e1g1").expect("castle legal");
        after.make_move(m);
        // The rook left h1 and arrived on f1, and `all` must agree, otherwise
        // slider attacks are computed against a phantom blocker on h1.
        assert_eq!(
            after.occ[crate::attacks::WHITE] & (1u64 << 7),
            0,
            "h1 must be empty in occupancy after O-O"
        );
        assert_ne!(
            after.occ[crate::attacks::WHITE] & (1u64 << 5),
            0,
            "rook must occupy f1 after O-O"
        );
        assert_eq!(
            after.all,
            after.occ[0] | after.occ[1],
            "`all` must equal the union of both colour occupancies"
        );
        // and the rook bitboard must agree with occupancy
        assert_ne!(after.bb[crate::attacks::WHITE][crate::board::ROOK] & (1u64 << 5), 0);
    }

    // ---- BUG-2: `bestmove (none)` at low node budgets ----

    /// Positions used to pin the low-budget contract. Includes kiwipete (the case
    /// in the report) and the start position (`go nodes 1` also returned `(none)`).
    fn legal_move_positions() -> Vec<(&'static str, &'static str)> {
        vec![
            ("startpos", "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"),
            ("kiwipete", "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"),
            ("queen endgame", "4k3/ppp2ppp/8/3q4/8/8/PPP2PPP/3QK3 w - - 0 1"),
            ("position 3", "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1"),
            ("position 4", "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1"),
        ]
    }

    /// A search must return a LEGAL move at every budget >= 1.
    ///
    /// Before the fix, `best` was assigned only after a completed iteration, so a
    /// budget exhausted during depth 1 left it 0 and the UCI layer printed
    /// `bestmove (none)` — a non-move. Measured: every budget up to 2000 nodes on
    /// kiwipete returned `(none)`.
    #[test]
    fn low_node_budgets_return_a_legal_move() {
        for (name, fen) in legal_move_positions() {
            let pos = Position::from_fen(fen).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut legal = crate::board::MoveList::default();
            pos.gen_legal(&mut legal);
            assert!(legal.len > 0, "{name}: test position must have legal moves");

            for budget in [1u64, 2, 5, 10, 50, 100, 500, 1000, 2000] {
                let mut s = searcher();
                let (mv, _score, _depth) = s.search(
                    &pos,
                    Limits { depth: 0, nodes: budget, movetime: 0, infinite: false },
                );
                assert_ne!(mv, 0, "{name}: budget {budget} returned no move");
                assert!(
                    legal.as_slice().contains(&mv),
                    "{name}: budget {budget} returned a move not in gen_legal",
                );
            }
        }
    }

    /// A genuinely terminal position is the ONE case where `(none)` is correct.
    /// Checkmate: black is mated and has no legal reply.
    #[test]
    fn a_mated_position_has_no_legal_moves() {
        // Fool's mate: white just played Qh4#, black is to move and mated.
        let pos = Position::from_fen("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3")
            .expect("fool's mate fen should parse");
        let mut legal = crate::board::MoveList::default();
        pos.gen_legal(&mut legal);
        assert_eq!(legal.len, 0, "the mated side must have no legal moves");
    }
}
