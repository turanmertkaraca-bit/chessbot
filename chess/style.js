#!/usr/bin/env node
// Style profiler: measure the observable "personality" of a UCI engine.
//
// The engine replays a set of games from `chess/openings.epd`, and every move is
// pushed through the Rust arbiter (chess/tools/arbiter) so that legality, check,
// mate, stalemate and draws are decided by the rules engine, never by the engine
// under test. Everything below is computed from the arbiter's `board`/`status`
// fields plus the UCI move string, so the numbers are objective and reproducible
// (same binary + same node budget + same openings => same numbers).
//
// WHY: "weird but strong" only means something if "weird" is a number. These
// metrics exist to show that a style layer (contempt, anti-simplification,
// queen-avoidance, sacrificial play) moved behaviour, while the strength
// guardrail (see chess/STYLE.md) shows it did not just make the engine worse.
//
// ---------------------------------------------------------------------------
// METRIC DEFINITIONS (all measured over "engine games" — one engine, one
// colour, one game; with --side both a game contains two engine games)
// ---------------------------------------------------------------------------
//
// ply            A ply is one move by one side. Ply numbers are counted from the
//                opening FEN, so ply 1 is the first move played from that
//                position. Openings in openings.epd are all < move 8, so ply
//                numbers are within a few plies of absolute game plies.
//
// piece values   p=1, n=3, b=3, r=5, q=9, k=0 (the usual 1/3/3/5/9 units).
//                Read off the arbiter's `board` field, never from a mailbox of
//                our own.
//
// capture        A move whose destination square holds an opponent piece, plus
//                en passant (a pawn moving diagonally to an empty square takes
//                the pawn beside it) and plus a capture-promotion. `captured`
//                is the value of the captured piece (0 for a quiet move).
//
// captures_per_game
//                Sum of engine captures / engine games. Both sides of the board
//                count when the engine plays both sides.
//
// mean_captured_value
//                Mean of `captured` over engine *capturing* moves only, in pawn
//                units. 1.0 would mean "only ever takes pawns"; ~3.0 means it
//                trades pieces; >5 means it is hunting rooks/queens.
//
// queen-trade tendency (queen_trade_tendency)
//                Share of engine games in which the total number of queens on
//                the board (Q + q) reaches 0 before ply 40 (QUEEN_TRADE_PLY).
//                Note this is stricter than "a queen came off": if one queen is
//                lost and the other survives, the queens did not trade, and
//                this metric stays 0. That is deliberate — an engine that
//                sacrifices its own queen without getting the other one back
//                registers as *not* trading.
//                queen_loss_rate is the looser companion: share of engine games
//                in which the queen count drops below 2 before ply 40 (some
//                queen left the board early, traded or not).
//
// castling_rate  Share of engine games in which the engine castled at least
//                once (king moving two files: e1g1/e1c1/e8g8/e8c8). Castling
//                moves are recognised from the UCI string and cross-checked
//                against the board. early_castle_rate is the share of engine
//                games where that castle happened before CASTLE_EARLY_PLY (30).
//                mean_castle_ply is the mean ply of the first engine castle.
//
// mean_game_length
//                Mean number of plies actually played per game, counting both
//                sides, capped by --maxplies. Games abandoned on an illegal
//                move or a missing bestmove are excluded from this mean (they
//                are reported separately in `endings`).
//
// check_rate     Checks delivered by the engine / engine moves. A move counts
//                as a check when the arbiter's status after `push` is "check".
//                "checkmate" is counted separately (see endings) and is NOT
//                folded into check_rate, so a mating engine does not inflate
//                its check rate.
//
// sacrifice_count
//                APPROXIMATION, defined on a two-ply window [engine move m, the
//                opponent's immediate reply r]:
//                  net = material the engine gained on m  (captures + promotion)
//                      - material the engine lost on r  (opponent's captures)
//                  m is a sacrifice when net <= -SAC_NET_MIN (2 units, i.e. the
//                  engine gave up at least a minor piece net over the window).
//                This is the operational reading of "material afterwards is
//                lower than before, and the opponent did not merely recapture":
//                an equal trade nets 0 and does not count, while handing over
//                more than you take does. Known limits, stated honestly:
//                  * it cannot tell a sound sacrifice from a blunder — both
//                    lose material. Read it together with the strength
//                    guardrail in STYLE.md, never on its own.
//                  * the engine's last move of a game has no reply, so it is
//                    excluded (incomplete window).
//                  * promotions are credited at full value, so an underpromotion
//                    near the horizon can look like a material loss.
//
// declined_offer_count
//                Companion signal for sacrifice *willingness* rather than
//                sacrifice *cost*: the engine moves a piece worth >= 3 to a
//                square where the opponent has a legal capture on that square,
//                and the opponent's immediate reply does not capture there. It
//                counts "offered a piece and it was not taken". It undercounts
//                offers made by moving a defender away (the hanging piece is
//                not the piece that moved); that is an accepted approximation.
//
// first_moves    Frequency distribution of the engine's first move in each
//                engine game (its reply to the opening FEN), as {move, count,
//                share}. With --side both the two colours are reported
//                separately as well, because White's and Black's first moves are
//                different decisions.
//
// determinism    Engines are deterministic at a fixed node budget, so replaying
//                the same (opening, colour) pair must reproduce the same game.
//                This is reported as `repeats` / `identical` as a check that the
//                harness itself did not introduce nondeterminism. If identical
//                < repeats, something outside the engine is varying (time-based
//                limits, hash, threads) and the numbers should not be trusted
//                across runs.
//
// Measurement constants (they describe the ruler, not the engine) are printed
// with the results and can be overridden on the command line.
//
// Usage:
//   node chess/style.js --engine chess/engines/stockfish-19 --games 2 \
//        --nodes 4000 --maxplies 60
//   node chess/style.js --engine ./chess/engine/target/release/chessbot \
//        --games 20 --nodes 8000 --set Contempt=20,QueenAvoid=50 --json
//
// Flags: --engine --games(4) --nodes(8000) --maxplies(120) --json
//        --depth --movetime   (override --nodes)
//        --openings --opponent --side both|white|black|alternate
//        --set Name=Value[,...]  UCI options set before play (style layer knobs)
//        --queen-ply(40) --castle-ply(30) --sac-min(2) --offer-min(3)
//        --timeout(120000)    per-move watchdog in ms
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const { Engine } = require('./uci');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const OPENINGS = path.join(__dirname, 'openings.epd');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
const flag = (name) => process.argv.includes(`--${name}`);

