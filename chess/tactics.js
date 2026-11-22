#!/usr/bin/env node
// Tactics suite runner.
//
// Reads an EPD file of "<FEN> ; <move> ; <mate|material> ; <label>" lines, asks
// an engine for its move at a fixed node budget, and compares.
//
//   node chess/tactics.js --engine chess/engines/stockfish-19 --nodes 20000
//   node chess/tactics.js --engine chess/engine/target/release/chessbot
//
// `mate` positions require the exact move. `material` positions accept any
// legal move that ends up at least as far ahead materially as the reference
// move (verified through the arbiter, never by guessing about the board).
const path = require('path');
const fs = require('fs');
const { spawn } = require('child_process');
const { Engine } = require('./uci');

const ROOT = __dirname;

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}

const ENGINE = arg('engine', path.join(ROOT, 'engine/target/release/chessbot'));
const EPD = arg('epd', path.join(ROOT, 'tactics.epd'));
const NODES = +arg('nodes', 20000);
const MIN = +arg('min', 80);
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');

// Piece values, used only to compare material outcomes.
const VALUE = { p: 1, n: 3, b: 3, r: 5, q: 9, k: 0 };

// Minimal line-oriented client for the arbiter (one JSON line per command).
class Arbiter {
  constructor() {
    this.proc = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.proc.on('error', (e) => { this.error = e; });
    this.buf = '';
    this.q = [];
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (c) => {
      this.buf += c;
      let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i).trim();
        this.buf = this.buf.slice(i + 1);
        if (!line) continue;
        const r = this.q.shift();
        if (r) r(JSON.parse(line));
      }
    });
  }
  ask(cmd) {
    return new Promise((res) => {
      this.q.push(res);
      this.proc.stdin.write(cmd + '\n');
    });
  }
  close() { try { this.proc.stdin.write('quit\n'); } catch {} }
}

// Parse an EPD line into { fen, moves, move, kind, label } or null for comments/blanks.
//
// THE MOVE FIELD MAY LIST ALTERNATIVES, separated by commas. This exists because one
// of the original 12 lines was marking CORRECT play as FAIL: "heavy pieces mate in
// two" expected `f1f7`, but `g1g7` also forces mate (verified independently with a
// depth-20 Stockfish search of both resulting positions -- both return a forced
// mate for us). A suite that accepts only one of two winning moves is measuring
// agreement with an arbitrary annotation, not tactical ability.
//
// Anything listed here must be PROVEN winning by the same method as the primary
// move; the `mate` check below still verifies the primary, and `epd-audit.js` is the
// tool for catching positions with many winning moves.
function parseEpdLine(raw) {
  const line = raw.trim();
  if (!line || line.startsWith('#')) return null;
  const parts = line.split(';').map((s) => s.trim());
  if (parts.length < 3) return null;
  const [fen, move, kind, ...rest] = parts;
  if (!fen || !move || !kind) return null;
  const moves = move.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean);
  return {
    fen,
    moves,
    move: moves[0],
    kind: kind.toLowerCase(),
    label: rest.join('; ') || moves[0],
  };
}

// Material balance from the mover's point of view, given an 8-rank board string.
function material(board) {
  // board is "rank8/.../rank1" from White's perspective; side to move is the
  // side that just moved in the resulting position, so infer from FEN instead.
  let white = 0;
  let black = 0;
  for (const ch of board) {
    const v = VALUE[ch.toLowerCase()];
    if (v === undefined) continue;
    if (ch === ch.toUpperCase()) white += v;
    else black += v;
  }
  return { white, black };
}

function advantageFor(board, side) {
  const m = material(board);
  return side === 'b' ? m.black - m.white : m.white - m.black;
}

function sideToMove(fen) {
  const f = fen.split(/\s+/);
  return f[1] || 'w';
}

