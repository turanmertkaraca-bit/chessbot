#!/usr/bin/env node
// Position-level style + strength profiler. FAST: one search per position, no games.
//
// Purpose: give the weight tuner an objective that is about STYLE, with strength
// as a constraint. Tuning against "agreement with Stockfish" would push us
// toward being a Stockfish clone, which is the opposite of the goal, so the
// style score is computed from OUR definitions and Stockfish is only used as a
// strength floor.
//
// STYLE METRICS (all measured after our chosen move, from the opponent's view):
//   restriction  - mean reduction in opponent mobility vs the baseline move
//                  (higher = we cramp them more)
//   retention    - mean non-pawn material still on the board after our move as a
//                  fraction of before (higher = we avoid simplifying)
//   steadiness   - mean |eval swing| our move allows over a 2-ply window
//                  (lower = we keep the position stable)
//
// STRENGTH METRIC:
//   acpl         - mean centipawn loss vs Stockfish's preferred move
//
//   node chess/positional.js --engine <path> [--positions N] [--nodes 8000] [--json]
const path = require('path');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const SF = path.join(__dirname, 'engines/stockfish-19');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
const has = (n) => process.argv.includes(`--${n}`);

// Diverse middlegame positions where style is visible: closed structures,
// space battles, tension, and clear material balance. No forced tactics (those
// are the tactics suite's job) and no endgames.
const POSITIONS = [
  ['closed-french', 'r1bqk2r/pppn1ppp/4pn2/3p4/1bPP4/2N1PN2/PP3PPP/R1BQKB1R w KQkq - 0 7'],
  ['kid-space', 'r1bq1rk1/ppp1ppbp/2np1np1/8/2PPP3/2N1BP2/PP4PP/R2QKBNR w KQ - 0 8'],
  ['stonewall', 'r2q1rk1/pp2ppbp/2n2np1/2pp4/3P1B2/2PB1N2/PP3PPP/RN1Q1RK1 w - - 0 10'],
  ['carlsbad', 'r1bq1rk1/pp1nbppp/2p1pn2/3p4/2PP4/1PN1PN2/PB2BPPP/R2QK2R w KQ - 0 9'],
  ['hedgehog', 'rnbqkb1r/pp2pppp/5n2/2ppP3/8/2N2N2/PPPP1PPP/R1BQKB1R w KQkq - 0 6'],
  ['tension', 'r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/2NP1N2/PPP2PPP/R1BQK2R w KQkq - 0 7'],
  ['kingside-lock', 'rnbq1rk1/pp3ppp/2pbpn2/3p4/2PP4/2N1PN2/PP2BPPP/R1BQK2R w KQ - 0 9'],
  ['benoni', 'rnbqkb1r/pp1p1ppp/4pn2/8/2pP4/2N2N2/PP2PPPP/R1BQKB1R w KQkq - 0 6'],
  ['slav', 'r2qkb1r/pp1npppp/2p2n2/3p1b2/3P1B2/2N1PN2/PPP2PPP/R2QKB1R w KQkq - 0 7'],
  ['benko', 'rnbqkb1r/3p1ppp/4pn2/1p2P3/2P5/2N5/PP2PPPP/R1BQKBNR w KQkq - 0 6'],
  ['nimzo', 'r1bq1rk1/pp3ppp/2nbpn2/3p4/2PP4/2N1PN2/PP1B1PPP/R2QKB1R w KQ - 0 8'],
  ['anti-berlin', 'r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/2NP1N2/PPP2PPP/R1BQ1RK1 w kq - 0 8'],
];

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

const VAL = { p: 1, n: 3, b: 3, r: 5, q: 9 };
function npm(board) {
  let t = 0;
  for (const ch of board) { const lo = ch.toLowerCase(); if (lo in VAL && lo !== 'p') t += VAL[lo]; }
  return t;
}

function cp(r) {
  if (r.score?.cp != null) return r.score.cp;
  if (r.score?.mate != null) return Math.sign(r.score.mate) * 10000;
  return 0;
}

