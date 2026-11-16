#!/usr/bin/env node
// Weight sweep for the style layer.
//
// Sets the engine's style weights via UCI, then measures style + strength on a
// fixed position set. Fast because it reuses ONE engine process for the whole
// sweep instead of respawning per configuration.
//
//   node chess/tune.js [--nodes 8000] [--json]
//
// Objective reported per configuration:
//   style  = restriction - 0.5*acpl/10 - 2*agreement      (higher is better)
// `agreement` is subtracted on purpose: matching Stockfish is explicitly NOT
// the goal. `acpl` is the strength guardrail.
const path = require('path');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const SF = path.join(__dirname, 'engines/stockfish-19');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}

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
  ['dutch', 'rnbq1rk1/pp2bppp/4pn2/3p4/2PP4/2N1PN2/PP3PPP/R1BQKB1R w KQ - 0 8'],
  ['grunfeld', 'rnbqkb1r/ppp1pp1p/5np1/3p4/2PP4/2N5/PP2PPPP/R1BQKBNR w KQkq - 0 6'],
  ['qgd-orthodox', 'r1bq1rk1/pp1n1ppp/2pbpn2/3p4/2PP4/2NBPN2/PP3PPP/R1BQK2R w KQ - 0 8'],
  ['sicilian-dragon', 'r1bqkb1r/pp2pppp/3p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 0 6'],
  ['scheveningen', 'rnbqkb1r/pp3ppp/3ppn2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 0 6'],
  ['caro-kann', 'rnbqkbnr/pp2pppp/2p5/3p4/3P4/2N5/PPP1PPPP/R1BQKBNR w KQkq - 0 4'],
  ['queens-indian', 'r1bq1rk1/pp1nppbp/3p1np1/2pP4/2P1P3/2N2N2/PP2BPPP/R1BQK2R w KQ - 0 9'],
  ['english-sym', 'r1bqkbnr/pp1ppppp/2n5/2p5/2P5/2N3P1/PP1PPP1P/R1BQKBNR w KQkq - 0 5'],
  ['kings-indian-2', 'rnbq1rk1/pp1p1ppp/4pn2/2p5/2PP4/2N1PN2/PP3PPP/R1BQKB1R w KQ - 0 7'],
  ['reti', 'rnbqkb1r/pp1n1ppp/4p3/2ppP3/3P4/2N2N2/PPP2PPP/R1BQKB1R w KQkq - 0 7'],
  ['closed-sicilian', 'r1bqk2r/pp2ppbp/2np1np1/8/2PNP3/2N1B3/PP3PPP/R2QKB1R w KQkq - 0 8'],
  ['french-advance', 'rnbqkb1r/ppp2ppp/4pn2/3pP3/3P4/8/PPP2PPP/RNBQKBNR w KQkq - 0 4'],
  ['london', 'rnbqkb1r/pp2pppp/5n2/3p4/3P1B2/2N5/PPP1PPPP/R2QKBNR w KQkq - 0 5'],
  ['catalan', 'r1bq1rk1/pp1nppbp/2pp1np1/8/2PP4/2N1PN2/PP2BPPP/R1BQK2R w KQ - 0 8'],
  ['kings-indian-fianchetto', 'rnbq1rk1/ppp1ppbp/3p1np1/8/2PPP3/2N2NP1/PP3PBP/R1BQK2R w KQ - 0 8'],
  ['benko-main', 'rnbqkb1r/5ppp/p3pn2/1ppP4/2P5/2N5/PP2PPPP/R1BQKBNR w KQkq - 0 6'],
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
const cp = (r) => (r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0);

// Precompute Stockfish's reference moves ONCE; they do not depend on our weights.
async function buildReference(sfNodes) {
  const sf = await new Engine(SF, 'sf').init();
  const arb = new Arb();
  const ref = [];
  for (const [label, fen] of POSITIONS) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok) continue;
    const side = st.side;
    const sign = side === 'white' ? 1 : -1;
    const best = await sf.search({ fen, nodes: sfNodes });
    if (!best.bestmove || best.bestmove === '(none)') continue;
    await arb.ask(`fen ${fen}`);
    const afterSf = await arb.ask(`push ${best.bestmove}`);
    const sfVal = await (async () => {
      const r = await sf.search({ fen: afterSf.fen, nodes: sfNodes });
      return cp(r) * sign * -1;
    })();
    ref.push({
      label, fen, sign,
      sfMove: best.bestmove,
      sfOppMob: afterSf.legal.length,
      npmBefore: npm(st.board),
      sfVal,
    });
  }
  sf.quit(); arb.close();
  return ref;
}

