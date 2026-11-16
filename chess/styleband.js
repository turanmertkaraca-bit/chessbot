#!/usr/bin/env node
// Style metric v2 — measures style WITHIN the quality band, not against Stockfish.
//
// The v1 metric ("restriction vs Stockfish's move") was wrong: Stockfish restricts
// opponents maximally because it plays the best move, so any deviation scored
// negative. That measures deviation-from-optimal, not style.
//
// v2 asks the right question: among moves that are nearly as good, does the
// engine pick the more restrictive / more stabilising one?
//
// For each position:
//   1. Stockfish scores every legal move (top-K by quick search) -> quality band.
//   2. Keep moves within `band` centipawns of the best (default 40cp).
//   3. For each move in the band, compute opponent mobility after it.
//   4. styleRank = where our chosen move's restriction sits within the band,
//      0 = most restrictive available, 1 = least restrictive.
//      A random chooser scores ~0.5. Below 0.5 = genuinely restrictive.
//
//   node chess/styleband.js --engine <path> [--nodes 8000] [--band 40] [--set K=V ...]
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const SF = path.join(__dirname, 'engines/stockfish-19');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
function sets() {
  const out = [];
  const a = process.argv;
  for (let i = 0; i < a.length; i++) if (a[i] === '--set') out.push(a[i + 1]);
  return out;
}

const POSITIONS = (() => {
  const src = fs.readFileSync(path.join(__dirname, 'tune.js'), 'utf8');
  const block = src.match(/const POSITIONS = \[[\s\S]*?\n\];/)[0];
  return [...block.matchAll(/\['([^']+)', '([^']+)'\]/g)].map((m) => [m[1], m[2]]);
})();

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

const cp = (r) => (r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0);

// Score every legal move quickly with multi-PV-free repeated searches.
// Cheap because we only need relative ordering: a small node budget suffices.
async function bandOfMoves(sf, arb, fen, nodes) {
  const st = await arb.ask(`fen ${fen}`);
  const sign = st.side === 'white' ? 1 : -1;
  const scored = [];
  for (const mv of st.legal) {
    await arb.ask(`fen ${fen}`);
    const after = await arb.ask(`push ${mv}`);
    if (!after.ok) continue;
    const r = await sf.search({ fen: after.fen, nodes });
    // value of the position for the MOVER
    const val = cp(r) * sign * -1;
    scored.push({ move: mv, val, oppMob: after.legal.length });
  }
  scored.sort((a, b) => b.val - a.val);
  return scored;
}

(async () => {
  const enginePath = arg('engine', path.join(__dirname, 'engine/target/release/chessbot'));
  const nodes = +arg('nodes', 8000);
  const band = +arg('band', 40);
  const sfNodes = +arg('sfnodes', 40000);
  const limit = +arg('positions', POSITIONS.length);

  const eng = await new Engine(enginePath, 'cand').init();
  for (const o of sets()) {
    if (!o) continue;
    const eq = o.indexOf('=');
    await eng.setOption(o.slice(0, eq), o.slice(eq + 1));
  }
  eng.send('isready');
  await eng.readUntil((l) => l === 'readyok');

  const sf = await new Engine(SF, 'sf').init();
  const arb = new Arb();

  const ranks = [];
  let agreeBest = 0;
  let n = 0;

  for (const [label, fen] of POSITIONS.slice(0, limit)) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok) continue;

    const ours = await eng.search({ fen, nodes });
    if (!ours.bestmove || ours.bestmove === '(none)') continue;

    const scored = await bandOfMoves(sf, arb, fen, sfNodes);
    if (scored.length < 2) continue;

    const bestVal = scored[0].val;
    const inBand = scored.filter((s) => bestVal - s.val <= band);
    // rank moves by restriction (fewest opponent moves = most restrictive)
    const byRestriction = [...inBand].sort((a, b) => a.oppMob - b.oppMob);
    const idx = byRestriction.findIndex((s) => s.move === ours.bestmove);

    n++;
    if (ours.bestmove === scored[0].move) agreeBest++;
    if (idx >= 0 && byRestriction.length > 1) {
      ranks.push(idx / (byRestriction.length - 1));
    } else if (idx < 0) {
      // our move is outside the quality band entirely: that is a strength cost,
      // not a style signal, so record it separately
      ranks.push(NaN);
    }
  }

  eng.quit(); sf.quit(); arb.close();

  const valid = ranks.filter((r) => !Number.isNaN(r));
  const outside = ranks.length - valid.length;
  const mean = valid.reduce((a, b) => a + b, 0) / Math.max(1, valid.length);

  const out = {
    engine: enginePath,
    options: sets(),
    positions: n,
    styleRank: mean,           // 0 = most restrictive in band, 1 = least, 0.5 = random
    outsideBand: outside,      // how often we left the quality band
    bestMoveRate: agreeBest / Math.max(1, n),
    band,
  };
  console.log(JSON.stringify(out));
  setTimeout(() => process.exit(0), 200);
})().catch((e) => { console.error(e.message); process.exit(1); });
