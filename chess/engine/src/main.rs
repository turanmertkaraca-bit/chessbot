mod attacks;
mod board;
mod eval;
mod perft;
mod persona;
mod search;
mod see;
mod tt;
#[cfg(test)]
mod tests;
mod uci;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "selfcheck" {
        // Rebuild the position from its FEN after every make_move and compare
        // perft. Any difference means make_move corrupts state.
        let pos = board::Position::from_fen(&args[2]).expect("fen");
        let depth: u32 = args.get(3).and_then(|d| d.parse().ok()).unwrap_or(2);
        let mut list = board::MoveList::default();
        pos.gen_legal(&mut list);
        let mut moves: Vec<_> = list.as_slice().to_vec();
        moves.sort_by_key(|&m| board::move_to_uci(m));
        let mut a_total = 0u64;
        let mut b_total = 0u64;
        for m in moves {
            let mut next = pos;
            next.make_move(m);
            let via_make = next.perft(depth - 1);
            let rebuilt = board::Position::from_fen(&next.fen()).expect("rebuilt fen");
            let via_fen = rebuilt.perft(depth - 1);
            if via_make != via_fen {
                println!(
                    "MISMATCH {} make={} fen={}  fen={}",
                    board::move_to_uci(m),
                    via_make,
                    via_fen,
                    next.fen()
                );
            }
            a_total += via_make;
            b_total += via_fen;
        }
        println!("totals: make={a_total} fen={b_total}");
        return;
    }
    if args.len() > 1 && args[1] == "perft" {
        let ok = perft::run();
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.len() > 2 && args[1] == "divide" {
        // divide <fen> <depth>: per-move subtree counts, for diffing against a
        // reference implementation.
        let pos = board::Position::from_fen(&args[2]).expect("fen");
        let depth: u32 = args.get(3).and_then(|d| d.parse().ok()).unwrap_or(1);
        let mut list = board::MoveList::default();
        pos.gen_legal(&mut list);
        let mut moves: Vec<_> = list.as_slice().to_vec();
        moves.sort_by_key(|&m| board::move_to_uci(m));
        let mut total = 0u64;
        for m in moves {
            let mut next = pos;
            next.make_move(m);
            let n = if depth <= 1 { 1 } else { next.perft(depth - 1) };
            total += n;
            if std::env::var("DIVIDE_DEBUG").is_ok() {
                eprintln!("{} -> {} perft{} = {}", board::move_to_uci(m), next.fen(), depth - 1, n);
            }
            println!("{} {}", board::move_to_uci(m), n);
        }
        println!("total {total}");
        return;
    }
    if args.len() > 2 && args[1] == "eminfo" {
        use std::sync::atomic::Ordering;
        let pos = board::Position::from_fen(&args[2]).expect("fen");
        let nodes: u64 = args.get(3).and_then(|d| d.parse().ok()).unwrap_or(5000);
        persona::set_option("OpponentModel", 1);
        let mut s = search::Searcher::new(32);
        s.silent = true;
        let (_mv, sc, d) = s.search(&pos, search::Limits { nodes, ..Default::default() });
        println!("nodes={} model_returns={} depth={} score={}", s.nodes, search::EMCALLS.load(Ordering::Relaxed), d, sc);
        return;
    }
    if args.len() > 2 && args[1] == "eval" {
        let pos = board::Position::from_fen(&args[2]).expect("fen");
        println!("{}", eval::evaluate(&pos));
        return;
    }
    if args.len() > 1 && args[1] == "bench" {
        bench();
        return;
    }
    uci::main_loop();
}

fn bench() {
    let positions: &[(&str, &str)] = &[
        (
            "startpos",
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        ),
        (
            "italian",
            "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4",
        ),
        (
            "kiwipete",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        ),
    ];
    let mut total_nodes = 0u64;
    for (name, fen) in positions {
        let pos = board::Position::from_fen(fen).expect("fen");
        let mut s = search::Searcher::new(32);
        s.silent = true;
        let t = std::time::Instant::now();
        let (mv, score, depth) = s.search(
            &pos,
            search::Limits {
                depth: 12,
                ..Default::default()
            },
        );
        let ms = t.elapsed().as_millis();
        total_nodes += s.nodes;
        println!(
            "{:<10} depth {:>2} score {:>6} nodes {:>9} {}ms bestmove {}",
            name,
            depth,
            score,
            s.nodes,
            ms,
            board::move_to_uci(mv)
        );
    }
    println!("total nodes: {total_nodes}");
}