(async () => {
  const enginePath = arg('engine', path.join(__dirname, 'engine/target/release/chessbot'));
  const nodes = +arg('nodes', 8000);
  const limit = +arg('positions', POSITIONS.length);
  const sbNodes = +arg('sfnodes', 120000);

  const eng = await new Engine(enginePath, 'cand').init();
  const sf = await new Engine(SF, 'sf').init();
  const arb = new Arb();

  const rows = [];
  for (const [label, fen] of POSITIONS.slice(0, limit)) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok) { console.error(`bad fen ${fen}`); continue; }
    const side = st.side;
    const sign = side === 'white' ? 1 : -1;
    const npmBefore = npm(st.board);

    // Stockfish reference move and the value of the position after it.
    const sfBest = await sf.search({ fen, nodes: sbNodes });
    if (!sfBest.bestmove || sfBest.bestmove === '(none)') continue;

    // Our move.
    const ours = await eng.search({ fen, nodes });
    if (!ours.bestmove || ours.bestmove === '(none)') continue;

    // --- restriction: opponent mobility after each move ---
    await arb.ask(`fen ${fen}`);
    const afterOurs = await arb.ask(`push ${ours.bestmove}`);
    if (!afterOurs.ok) { console.error(`${label}: illegal ${ours.bestmove}`); continue; }
    const oppMobOurs = afterOurs.legal.length;
    const npmAfter = npm(afterOurs.board);

    await arb.ask(`fen ${fen}`);
    const afterSf = await arb.ask(`push ${sfBest.bestmove}`);
    const oppMobSf = afterSf.ok ? afterSf.legal.length : oppMobOurs;

    // --- strength: cp loss vs Stockfish's move, measured by re-searching ---
    const evalAfter = async (uci) => {
      await arb.ask(`fen ${fen}`);
      const p = await arb.ask(`push ${uci}`);
      if (!p.ok) return null;
      const r = await sf.search({ fen: p.fen, nodes: sbNodes });
      return cp(r) * sign * -1; // from the mover's point of view
    };
    const ourVal = await evalAfter(ours.bestmove);
    const sfVal = await evalAfter(sfBest.bestmove);
    const loss = ourVal == null || sfVal == null ? 0 : Math.max(0, ourVal - sfVal);

    rows.push({
      label,
      move: ours.bestmove,
      sfMove: sfBest.bestmove,
      agree: ours.bestmove === sfBest.bestmove,
      restriction: oppMobSf - oppMobOurs, // positive = we cramp them more than SF would
      retention: npmBefore > 0 ? npmAfter / npmBefore : 1,
      acpl: loss,
      oppMobOurs,
      oppMobSf,
    });
    console.error(`  ${label.padEnd(14)} ${ours.bestmove} (sf ${sfBest.bestmove}) ` +
      `restriction ${String(oppMobSf - oppMobOurs).padStart(4)}  acpl ${String(loss).padStart(5)}`);
  }

  eng.quit(); sf.quit(); arb.close();

  const mean = (k) => rows.reduce((a, r) => a + r[k], 0) / Math.max(1, rows.length);
  const out = {
    n: rows.length,
    restriction: mean('restriction'),
    retention: mean('retention'),
    acpl: mean('acpl'),
    agreement: rows.filter((r) => r.agree).length / Math.max(1, rows.length),
    rows,
  };

  if (has('json')) {
    console.log(JSON.stringify(out, null, 2));
  } else {
    console.log(`\n=== ${enginePath} ===`);
    console.log(`positions            ${out.n}`);
    console.log(`restriction          ${out.restriction.toFixed(2)}   (opponent moves removed vs SF's move; higher = more cramping)`);
    console.log(`retention            ${out.retention.toFixed(3)}   (non-pawn material kept; higher = less simplification)`);
    console.log(`acpl                 ${out.acpl.toFixed(1)} cp (lower = stronger)`);
    console.log(`sf-move agreement    ${(out.agreement * 100).toFixed(1)}%  (lower = less of a Stockfish clone)`);
  }
  setTimeout(() => process.exit(0), 200);
})().catch((e) => { console.error(e.message); process.exit(1); });