// --------------------------------------------------------------------------
// Board reading. The arbiter hands us a bare board field (rank 8 first); we
// index it a8=0 .. h8=7, a7=8 .. h1=63. Nothing here decides chess: it only
// reads pieces off a position the arbiter has already validated.
// --------------------------------------------------------------------------
const PIECE = /^[prnbqkPRNBQK]$/;
const VALUE = { p: 1, n: 3, b: 3, r: 5, q: 9, k: 0 };
const isWhite = (c) => PIECE.test(c) && c === c.toUpperCase();
const valueOf = (c) => (PIECE.test(c) ? VALUE[c.toLowerCase()] : 0);
const fileOf = (sq) => sq.charCodeAt(0) - 97;
const rankOf = (sq) => 8 - Number(sq[1]);
const squareIdx = (sq) => rankOf(sq) * 8 + fileOf(sq);

function parseBoard(boardStr) {
  const cells = new Array(64).fill('.');
  let i = 0;
  for (const ch of String(boardStr)) {
    if (ch === '/') continue;
    if (ch >= '1' && ch <= '8') { i += Number(ch); continue; }
    cells[i++] = ch;
  }
  return cells;
}

const countQueens = (cells) => cells.reduce((n, c) => n + (c === 'q' || c === 'Q' ? 1 : 0), 0);

