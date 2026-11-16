#!/usr/bin/env node
// Fixed-position benchmark: depth/nodes/time, nodes, knps and score per position.
// For matches against other engines use chess/match.js.
//
//   node chess/bench.js eval --engine chess/engines/stockfish-19 --depth 20
//   node chess/bench.js eval --movetime 500 --threads 4
const path = require('path');
const { Engine } = require('./uci');

const DEFAULTS = {
  positions: [
    ['startpos', null],
    ['r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4', 'Italian'],
    ['rnbqkb1r/pp2pppp/3p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 2 6', 'Sicilian'],
    ['8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1', 'Endgame KRvKR'],
    ['r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1', 'Kiwipete'],
  ],
};

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}

async function evalCmd() {
  const enginePath = arg('engine', 'chess/engines/stockfish-19');
  const depth = +arg('depth', 18);
  const nodes = arg('nodes') ? +arg('nodes') : 0;
  const movetime = arg('movetime') ? +arg('movetime') : 0;
  const threads = +arg('threads', 1);
  const hash = +arg('hash', 64);

  const e = await new Engine(enginePath, path.basename(enginePath)).init();
  await e.setOption('Threads', threads);
  await e.setOption('Hash', hash);
  e.send('isready');
  await e.readUntil((l) => l === 'readyok');

  console.log(`engine: ${enginePath}`);
  const limit = nodes ? `nodes ${nodes}` : movetime ? `movetime ${movetime}ms` : `depth ${depth}`;
  console.log(`limit : ${limit} | threads=${threads} hash=${hash}MB\n`);
  console.log('position'.padEnd(18), 'depth'.padStart(5), 'nodes'.padStart(11), 'knps'.padStart(8), 'time'.padStart(8), ' score', ' bestmove');
  console.log('-'.repeat(88));

  const rows = [];
  for (const [fen, label] of DEFAULTS.positions) {
    const res = await e.search({
      fen: fen === 'startpos' ? null : fen,
      depth: nodes || movetime ? undefined : depth,
      nodes: nodes || undefined,
      movetime: movetime || undefined,
    });
    const knps = res.time > 0 ? (res.nodes / res.time) : 0;
    const score = res.score?.cp != null ? `${(res.score.cp / 100).toFixed(2)}` : res.score?.mate != null ? `#${res.score.mate}` : '?';
    console.log(
      String(label || fen).padEnd(18),
      String(res.depth).padStart(5),
      String(res.nodes).padStart(11),
      knps.toFixed(0).padStart(8),
      String(res.time + 'ms').padStart(8),
      score.padStart(6),
      ' ' + res.bestmove,
    );
    rows.push({ label: label || fen, ...res });
  }
  e.quit();
  return rows;
}

(async () => {
  const mode = process.argv[2];
  if (mode === 'eval') await evalCmd();
  else {
    console.log('usage: node chess/bench.js eval --engine path [--depth n | --nodes n | --movetime ms] [--threads n] [--hash mb]');
    console.log('       (matches: node chess/match.js --a path --b path)');
    process.exit(1);
  }
})().catch((err) => { console.error(err.message); process.exit(1); });
