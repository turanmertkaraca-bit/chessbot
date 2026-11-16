// UCI protocol front end.
use crate::board::{move_to_uci, Move, MoveList, Position};
use crate::search::{Limits, Searcher};
use crate::tt;
use std::io::{self, BufRead, Write};

pub fn main_loop() {
    let mut pos = Position::from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1")
        .expect("startpos");
    let mut game_keys: Vec<u64> = Vec::new();
    let mut searcher = Searcher::new(32);
    let stdin = io::stdin();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "uci" => {
                println!("id name Chessbot 0.1");
                println!("id author chess workbench");
                println!("option name Hash type spin default 32 min 1 max 4096");
                println!("option name Clear Hash type button");
                println!(
                    "option name Contempt type spin default {} min -150 max 150",
                    crate::search::get_contempt()
                );
                for (name, _, min, max) in crate::persona::OPTIONS {
                    let cur = crate::persona::option_value(name).unwrap_or(0);
                    println!(
                        "option name {name} type spin default {cur} min {min} max {max}"
                    );
                }
                println!("uciok");
            }
            "isready" => println!("readyok"),
            "ucinewgame" => {
                searcher.tt.clear();
                searcher.tt.new_generation();
                game_keys.clear();
                // The history table must be reset too. `ucinewgame` used to clear
                // only the TT, so the move-ordering history from the PREVIOUS game
                // survived into the next one -- a new game's search was biased by
                // move statistics from a different game with different opponents.
                // Measured on `kid-space`: repeating the same search in one
                // long-lived process gave d4d5, d4d5, f1d3, f1d3, i.e. the answer
                // changed purely as a function of accumulated state, while three
                // fresh processes each gave d4d5 every time.
                searcher.reset();
            }
            "setoption" => {
                // setoption name <name> value <value>
                if let Some(name_idx) = parts.iter().position(|&p| p == "name") {
                    let name: String = parts[name_idx + 1..]
                        .iter()
                        .take_while(|&&p| p != "value")
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if name == "Hash" {
                        if let Some(v) = parts.iter().position(|&p| p == "value") {
                            if let Ok(mb) = parts[v + 1].parse::<usize>() {
                                searcher = Searcher::new(mb);
                            }
                        }
                    } else if name == "Clear Hash" {
                        searcher.tt.clear();
                    } else if name == "Contempt" {
                        if let Some(v) = parts.iter().position(|&p| p == "value") {
                            if let Ok(n) = parts[v + 1].parse::<i32>() {
                                crate::search::set_contempt(n);
                            }
                        }
                    } else if crate::persona::option_value(&name).is_some() {
                        // Dispatch on "is this a known persona option", not on a
                        // name prefix. The old `name.starts_with("Style")` check
                        // meant any option not beginning with "Style" was accepted
                        // by `uci` (it was advertised) and then SILENTLY IGNORED by
                        // `setoption`. `Variety` was added that way and did nothing
                        // until this was fixed -- and it failed without an error,
                        // which is the worst possible failure mode for a tunable.
                        if let Some(v) = parts.iter().position(|&p| p == "value") {
                            if let Ok(n) = parts[v + 1].parse::<i32>() {
                                crate::persona::set_option(&name, n);
                            }
                        }
                    }
                }
            }
            "position" => {
                if let Ok((p, keys)) = parse_position(&parts) {
                    pos = p;
                    game_keys = keys;
                }
            }
            "go" => {
                let limits = parse_go(&parts);
                let mut s = searcher;
                let (mv, _score, _depth) = s.search_with_history(&pos, limits, &game_keys);
                searcher = s;
                // DEFENCE IN DEPTH: `(none)` only when the position is genuinely
                // terminal. The search seeds a legal move so `mv` should never be 0
                // for a playable position, but a UCI layer that can emit a non-move
                // is a forfeit waiting to happen — a GUI takes `(none)` as an
                // illegal move and ends the game on time. So re-check legality here
                // and fall back rather than trusting the search.
                let out = if mv != 0 {
                    move_to_uci(mv)
                } else {
                    let mut legal = MoveList::default();
                    pos.gen_legal(&mut legal);
                    if legal.len == 0 {
                        // Mate or stalemate: this is the correct, spec-blessed case.
                        "(none)".to_string()
                    } else {
                        move_to_uci(legal.moves[0])
                    }
                };
                println!("bestmove {}", out);
            }
            "d" => {
                println!("Fen: {}", pos.fen());
                println!("Key: {:016x}", pos.key);
            }
            "quit" => break,
            _ => {}
        }
        io::stdout().flush().ok();
    }
}