// What does this move take, and what does it net the mover? En passant and
// capture-promotions are handled; the promo gain is `piece - 1` (a pawn became
// something better).
function moveMaterial(cells, uci) {
  if (!/^[a-h][1-8][a-h][1-8][qrbn]?$/.test(uci)) return { captured: 0, gain: 0 };
  const fromSq = uci.slice(0, 2);
  const toSq = uci.slice(2, 4);
  const piece = cells[squareIdx(fromSq)];
  if (!PIECE.test(piece)) return { captured: 0, gain: 0 };

  let captured = 0;
  const target = cells[squareIdx(toSq)];
  if (PIECE.test(target) && isWhite(target) !== isWhite(piece)) captured = valueOf(target);
  else if ((piece === 'p' || piece === 'P') && fileOf(fromSq) !== fileOf(toSq)) {
    // Diagonal pawn move to an empty square: en passant.
    const ep = cells[squareIdx(toSq[0] + fromSq[1])];
    if (PIECE.test(ep) && isWhite(ep) !== isWhite(piece)) captured = valueOf(ep);
  }

  let gain = captured;
  if (uci.length === 5) gain += valueOf(uci[4]) - 1;
  return { captured, gain };
}

const isCastle = (cells, uci) => {
  const piece = cells[squareIdx(uci.slice(0, 2))];
  return (piece === 'K' || piece === 'k') && Math.abs(fileOf(uci.slice(0, 2)) - fileOf(uci.slice(2, 4))) === 2;
};

// --------------------------------------------------------------------------
// Arbiter client (same pattern as chess/match.js): one JSON line per command.
// --------------------------------------------------------------------------
class Arbiter {
  constructor() {
    if (!fs.existsSync(ARBITER)) {
      throw new Error(`arbiter missing: ${ARBITER}\n  build it with: cargo build --release --manifest-path chess/tools/arbiter/Cargo.toml`);
    }
    this.proc = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = '';
    this.queue = [];
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (chunk) => {
      this.buf += chunk;
      let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i).trim();
        this.buf = this.buf.slice(i + 1);
        if (!line) continue;
        const resolve = this.queue.shift();
        if (resolve) resolve(JSON.parse(line));
      }
    });
  }
  ask(cmd) {
    return new Promise((resolve) => {
      this.queue.push(resolve);
      this.proc.stdin.write(cmd + '\n');
    });
  }
  gameOver(status) {
    return status === 'checkmate' || status === 'stalemate' || status === 'insufficient' || status === 'game_over';
  }
  close() { try { this.proc.stdin.write('quit\n'); } catch {} }
}

function readOpenings(file) {
  return fs
    .readFileSync(file, 'utf8')
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith('#'))
    .filter((l) => l.split(/\s+/).length >= 4);
}

// --------------------------------------------------------------------------
// Engine plumbing. The engine under test (chess/engine/target/release/chessbot)
// may be mid-rebuild when this runs, so every failure mode must produce a clear
// message instead of a hang: missing binary, crash before uciok, per-move hang.
// --------------------------------------------------------------------------
function withTimeout(promise, ms, message) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(message)), ms);
  });
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

async function openEngine(cmd, name, timeoutMs) {
  const bin = String(cmd).split(/\s+/)[0];
  if (!bin.includes('/') && !bin.includes('\\') && bin !== process.execPath) {
    // Bare command name; let spawn try it.
  } else if (!fs.existsSync(bin)) {
    throw new Error(
      `engine not found: ${bin}\n` +
        `  if this is chess/engine/target/release/chessbot it may be mid-rebuild;` +
        `\n  try --engine chess/engines/stockfish-19 to check the harness.`
    );
  }
  const e = new Engine(cmd, name);
  e.death = new Promise((_, reject) => {
    e.proc.once('error', (err) => reject(new Error(`${name}: cannot start "${cmd}": ${err.message}`)));
    e.proc.once('exit', (code, sig) =>
      reject(new Error(`${name}: engine exited before completing UCI handshake (code ${code}${sig ? `, ${sig}` : ''})`))
    );
  });
  e.death.catch(() => {}); // handled via the race below
  await withTimeout(Promise.race([e.init(), e.death]), timeoutMs, `${name}: no uciok within ${timeoutMs}ms (engine hung or crashed)`);
  return e;
}

async function searchEngine(e, fen, limit, timeoutMs) {
  const run = e.search({ fen, ...limit });
  const res = await withTimeout(Promise.race([run, e.death]), timeoutMs, `${e.name}: move timeout after ${timeoutMs}ms (${fen})`);
  if (!res.bestmove) throw new Error(`${e.name}: no bestmove returned (${fen})`);
  return res;
}

