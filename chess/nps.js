#!/usr/bin/env node
// Nodes/sec comparison: Rust engine vs Stockfish on identical positions.
//
// Purpose: settle whether a language difference explains our strength gap.
// If nps is comparable, the gap is algorithmic (search/eval), not the language.
//
// Runs are INTERLEAVED (A,B,A,B,...) because this host thermally throttles —
// a sequential run would measure throttle state, not the engine.
//
//   node chess/nps.js [--depth 12] [--rounds 3]
const path = require('path');
const { Engine } = require('./uci');

const POSITIONS = [
  ['startpos', 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1'],
  ['italian', 'r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4'],
  ['sicilian', 'rnbqkb1r/pp2pppp/3p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 2 6'],
  ['endgame', '8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1'],
  ['kiwipete', 'r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1'],
  ['midgame', 'r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10'],
];

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}

const OUR = path.join(__dirname, 'engine/target/release/chessbot');
const SF = path.join(__dirname, 'engines/stockfish-19');
const depth = +arg('depth', 12);
const rounds = +arg('rounds', 3);

const median = (xs) => {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};

(async () => {
  const ours = await new Engine(OUR, 'rust').init();
  const sf = await new Engine(SF, 'cpp').init();

  // Single thread each, same hash, so we compare one core of search.
  await ours.setOption('Hash', 64);
  ours.send('isready');
  await ours.readUntil((l) => l === 'readyok');

  await sf.setOption('Threads', 1);
  await sf.setOption('Hash', 64);
  sf.send('isready');
  await sf.readUntil((l) => l === 'readyok');

  console.log(`depth ${depth}, single thread, hash 64MB, ${rounds} interleaved rounds\n`);
  console.log(
    'position'.padEnd(10) +
      '| rust nodes'.padStart(12) +
      ' rust knps'.padStart(11) +
      '| cpp nodes'.padStart(12) +
      ' cpp knps'.padStart(10) +
      '| nps ratio'.padStart(11) +
      ' node ratio'.padStart(12)
  );
  console.log('-'.repeat(80));

  const ratios = [];
  for (const [label, fen] of POSITIONS) {
    const ourNps = [];
    const sfNps = [];
    let ourNodes = 0;
    let sfNodes = 0;

    for (let r = 0; r < rounds; r++) {
      // Interleaved: our run then SF run, every round.
      const a = await ours.search({ fen, depth });
      const b = await sf.search({ fen, depth });
      ourNodes = a.nodes;
      sfNodes = b.nodes;
      if (a.time > 0) ourNps.push((a.nodes / a.time) * 1000);
      if (b.time > 0) sfNps.push((b.nodes / b.time) * 1000);
    }

    const om = median(ourNps);
    const sm = median(sfNps);
    const ratio = sm > 0 ? om / sm : 0;
    ratios.push(ratio);

    const nodeRatio = sfNodes > 0 ? ourNodes / sfNodes : 0;
    console.log(
      label.padEnd(10) +
        `|${String(ourNodes).padStart(11)} ` +
        `${(om / 1000).toFixed(0).padStart(10)} ` +
        `|${String(sfNodes).padStart(11)} ` +
        `${(sm / 1000).toFixed(0).padStart(9)} ` +
        `|${ratio.toFixed(2).padStart(9)}x` +
        `|${nodeRatio.toFixed(1).padStart(10)}x`
    );
  }

  const overall = median(ratios);
  console.log(`\nmedian nodes/sec ratio (rust / cpp): ${overall.toFixed(2)}x`);
  if (overall >= 1.2) {
    console.log('=> The Rust engine is FASTER per node. Language is not the bottleneck.');
  } else if (overall >= 0.7) {
    console.log('=> Comparable per-node throughput. Language is not the bottleneck.');
  } else {
    console.log('=> Rust side is materially slower per node. That is a fixable perf bug.');
  }
  console.log('   The interesting number is the node ratio: how much more work we need');
  console.log('   to reach the same depth. That is search efficiency, not language.');

  ours.quit();
  sf.quit();
  setTimeout(() => process.exit(0), 400);
})().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