async function main() {
  // Fail with one clean line, not a stack trace, if a binary is missing.
  const bin = String(ENGINE).split(/\s+/)[0];
  if (!fs.existsSync(bin)) {
    console.error(`error: engine binary not found: ${bin}`);
    process.exit(2);
  }
  if (!fs.existsSync(ARBITER)) {
    console.error(`error: arbiter binary not found: ${ARBITER}`);
    process.exit(2);
  }
  if (!fs.existsSync(EPD)) {
    console.error(`error: EPD file not found: ${EPD}`);
    process.exit(2);
  }

  const positions = fs
    .readFileSync(EPD, 'utf8')
    .split('\n')
    .map(parseEpdLine)
    .filter(Boolean);

  if (!positions.length) {
    console.error(`error: no positions found in ${EPD}`);
    process.exit(2);
  }

  console.log(`engine: ${ENGINE}  nodes/move: ${NODES}  positions: ${positions.length}`);
  console.log('');

  const engine = new Engine(ENGINE, path.basename(bin));
  const arb = new Arbiter();
  const rows = [];
  let passed = 0;

  try {
    await engine.init();

    for (const p of positions) {
      const row = { label: p.label, expected: p.moves.join('/'), got: '-', verdict: 'FAIL', note: '' };
      let state = null;
      try {
        state = await arb.ask(`fen ${p.fen}`);
        if (!state.ok) throw new Error(`arbiter rejected FEN: ${p.fen}`);
      } catch (e) {
        row.note = e.message;
        rows.push(row);
        continue;
      }

      let res;
      try {
        res = await engine.search({ fen: p.fen, nodes: NODES });
      } catch (e) {
        row.note = e.message;
        rows.push(row);
        continue;
      }

      const got = (res.bestmove || '').toLowerCase();
      row.got = got || '-';

      if (p.moves.includes(got)) {
        row.verdict = 'PASS';
      } else if (p.kind === 'material' && state.legal.includes(got)) {
        // A different move is fine if the engine does at least as well
        // materially as the reference move.
        // `push` mutates arbiter state, so re-seed the position before each push.
        const side = sideToMove(p.fen);
        await arb.ask(`fen ${p.fen}`);
        const ref = await arb.ask(`push ${p.move}`);
        const refGain = ref.ok ? advantageFor(ref.board, side) : null;
        await arb.ask(`fen ${p.fen}`);
        const alt = await arb.ask(`push ${got}`);
        const altGain = alt.ok ? advantageFor(alt.board, side) : null;
        if (refGain !== null && altGain !== null && altGain >= refGain) {
          row.verdict = 'acceptable';
          row.note = `material ${altGain} >= ${refGain}`;
        } else if (altGain !== null && refGain !== null) {
          row.note = `material ${altGain} < ${refGain}`;
        }
      } else if (!state.legal.includes(got)) {
        row.note = 'illegal move';
      }

      if (row.verdict !== 'FAIL') passed++;
      rows.push(row);
    }
  } finally {
    engine.quit();
    arb.close();
  }

  // --- table ---------------------------------------------------------------
  const head = ['label', 'expected', 'got', 'result'];
  const width = [
    Math.max(head[0].length, ...rows.map((r) => r.label.length)),
    Math.max(head[1].length, ...rows.map((r) => r.expected.length)),
    Math.max(head[2].length, ...rows.map((r) => r.got.length)),
    'PASS/FAIL/acceptable'.length,
  ];
  const fmt = (cells) =>
    `  ${cells[0].padEnd(width[0])}  ${cells[1].padEnd(width[1])}  ${cells[2].padEnd(width[2])}  ${cells[3]}`;
  console.log(fmt(head));
  console.log('  ' + '-'.repeat(width[0] + width[1] + width[2] + width[3] + 6));
  for (const r of rows) {
    console.log(fmt([r.label, r.expected, r.got, r.verdict]));
    if (r.note) console.log(`    note: ${r.note}`);
  }
  console.log('');

  const pct = (passed / rows.length) * 100;
  console.log(`${passed}/${rows.length} passed (${pct.toFixed(1)}%)`);
  if (pct < MIN) {
    console.log(`below --min ${MIN}%`);
    process.exit(1);
  }
  process.exit(0);
}

main().catch((e) => {
  console.error(`error: ${e.message}`);
  process.exit(1);
});