// --------------------------------------------------------------------------
// One game. Returns a record of every observable style event.
// --------------------------------------------------------------------------
async function playGame({ engine, opponent, fen, engineSide, limit, maxPlies, arb, timeoutMs, meas }) {
  let st = await arb.ask(`fen ${fen}`);
  if (!st.ok) return { opening: fen, engineSide, error: `arbiter rejected opening: ${st.error || fen}` };

  const rec = {
    opening: fen,
    engineSide,
    plies: 0,
    enginePlies: { white: 0, black: 0 },
    captures: [], // values of pieces the engine captured
    checks: 0, // checks delivered by the engine
    castlePly: null, // first engine castle, in plies from the opening
    queenTradePly: null, // first ply after which no queens remain
    queenLossPly: null, // first ply after which fewer than 2 queens remain
    sacrifices: 0,
    declinedOffers: 0,
    firstMove: null,
    firstMoveBySide: { white: null, black: null },
    moves: [], // full UCI move list, for the determinism check
    status: st.status,
    illegal: false,
    error: null,
  };

  let cells = parseBoard(st.board);
  let queenCount = countQueens(cells);
  let pending = null; // engine move awaiting the opponent's reply
  let ply = 0;

  while (!arb.gameOver(st.status) && ply < maxPlies) {
    const side = st.side; // 'white' | 'black'
    const isEngine = engineSide === 'both' || engineSide === side;
    const mover = isEngine ? engine : opponent;

    const res = await searchEngine(mover, st.fen, limit, timeoutMs);
    const uci = res.bestmove;
    const { captured, gain } = moveMaterial(cells, uci);
    const castle = isCastle(cells, uci);

    const next = await arb.ask(`push ${uci}`);
    if (!next.ok) {
      rec.illegal = true;
      rec.status = 'illegal';
      rec.error = `${uci} by ${isEngine ? 'engine' : 'opponent'}: ${next.error}`;
      rec.moves.push(uci);
      break;
    }
    ply++;
    rec.moves.push(uci);
    const after = parseBoard(next.board);

    // Half of the two-ply sacrifice window: the opponent's reply closes the
    // window opened by the engine's previous move.
    if (pending) {
      if (pending.isEngine) {
        const net = pending.gain - gain; // engine gain on its move minus loss on the reply
        if (net <= -meas.sacMin) rec.sacrifices++;
        if (pending.offered && uci.slice(2, 4) !== pending.offerSquare) rec.declinedOffers++;
      }
      pending = null;
    }

    if (isEngine) {
      rec.enginePlies[side]++;
      if (captured > 0) rec.captures.push(captured);
      if (next.status === 'check') rec.checks++;
      if (castle && rec.castlePly === null) rec.castlePly = ply;
      if (rec.firstMove === null) rec.firstMove = uci;
      if (rec.firstMoveBySide[side] === null) rec.firstMoveBySide[side] = uci;

      // Did the engine just leave a minor-or-better piece capturable on the
      // square it moved to? Legality of that capture comes from the arbiter.
      const destSq = uci.slice(2, 4);
      const movedValue = valueOf(cells[squareIdx(uci.slice(0, 2))]);
      const offered =
        movedValue >= meas.offerMin &&
        (next.legal || []).some((u) => u.slice(2, 4) === destSq && moveMaterial(after, u).captured >= meas.offerMin);
      pending = { isEngine: true, gain, offered, offerSquare: destSq };
    } else {
      pending = { isEngine: false };
    }

    const q = countQueens(after);
    if (rec.queenTradePly === null && q === 0) rec.queenTradePly = ply;
    if (rec.queenLossPly === null && q < queenCount) rec.queenLossPly = ply;
    queenCount = q;

    cells = after;
    st = next;
    rec.plies = ply;
    rec.status = st.status;
  }

  if (rec.plies === 0 && !rec.error && !rec.illegal) rec.error = 'no moves played';
  return rec;
}

// --------------------------------------------------------------------------
// Aggregation. Denominator rule: "engine game" = one game in which the engine
// played one colour and made at least one move.
// --------------------------------------------------------------------------
const mean = (xs) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null);
const share = (n, d) => (d > 0 ? n / d : 0);
const r2 = (x) => (x == null ? null : Math.round(x * 100) / 100);
const r3 = (x) => (x == null ? null : Math.round(x * 1000) / 1000);