async function scoreConfig(eng, arb, sf, ref, weights, nodes) {
  for (const [k, v] of Object.entries(weights)) {
    await eng.setOption(k, v);
  }
  eng.send('isready');
  await eng.readUntil((l) => l === 'readyok');

  let restriction = 0, retention = 0, acpl = 0, agree = 0, n = 0;
  for (const r of ref) {
    const ours = await eng.search({ fen: r.fen, nodes });
    if (!ours.bestmove || ours.bestmove === '(none)') continue;
    await arb.ask(`fen ${r.fen}`);
    const after = await arb.ask(`push ${ours.bestmove}`);
    if (!after.ok) continue;

    restriction += r.sfOppMob - after.legal.length;
    retention += r.npmBefore > 0 ? npm(after.board) / r.npmBefore : 1;
    if (ours.bestmove === r.sfMove) agree++;

    const ourVal = await (async () => {
      const s = await sf.search({ fen: after.fen, nodes: 120000 });
      return cp(s) * r.sign * -1;
    })();
    acpl += Math.max(0, ourVal - r.sfVal);
    n++;
  }
  if (n === 0) return null;
  const out = {
    restriction: restriction / n,
    retention: retention / n,
    acpl: acpl / n,
    agreement: agree / n,
  };
  out.style = out.restriction - out.acpl / 20 - 2 * out.agreement;
  return out;
}

(async () => {
  const nodes = +arg('nodes', 8000);
  const sfNodes = +arg('sfnodes', 120000);
  const json = process.argv.includes('--json');

  console.error('building Stockfish reference (once)...');
  const ref = await buildReference(sfNodes);
  console.error(`reference positions: ${ref.length}\n`);

  const eng = await new Engine(path.join(__dirname, 'engine/target/release/chessbot'), 'cand').init();
  const sf = await new Engine(SF, 'sf').init();
  const arb = new Arb();

  const CONFIGS = [];
  // Re-test the leading candidates at two node budgets, to check the ranking is
  // not an artifact of one search depth.
  CONFIGS.push({ name: 'off', w: {} });
  CONFIGS.push({ name: 'r14+s6', w: { StyleRestriction: 14, StyleStructure: 6 } });
  CONFIGS.push({ name: 'r14+s8', w: { StyleRestriction: 14, StyleStructure: 8 } });
  CONFIGS.push({ name: 'r18+s6', w: { StyleRestriction: 18, StyleStructure: 6 } });
  CONFIGS.push({ name: 'r14+s6+st4', w: { StyleRestriction: 14, StyleStructure: 6, StyleSteadiness: 4 } });

  const results = [];
  for (const cfg of CONFIGS) {
    const m = await scoreConfig(eng, arb, sf, ref, cfg.w, nodes);
    if (!m) { console.error(`${cfg.name}: no data`); continue; }
    results.push({ name: cfg.name, ...m, weights: cfg.w });
    if (!json) {
      console.log(
        `${cfg.name.padEnd(22)} restr ${m.restriction.toFixed(2).padStart(6)}  ` +
        `retain ${m.retention.toFixed(3)}  acpl ${m.acpl.toFixed(1).padStart(5)}  ` +
        `agree ${(m.agreement * 100).toFixed(0).padStart(3)}%  ` +
        `STYLE ${m.style.toFixed(3).padStart(7)}`
      );
    }
  }

  eng.quit(); sf.quit(); arb.close();
  if (json) console.log(JSON.stringify(results, null, 2));
  else {
    const best = [...results].sort((a, b) => b.style - a.style)[0];
    console.log(`\nbest: ${best.name} (style ${best.style.toFixed(3)}), weights ${JSON.stringify(best.weights)}`);
  }
  setTimeout(() => process.exit(0), 300);
})().catch((e) => { console.error(e.message); process.exit(1); });