fn parse_position(parts: &[&str]) -> Result<(Position, Vec<u64>), String> {
    if parts.len() < 2 {
        return Err("position: missing args".into());
    }
    let mut idx = 1;
    let mut pos = if parts[idx] == "startpos" {
        idx += 1;
        Position::from_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1")?
    } else if parts[idx] == "fen" {
        idx += 1;
        let start = idx;
        while idx < parts.len() && parts[idx] != "moves" {
            idx += 1;
        }
        Position::from_fen(&parts[start..idx].join(" "))?
    } else {
        return Err("position: expected startpos or fen".into());
    };

    let mut keys = Vec::new();
    if idx < parts.len() && parts[idx] == "moves" {
        idx += 1;
        for uci in &parts[idx..] {
            keys.push(pos.key);
            let mv = parse_uci_move(&pos, uci)
                .ok_or_else(|| format!("illegal move {uci}"))?;
            pos.make_move(mv);
        }
    }
    Ok((pos, keys))
}

pub fn parse_uci_move(pos: &Position, s: &str) -> Option<Move> {
    if s.len() < 4 {
        return None;
    }
    let b = s.as_bytes();
    let from = ((b[0].wrapping_sub(b'a')) as usize) | (((b[1].wrapping_sub(b'1')) as usize) << 3);
    let to = ((b[2].wrapping_sub(b'a')) as usize) | (((b[3].wrapping_sub(b'1')) as usize) << 3);
    if from >= 64 || to >= 64 {
        return None;
    }
    let promo = if s.len() >= 5 {
        Some(match b[4] {
            b'n' => 1u16,
            b'b' => 2,
            b'r' => 3,
            b'q' => 4,
            _ => return None,
        })
    } else {
        None
    };

    let mut list = MoveList::default();
    pos.gen_legal(&mut list);
    for &m in list.as_slice() {
        use crate::board::{m_from, m_kind, m_to, is_promo, K_CASTLE};
        if m_from(m) != from || m_to(m) != to {
            continue;
        }
        let kind = m_kind(m);
        if let Some(p) = promo {
            if is_promo(m) && kind == p {
                return Some(m);
            }
            continue;
        }
        if is_promo(m) {
            continue;
        }
        // e1g1 in UCI means "king to g1"; castling is encoded the same way here,
        // but also accept the rook-target form some GUIs emit.
        let _ = K_CASTLE;
        return Some(m);
    }
    None
}

fn parse_go(parts: &[&str]) -> Limits {
    let mut limits = Limits::default();
    let mut i = 1;
    while i < parts.len() {
        match parts[i] {
            "depth" => {
                if let Some(v) = parts.get(i + 1).and_then(|s| s.parse().ok()) {
                    limits.depth = v;
                }
                i += 2;
            }
            "nodes" => {
                if let Some(v) = parts.get(i + 1).and_then(|s| s.parse().ok()) {
                    limits.nodes = v;
                }
                i += 2;
            }
            "movetime" => {
                if let Some(v) = parts.get(i + 1).and_then(|s| s.parse().ok()) {
                    limits.movetime = v;
                }
                i += 2;
            }
            "movestogo" => {
                i += 2;
            }
            "wtime" | "btime" | "winc" | "binc" => {
                i += 2;
            }
            "infinite" => {
                limits.infinite = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    // Default: fixed 100ms if nothing else was asked for, so `go` never hangs.
    if limits.depth == 0 && limits.nodes == 0 && limits.movetime == 0 && !limits.infinite {
        limits.movetime = 1000;
    }
    limits
}

#[allow(dead_code)]
fn unused(_: &tt::Tt) {}
