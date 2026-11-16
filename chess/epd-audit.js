#!/usr/bin/env node
// Audit a tactics EPD for the two defects that have bitten this project twice:
//
//   1. AMBIGUOUS  - more than one legal move achieves the reference gain, so
//                   correct play is marked FAIL. This is the f1f7/g1g7 bug in
//                   the original tactics.epd, and an earlier generated suite had
//                   61 of 91 rows like this.
//   2. DECIDED    - the position is already won, so any move "passes" and the
//                   test measures nothing.
//
// Also checks every FEN parses and every reference move is legal, via the
// arbiter (never by guessing about the board).
//
//   node chess/epd-audit.js [--epd chess/tactics2.epd]
const path = require('path');
const fs = require('fs');
const { spawn } = require('child_process');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}
const EPD = arg('epd', path.join(ROOT, 'tactics2.epd'));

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

const VALUE = { p: 1, n: 3, b: 3, r: 5, q: 9, k: 0 };
function material(board, side) {
  let w = 0, b = 0;
  for (const ch of board) {
    const v = VALUE[ch.toLowerCase()];
    if (v === undefined) continue;
    if (ch === ch.toUpperCase()) w += v; else b += v;
  }
  return side === 'w' ? w - b : b - w;
}

(async () => {
  const rows = fs.readFileSync(EPD, 'utf8').split('\n')
    .map((l) => l.trim()).filter((l) => l && !l.startsWith('#'));
  const arb = new Arb();
  const problems = [];
  const seen = new Set();
  let valid = 0;

  for (const line of rows) {
    const parts = line.split(';').map((s) => s.trim());
    const [fen, move, kind, label] = parts;
    if (!fen || !move || !kind) { problems.push({ type: 'MALFORMED', line }); continue; }

    const key = fen.split(' ').slice(0, 4).join(' ');
    if (seen.has(key)) problems.push({ type: 'DUPLICATE', label });
    seen.add(key);

    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok) { problems.push({ type: 'BAD_FEN', fen }); continue; }
    if (!st.legal.includes(move)) { problems.push({ type: 'ILLEGAL_MOVE', move, label }); continue; }
    valid++;

    const side = fen.split(' ')[1];
    const before = material(st.board, side);
    if (kind === 'material' && Math.abs(before) > 2) {
      problems.push({ type: 'DECIDED', balance: before, label });
    }
    if (kind !== 'material') continue;

    // How many legal moves reach the same material gain?
    await arb.ask(`fen ${fen}`);
    const ref = await arb.ask(`push ${move}`);
    const refGain = ref.ok ? material(ref.board, side) - before : null;
    if (refGain === null) continue;
    let winners = 0;
    for (const c of st.legal) {
      await arb.ask(`fen ${fen}`);
      const a = await arb.ask(`push ${c}`);
      if (!a.ok) continue;
      if (material(a.board, side) - before >= refGain) winners++;
    }
    if (winners > 1) {
      problems.push({ type: 'AMBIGUOUS', winners, label });
    }
  }
  arb.close();

  const byType = {};
  for (const p of problems) byType[p.type] = (byType[p.type] || 0) + 1;

  console.log(JSON.stringify({
    epd: path.basename(EPD),
    rows: rows.length,
    valid,
    problems: problems.length,
    byType,
    detail: problems.slice(0, 20),
  }, null, 1));
  process.exit(problems.length ? 1 : 0);
})().catch((e) => { console.error(e.message); process.exit(1); });
