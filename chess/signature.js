#!/usr/bin/env node
// STYLE SIGNATURE -- does the engine have a consistent CHARACTER?
//
// Agreement with Stockfish measures divergence, but divergence alone is cheap:
// a random mover would also agree with Stockfish rarely. What makes a bot
// interesting is a signature that shows up GAME AFTER GAME, position after
// position -- the same kinds of moves, the same preferences.
//
// This classifies every root move on several axes and reports the distribution.
// A distinctive bot has a skewed profile; a generic one is unremarkable.
//
//   node chess/signature.js [--nodes 5000] [--positions 28] [--set K=V]
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');
// `--engine <path or command>` so a configured build (options wrapped by
// engines/with-options.js) can be profiled. It used to be hard-coded, which made
// any A/B that assumed otherwise silently compare the default build to itself.
const ENGINE = arg('engine', path.join(ROOT, 'engine/target/release/chessbot'));

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}
function sets() {
  const out = [];
  const a = process.argv;
  for (let i = 0; i < a.length; i++) if (a[i] === '--set') out.push(a[i + 1]);
  return out;
}

const POSITIONS = JSON.parse(fs.readFileSync(path.join(ROOT, 'positions.json'), 'utf8'));

function sqFile(s) { return s.charCodeAt(0) - 97; }   // 0..7 = a..h
function sqRank(s) { return +s[1]; }                   // 1..8

function classify(fen, board, move, side) {
  const from = move.slice(0, 2);
  const to = move.slice(2, 4);
  const promo = move.length > 4 ? move[4] : null;

  // what piece is on `from`?
  const file = sqFile(from), rank = sqRank(from);
  const rows = board.split('/');
  const row = rows[8 - rank] || '';
  let idx = 0, piece = '?';
  for (const ch of row) {
    if (ch >= '1' && ch <= '8') { idx += +ch; continue; }
    if (idx === file) { piece = ch.toLowerCase(); break; }
    idx++;
  }

  const df = sqFile(to) - file;
  const dr = (sqRank(to) - rank) * (side === 'white' ? 1 : -1);

  const isCapture = (() => {
    const tf = sqFile(to), tr = sqRank(to);
    const trow = rows[8 - tr] || '';
    let i2 = 0;
    for (const ch of trow) {
      if (ch >= '1' && ch <= '8') { i2 += +ch; continue; }
      if (i2 === tf) return true;
      i2++;
    }
    return false;
  })();

  const tags = [];
  if (piece === 'p') tags.push(dr >= 2 ? 'pawn_double' : 'pawn_push');
  if (piece === 'n') tags.push('knight');
  if (piece === 'b') tags.push('bishop');
  if (piece === 'r') tags.push('rook');
  if (piece === 'q') tags.push('queen');
  if (piece === 'k') tags.push(df !== 0 ? 'king_step' : 'castle_or_king');
  if (isCapture) tags.push('capture');
  if (dr > 0) tags.push('advance');
  if (dr < 0) tags.push(piece === 'r' || piece === 'q' ? 'retreat_heavy' : 'retreat');
  if (promo) tags.push('promotion');

  // which half of the board the move lands on
  const tf = sqFile(to);
  tags.push(tf <= 2 ? 'to_queenside' : tf >= 5 ? 'to_kingside' : 'to_centre');

  // was the piece already developed? (rank/from-file heuristic, white-relative)
  const homeRank = side === 'white' ? 1 : 8;
  tags.push(rank === homeRank ? 'from_home_rank' : 'from_active');

  return { piece, tags, df, dr, isCapture };
}

class Arb {
  constructor() {
    this.p = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = ''; this.q = [];
    this.p.stdout.setEncoding('utf8');
    this.p.stdout.on('data', (c) => {
      this.buf += c; let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const l = this.buf.slice(0, i); this.buf = this.buf.slice(i + 1);
        const r = this.q.shift(); if (r) r(JSON.parse(l));
      }
    });
  }
  ask(cmd) { return new Promise((r) => { this.q.push(r); this.p.stdin.write(cmd + '\n'); }); }
  close() { try { this.p.stdin.write('quit\n'); } catch {} }
}

(async () => {
  const nodes = +arg('nodes', 5000);
  const limit = +arg('positions', 28);

  const eng = await new Engine(ENGINE, 'sig').init();
  for (const o of sets()) {
    if (!o) continue;
    const eq = o.indexOf('=');
    await eng.setOption(o.slice(0, eq), o.slice(eq + 1));
  }
  eng.send('isready');
  await eng.readUntil((l) => l === 'readyok');

  const arb = new Arb();
  const counts = {};
  let n = 0;
  const rows = [];

  for (const [label, fen] of POSITIONS.slice(0, limit)) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok || st.legal.length < 2) continue;
    const side = st.side === 'white' ? 'white' : 'black';
    const r = await eng.search({ fen, nodes });
    if (!r.bestmove || r.bestmove === '(none)') continue;
    if (!st.legal.includes(r.bestmove)) continue;

    const c = classify(fen, st.board, r.bestmove, side);
    n++;
    for (const t of c.tags) counts[t] = (counts[t] || 0) + 1;
    rows.push({ label, move: r.bestmove, piece: c.piece, tags: c.tags.join(',') });
  }

  eng.quit(); arb.close();

  const pct = {};
  for (const [k, v] of Object.entries(counts)) pct[k] = +((v / n) * 100).toFixed(0);

  console.log(JSON.stringify({
    positions: n,
    nodes,
    // percentages sum to >100 because a move carries several tags
    signature: Object.fromEntries(Object.entries(pct).sort((a, b) => b[1] - a[1])),
    sample: rows.slice(0, 6),
  }, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
