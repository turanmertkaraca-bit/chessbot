// Rule arbiter for engine matches. Line protocol on stdin, JSON on stdout.
//
//   startpos                          -> position reset
//   fen <FEN>                         -> set position from FEN
//   moves <uci> <uci> ...             -> set move list from startpos
//   push <uci>                        -> apply one move
//   perft <depth>                     -> node count (movegen sanity check)
//   quit
use std::io::{self, BufRead, Write};
use std::str::FromStr;

use shakmaty::fen::Fen;
use shakmaty::uci::UciMove;
use shakmaty::{CastlingMode, Chess, EnPassantMode, Position};

fn status(pos: &Chess) -> &'static str {
    if pos.is_checkmate() {
        "checkmate"
    } else if pos.is_stalemate() {
        "stalemate"
    } else if pos.is_insufficient_material() {
        "insufficient"
    } else if pos.is_game_over() {
        "game_over"
    } else if pos.is_check() {
        "check"
    } else {
        "ongoing"
    }
}

fn describe(pos: &Chess) -> String {
    let fen = Fen::from_position(pos, EnPassantMode::Legal);
    let legal: Vec<String> = pos
        .legal_moves()
        .into_iter()
        .map(|m| UciMove::from_standard(m).to_string())
        .collect();
    format!(
        "{{\"ok\":true,\"fen\":\"{}\",\"board\":\"{}\",\"side\":\"{}\",\"status\":\"{}\",\"legal\":[{}]}}",
        fen,
        pos.board().board_fen(),
        if pos.turn().is_white() { "white" } else { "black" },
        status(pos),
        legal
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn parse_uci(pos: &Chess, uci: &str) -> Option<shakmaty::Move> {
    UciMove::from_str(uci).ok()?.to_move(pos).ok()
}

fn perft(pos: &Chess, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let mut nodes = 0;
    for m in pos.legal_moves() {
        let mut next = pos.clone();
        next.play_unchecked(m);
        nodes += perft(&next, depth - 1);
    }
    nodes
}

fn main() {
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    let mut pos = Chess::default();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let cmd = parts.next().unwrap_or("");
        let resp = match cmd {
            "startpos" => {
                pos = Chess::default();
                describe(&pos)
            }
            "fen" => {
                let fen = line[4..].trim();
                match Fen::from_str(fen)
                    .ok()
                    .and_then(|f| f.into_position(CastlingMode::Standard).ok())
                {
                    Some(p) => {
                        pos = p;
                        describe(&pos)
                    }
                    None => "{\"ok\":false,\"error\":\"bad fen\"}".to_string(),
                }
            }
            "push" => {
                let uci = parts.next().unwrap_or("");
                match parse_uci(&pos, uci) {
                    Some(m) => {
                        pos.play_unchecked(m);
                        describe(&pos)
                    }
                    None => format!("{{\"ok\":false,\"error\":\"illegal move {uci}\"}}"),
                }
            }
            "moves" => {
                let mut p = Chess::default();
                let mut bad = None;
                for uci in parts {
                    match parse_uci(&p, uci) {
                        Some(m) => p.play_unchecked(m),
                        None => {
                            bad = Some(uci.to_string());
                            break;
                        }
                    }
                }
                match bad {
                    Some(b) => format!("{{\"ok\":false,\"error\":\"illegal move {b}\"}}"),
                    None => {
                        pos = p;
                        describe(&pos)
                    }
                }
            }
            "legal" => describe(&pos),
            "divide" => {
                let depth: u32 = parts.next().and_then(|d| d.parse().ok()).unwrap_or(1);
                let mut moves: Vec<String> = pos
                    .legal_moves()
                    .into_iter()
                    .map(|m| UciMove::from_standard(m).to_string())
                    .collect();
                moves.sort();
                let mut total = 0u64;
                let mut objs: Vec<String> = Vec::new();
                for uci in &moves {
                    let mut next = pos.clone();
                    let mv = UciMove::from_str(uci).unwrap().to_move(&pos).unwrap();
                    next.play_unchecked(mv);
                    let n = if depth <= 1 { 1 } else { perft(&next, depth - 1) };
                    total += n;
                    objs.push(format!("{{\"move\":\"{uci}\",\"nodes\":{n}}}"));
                }
                format!(
                    "{{\"ok\":true,\"total\":{total},\"divide\":[{}]}}",
                    objs.join(",")
                )
            }
            "perft" => {
                let depth: u32 = parts.next().and_then(|d| d.parse().ok()).unwrap_or(1);
                let t = std::time::Instant::now();
                let n = perft(&pos, depth);
                format!(
                    "{{\"ok\":true,\"perft\":{},\"depth\":{},\"ms\":{}}}",
                    n,
                    depth,
                    t.elapsed().as_millis()
                )
            }
            "quit" => break,
            _ => "{\"ok\":false,\"error\":\"unknown command\"}".to_string(),
        };
        writeln!(out, "{resp}").ok();
        out.flush().ok();
    }
}