function summarize(games, meas) {
  const played = games.filter((g) => !g.error);
  const gamesFor = (g) => (g.engineSide === 'both' ? ['white', 'black'] : [g.engineSide]);

  let engineGames = 0;
  let engineMoves = 0;
  let captures = 0;
  let checks = 0;
  let castled = 0;
  let earlyCastled = 0;
  let castlePlies = [];
  let queenLosses = 0;
  let sacrifices = 0;
  let declined = 0;
  let queenTradedBefore = 0;

  const firstAll = new Map();
  const firstBySide = { white: new Map(), black: new Map() };
  const bump = (map, key) => map.set(key, (map.get(key) || 0) + 1);

  for (const g of played) {
    const sides = gamesFor(g).filter((s) => g.enginePlies[s] > 0);
    const moves = sides.reduce((n, s) => n + g.enginePlies[s], 0);
    engineGames += sides.length;
    engineMoves += moves;
    captures += g.captures.length;
    checks += g.checks;

    const nSides = Math.max(1, sides.length);
    // Per-engine-game splits of per-game counters.
    for (let k = 0; k < nSides; k++) {
      if (g.castlePly !== null) {
        castled++;
        if (g.castlePly < meas.castlePly) earlyCastled++;
        castlePlies.push(g.castlePly);
      }
      if (g.queenTradePly !== null && g.queenTradePly < meas.queenPly) queenTradedBefore++;
      if (g.queenLossPly !== null && g.queenLossPly < meas.queenPly) queenLosses++;
      sacrifices += g.sacrifices / nSides;
      declined += g.declinedOffers / nSides;
    }
    // Attribute each first move to the colour that actually played it. With
    // --side both a single game yields two engine games, and using one field
    // for both would report white's move as black's.
    if (g.firstMove) bump(firstAll, g.firstMove);
    for (const s of sides) {
      const mv = g.firstMoveBySide ? g.firstMoveBySide[s] : null;
      if (mv) bump(firstBySide[s], mv);
    }
  }

  const dist = (map) => {
    const total = [...map.values()].reduce((a, b) => a + b, 0);
    return [...map.entries()]
      .map(([move, count]) => ({ move, count, share: r3(share(count, total)) }))
      .sort((a, b) => b.count - a.count || a.move.localeCompare(b.move));
  };

  const endings = {};
  for (const g of games) {
    const k = g.error ? (g.illegal ? 'illegal_move' : g.error === 'no moves played' ? 'no_moves' : 'void') : g.status;
    endings[k] = (endings[k] || 0) + 1;
  }

  const lengths = played.filter((g) => !g.illegal && !g.error).map((g) => g.plies);
  const allCaptures = played.flatMap((g) => g.captures);

  return {
    games: games.length,
    engine_games: engineGames,
    engine_moves: engineMoves,
    captures_per_game: r2(share(captures, engineGames)),
    capture_rate: r3(share(captures, engineMoves)),
    mean_captured_value: r2(mean(allCaptures)),
    queen_trade_tendency: r3(share(queenTradedBefore, engineGames)),
    queen_loss_rate: r3(share(queenLosses, engineGames)),
    castling_rate: r3(share(castled, engineGames)),
    early_castle_rate: r3(share(earlyCastled, engineGames)),
    mean_castle_ply: r2(mean(castlePlies)),
    mean_game_length: r2(mean(lengths)),
    check_rate: r3(share(checks, engineMoves)),
    checks_per_game: r2(share(checks, engineGames)),
    sacrifice_count: Math.round(sacrifices),
    sacrifices_per_game: r2(share(sacrifices, engineGames)),
    declined_offer_count: Math.round(declined),
    declined_offers_per_game: r2(share(declined, engineGames)),
    first_moves: dist(firstAll),
    first_moves_by_side: { white: dist(firstBySide.white), black: dist(firstBySide.black) },
    endings,
    measurement: {
      queen_trade_ply: meas.queenPly,
      early_castle_ply: meas.castlePly,
      sacrifice_net_min: meas.sacMin,
      offer_min_piece: meas.offerMin,
    },
  };
}

