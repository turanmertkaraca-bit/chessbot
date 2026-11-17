#!/usr/bin/env node
// STABILITY TEST — does the engine's character survive more thinking?
//
// The claim under test: this engine has a playing SIGNATURE that stays constant as
// its search deepens, whereas Stockfish's profile drifts toward "whatever is best"
// and changes with node budget. If that holds, "stable character" is a real design
// property rather than an accident of being weak.
//
// SPEED: no arbiter subprocess (the board is parsed straight from the FEN and
// legality is the engine's problem), positions run in parallel across workers, and
// every budget is measured in one pass so the process is spawned once per worker.
// This is roughly 4x faster than chess/signature.js for the same work.
//
//   node chess/stability.js --budgets 5000,20000,50000,200000 --positions 14 --jobs 4
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');

const ROOT = __dirname;
const OURS = path.join(ROOT, 'engine/target/release/chessbot');
const SF = path.join(ROOT, 'engines/stockfish-19');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}

const BUDGETS = String(arg('budgets', '5000,20000,50000,200000'))
  .split(',').map((s) => +s.trim()).filter((n) => n > 0);
const POSITIONS = JSON.parse(fs.readFileSync(path.join(ROOT, 'positions.json'), 'utf8'));
const LIMIT = +arg('positions', 14);
const JOBS = +arg('jobs', 4);
const WHICH = arg('engine', 'ours'); // ours | sf
// `--engine` may be a bare binary path OR a wrapper command line (with-options.js
// needs to inject setoption values). The old code treated it only as a path, so
// testing an option silently measured the DEFAULT build -- every Flavour reading
// came back identical, which is what exposed it.
const ENGINE_RAW = process.argv.includes('--engine')
  ? arg('engine', 'ours')
  : (WHICH === 'sf' ? SF : OURS);
const ENGINE = ENGINE_RAW;

// ---- board parsing (no arbiter needed) -------------------------------------
function boardFromFen(fen) {
  return fen.split(' ')[0];
}

function pieceAt(board, sq) {
  const file = sq.charCodeAt(0) - 97;
  const rank = +sq[1];
  const rows = board.split('/');
  const row = rows[8 - rank];
  if (!row) return null;
  let idx = 0;
  for (const ch of row) {
    if (ch >= '1' && ch <= '8') { idx += +ch; continue; }
    if (idx === file) return ch;
    idx++;
  }
  return null;
}

// Classify a move. Kept deliberately identical in spirit to chess/signature.js so
// the two tools agree; the difference is only that this one avoids the arbiter.
function classify(board, move, side) {
  const from = move.slice(0, 2);
  const to = move.slice(2, 4);
  const promo = move.length > 4 ? move[4] : null;

  const pc = pieceAt(board, from);
  const piece = pc ? pc.toLowerCase() : '?';
  const fromRank = +from[1];
  const toFile = to.charCodeAt(0) - 97;
  const toRank = +to[1];
  const dr = (toRank - fromRank) * (side === 'white' ? 1 : -1);
  const isCapture = !!pieceAt(board, to);

  const tags = [];
  if (piece === 'p') tags.push(dr >= 2 ? 'pawn_double' : 'pawn_push');
  if (piece === 'n') tags.push('knight');
  if (piece === 'b') tags.push('bishop');
  if (piece === 'r') tags.push('rook');
  if (piece === 'q') tags.push('queen');
  if (piece === 'k') tags.push(toFile !== from.charCodeAt(0) - 97 ? 'king_step' : 'castle_or_king');
  if (isCapture) tags.push('capture');
  if (dr > 0) tags.push('advance');
  if (dr < 0) tags.push('retreat');
  if (promo) tags.push('promotion');
  tags.push(toFile <= 2 ? 'to_queenside' : toFile >= 5 ? 'to_kingside' : 'to_centre');
  const homeRank = side === 'white' ? 1 : 8;
  tags.push(fromRank === homeRank ? 'from_home_rank' : 'from_active');
  return tags;
}

// One worker: an engine plus a slice of positions.
async function worker(id, positions) {
  const eng = await new Engine(ENGINE, `w${id}`).init();
  const out = []; // { budget, tags[] }
  for (const [, fen] of positions) {
    const board = boardFromFen(fen);
    const side = fen.split(' ')[1] === 'b' ? 'black' : 'white';
    for (const nodes of BUDGETS) {
      // Clear the TT between budgets: a warm hash from a deeper search would let a
      // shallower budget "inherit" deeper choices, which is exactly the
      // contamination that could fake stability.
      eng.send('setoption name Clear Hash');
      eng.send('isready');
      try { await eng.readUntil((l) => l === 'readyok'); } catch { }
      let r;
      try { r = await eng.search({ fen, nodes }); } catch { continue; }
      if (!r || !r.bestmove || r.bestmove === '(none)') continue;
      out.push({ budget: nodes, tags: classify(board, r.bestmove, side) });
    }
  }
  eng.quit();
  return out;
}

(async () => {
  const t0 = Date.now();
  const subset = POSITIONS.slice(0, LIMIT);
  const chunks = Array.from({ length: JOBS }, () => []);
  subset.forEach((p, i) => chunks[i % JOBS].push(p));

  const results = await Promise.all(chunks.map((c, i) => (c.length ? worker(i, c) : [])));
  const all = results.flat();

  const byBudget = new Map();
  for (const { budget, tags } of all) {
    if (!byBudget.has(budget)) byBudget.set(budget, []);
    byBudget.get(budget).push(...tags);
  }

  // Percentages per budget per tag.
  const keys = ['bishop', 'knight', 'rook', 'queen', 'pawn_push', 'capture',
    'advance', 'retreat', 'king_step', 'to_queenside', 'to_kingside',
    'to_centre', 'from_home_rank'];
  const table = {};
  for (const nodes of BUDGETS) {
    const tags = byBudget.get(nodes) || [];
    const cnt = tags.length || 1;
    const row = {};
    for (const k of keys) {
      row[k] = +(((tags.filter((t) => t === k).length) / cnt) * 100).toFixed(1);
    }
    table[nodes] = row;
  }

  // Stability = spread (max - min) of each metric across budgets. A stable
  // signature has small spreads; Stockfish's is expected to show large ones.
  const stability = {};
  for (const k of keys) {
    const vals = BUDGETS.map((b) => table[b][k]);
    stability[k] = +(Math.max(...vals) - Math.min(...vals)).toFixed(1);
  }

  console.log(JSON.stringify({
    engine: String(ENGINE_RAW).includes('with-options') ? 'custom' : WHICH,
    budgets: BUDGETS,
    positions: subset.length,
    elapsedSec: +((Date.now() - t0) / 1000).toFixed(0),
    table,
    stabilitySpread: stability,
    meanSpread: +(Object.values(stability).reduce((a, b) => a + b, 0) / keys.length).toFixed(1),
  }, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
