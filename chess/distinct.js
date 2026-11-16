#!/usr/bin/env node
// DISTINCTIVENESS vs Stockfish, and what it costs.
//
// The project's goal is a bot that does not play like Stockfish. That is now a
// number rather than an opinion:
//
//   agreement  - how often we pick Stockfish's exact move on the same position
//   cost       - the centipawn difference between SF's choice and ours, judged by
//                a deep SF search of the position each move leads to
//
// A clone scores high agreement (>60%). Measured baseline for this engine: 19%
// agreement at a median cost of 20cp. Distinctiveness is only interesting if cost
// stays small -- being different by being worse is not the goal.
//
//   node chess/distinct.js [--nodes 5000] [--positions 16] [--set K=V ...]
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');
const OUR_DEFAULT = path.join(ROOT, 'engine/target/release/chessbot');
const SF_PATH = path.join(ROOT, 'engines/stockfish-19');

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

const cp = (r) =>
  r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0;

(async () => {
  const engine = arg('engine', OUR_DEFAULT);
  const nodes = +arg('nodes', 5000);
  const anchorNodes = +arg('sfnodes', 200000);
  const judgeNodes = +arg('judgenodes', 60000);
  const limit = +arg('positions', 16);

  const us = await new Engine(engine, 'ours').init();
  for (const o of sets()) {
    if (!o) continue;
    const eq = o.indexOf('=');
    await us.setOption(o.slice(0, eq), o.slice(eq + 1));
  }
  us.send('isready');
  await us.readUntil((l) => l === 'readyok');

  const sf = await new Engine(SF_PATH, 'sf').init();
  const arb = new Arb();

  let agree = 0, n = 0;
  const costs = [];
  const rows = [];

  for (const [name, fen] of POSITIONS.slice(0, limit)) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok || st.legal.length < 2) continue;
    const sign = st.side === 'white' ? 1 : -1;

    const ours = await us.search({ fen, nodes });
    const best = await sf.search({ fen, nodes: anchorNodes });
    if (!ours.bestmove || ours.bestmove === '(none)') continue;

    n++;
    const same = ours.bestmove === best.bestmove;
    if (same) agree++;

    // Value of each move, judged by a fresh deep search of the resulting position.
    await arb.ask(`fen ${fen}`);
    const aSF = await arb.ask(`push ${best.bestmove}`);
    const vSF = cp(await sf.search({ fen: aSF.fen, nodes: judgeNodes })) * sign * -1;

    let vUs = vSF;
    if (!same) {
      await arb.ask(`fen ${fen}`);
      const aUs = await arb.ask(`push ${ours.bestmove}`);
      vUs = cp(await sf.search({ fen: aUs.fen, nodes: judgeNodes })) * sign * -1;
    }
    costs.push(vSF - vUs);
    rows.push({ name, ours: ours.bestmove, sf: best.bestmove, same, cost: vSF - vUs });
  }

  us.quit(); sf.quit(); arb.close();

  const sorted = [...costs].sort((a, b) => a - b);
  const median = sorted[Math.floor(sorted.length / 2)];
  const mean = costs.reduce((a, b) => a + b, 0) / Math.max(1, costs.length);

  console.log(JSON.stringify({
    engine: path.basename(String(engine)),
    options: sets(),
    positions: n,
    agreement: +(agree / Math.max(1, n)).toFixed(3),
    medianCostCp: median,
    meanCostCp: +mean.toFixed(1),
    worstCostCp: sorted[sorted.length - 1],
    betterThanSF: costs.filter((c) => c < -10).length,
    sample: rows.slice(0, 5),
  }, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