// --------------------------------------------------------------------------
// Output
// --------------------------------------------------------------------------
function printReport({ engine, limit, maxPlies, openingFile, sideOpt, m, determinism, replays }, out) {
  const rows = [
    ['captures per game', m.captures_per_game, 'engine captures / engine game'],
    ['mean captured value', m.mean_captured_value, 'pawn units per capture'],
    ['queen-trade tendency', m.queen_trade_tendency, `share, both queens off before ply ${m.measurement.queen_trade_ply}`],
    ['queen-loss rate', m.queen_loss_rate, `share, a queen off before ply ${m.measurement.queen_trade_ply}`],
    ['castling rate', m.castling_rate, 'share of engine games with >=1 castle'],
    ['early castle rate', m.early_castle_rate, `share castled before ply ${m.measurement.early_castle_ply}`],
    ['mean castle ply', m.mean_castle_ply, 'plies from opening'],
    ['mean game length', m.mean_game_length, 'plies, both sides'],
    ['check rate', m.check_rate, 'engine checks / engine move'],
    ['checks per game', m.checks_per_game, 'engine checks / engine game'],
    ['sacrifice count', m.sacrifice_count, `net give-away >= ${m.measurement.sacrifice_net_min} over 2-ply window`],
    ['sacrifices per game', m.sacrifices_per_game, 'sacrifice count / engine game'],
    ['declined offers', m.declined_offer_count, `minor+ left capturable, not taken (min ${m.measurement.offer_min_piece})`],
    ['engine moves', m.engine_moves, `over ${m.engine_games} engine games in ${m.games} games`],
  ];
  out(`style profile — ${engine}`);
  out(`limit: ${JSON.stringify(limit)} · maxplies ${maxPlies} · engine side ${sideOpt} · openings ${path.relative(process.cwd(), openingFile)}`);
  out('');
  out('  ' + 'metric'.padEnd(22) + 'value'.padStart(8) + '   definition');
  out('  ' + '-'.repeat(78));
  for (const [name, value, def] of rows) {
    out('  ' + name.padEnd(22) + String(value == null ? 'n/a' : value).padStart(8) + '   ' + def);
  }
  out('');
  out('  first-move distribution (engine\'s first move per engine game)');
  if (m.first_moves.length === 0) out('    (none recorded)');
  for (const { move, count, share: s } of m.first_moves) {
    out(`    ${move.padEnd(6)} ${String(count).padStart(3)}  ${(s * 100).toFixed(1).padStart(5)}%`);
  }
  if (m.first_moves_by_side.white.length && m.first_moves_by_side.black.length) {
    const fmt = (d) => d.map((x) => `${x.move} ${(x.share * 100).toFixed(0)}%`).join(', ') || '—';
    out(`    as white: ${fmt(m.first_moves_by_side.white)}`);
    out(`    as black: ${fmt(m.first_moves_by_side.black)}`);
  }
  out('');
  out(`  endings: ${Object.entries(m.endings).map(([k, v]) => `${k}=${v}`).join(', ') || 'none'}`);
  out(`  determinism: ${determinism.identical}/${replays} replayed (opening, colour) pairs reproduced identical moves` +
    (replays > 0 && determinism.identical < replays ? '  <-- NONDETERMINISM: do not compare runs' : ''));
  out('');
  out('  Sacrifice counts are an approximation: blunders and sacrifices look alike.');
  out('  Never read style without the strength guardrail (see chess/STYLE.md).');
}

// --------------------------------------------------------------------------
// Main
// --------------------------------------------------------------------------
(async () => {
  const opts = {
    engine: arg('engine', path.join(__dirname, 'engine/target/release/chessbot')),
    opponent: arg('opponent', null),
    games: Math.max(1, +arg('games', 4)),
    nodes: +arg('nodes', 8000),
    depth: +arg('depth', 0),
    movetime: +arg('movetime', 0),
    maxplies: +arg('maxplies', 120),
    openingFile: arg('openings', OPENINGS),
    json: flag('json'),
    timeout: +arg('timeout', 120000),
  };
  const setOpts = String(arg('set', ''))
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean)
    .map((kv) => {
      const i = kv.indexOf('=');
      if (i < 0) throw new Error(`--set expects Name=Value, got "${kv}"`);
      return [kv.slice(0, i).trim(), kv.slice(i + 1).trim()];
    });

  const meas = {
    queenPly: +arg('queen-ply', 40),
    castlePly: +arg('castle-ply', 30),
    sacMin: +arg('sac-min', 2),
    offerMin: +arg('offer-min', 3),
  };

  if (opts.opponent && !arg('side')) opts.side = 'alternate';
  else opts.side = arg('side', 'both');
  if (!['both', 'white', 'black', 'alternate'].includes(opts.side)) throw new Error(`bad --side "${opts.side}"`);
  if (opts.side === 'both' && opts.opponent) throw new Error('--side both cannot be combined with --opponent');

  // Exactly one search limit reaches the engine; --depth/--movetime win over --nodes.
  const limit = opts.depth ? { depth: opts.depth } : opts.movetime ? { movetime: opts.movetime } : { nodes: opts.nodes || 8000 };

  const openings = readOpenings(opts.openingFile);
  if (openings.length === 0) throw new Error(`no usable openings in ${opts.openingFile}`);

  const log = opts.json ? (s) => process.stderr.write(s + '\n') : (s) => console.log(s);

  const arb = new Arbiter();
  const engine = await openEngine(opts.engine, 'E', opts.timeout);
  const opponent = opts.opponent ? await openEngine(opts.opponent, 'O', opts.timeout) : engine;

  for (const [name, value] of setOpts) {
    await engine.setOption(name, value);
    engine.send('isready');
    await engine.readUntil((l) => l === 'readyok', opts.timeout);
  }

  const sideFor = (g) =>
    opts.side === 'both' ? 'both' : opts.side === 'alternate' ? (g % 2 === 0 ? 'white' : 'black') : opts.side;

  const games = [];
  const seen = new Map();
  const determinism = { identical: 0, different: 0 };
  let replays = 0;

  try {
    for (let g = 0; g < opts.games; g++) {
      const fen = openings[g % openings.length];
      const engineSide = sideFor(g);
      log(`game ${g + 1}/${opts.games}: opening #${(g % openings.length) + 1} engine=${engineSide} …`);
      const rec = await playGame({
        engine,
        opponent,
        fen,
        engineSide,
        limit,
        maxPlies: opts.maxplies,
        arb,
        timeoutMs: opts.timeout,
        meas,
      });
      games.push(rec);

      const key = `${fen}|${engineSide}`;
      const sig = rec.moves.join(' ');
      if (seen.has(key)) {
        replays++;
        if (seen.get(key) === sig) determinism.identical++;
        else determinism.different++;
      } else seen.set(key, sig);

      const tag = rec.error ? `ERROR ${rec.error}` : `${rec.status}`;
      log(`  -> ${rec.plies} plies, ${rec.enginePlies.white + rec.enginePlies.black} engine moves, ${tag}`);
      if (rec.illegal) log(`  !! illegal move, game abandoned: ${rec.error}`);
    }
  } finally {
    engine.quit();
    if (opponent !== engine) opponent.quit();
    arb.close();
  }

  const m = summarize(games, meas);

  if (opts.json) {
    console.log(JSON.stringify({ engine: opts.engine, limit, maxplies: opts.maxplies, side: opts.side, openings: opts.openingFile,
      options: Object.fromEntries(setOpts), determinism: { ...determinism, replays }, metrics: m, games }, null, 2));
  } else {
    printReport({ engine: opts.engine, limit, maxPlies: opts.maxplies, openingFile: opts.openingFile, sideOpt: opts.side,
      m, determinism, replays }, log);
  }

  const illegal = games.filter((g) => g.illegal).length;
  if (illegal > 0 && !opts.json) console.log(`\nwarning: ${illegal} game(s) abandoned on an illegal move — engine bug, fix before profiling`);

  // Leave nothing behind: engine processes hold tens/hundreds of MB.
  setTimeout(() => process.exit(0), 400);
})().catch((err) => {
  console.error(`style: ${err.message}`);
  process.exit(1);
});
