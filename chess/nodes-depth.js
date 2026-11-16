#!/usr/bin/env node
// Clock-independent efficiency metric: TOTAL NODES to reach a FIXED DEPTH.
//
// nps is unusable on this box. The governor is `energy_step` and the same build
// measured 27k, 26k and 78k nps in three consecutive runs. Nodes-to-depth is
// deterministic, so it detects a search regression without being confounded by
// clock speed. Lower is better.
//
//   node chess/nodes-depth.js [--depth 8] [--positions 16] [--engine path]
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}

const DEPTH = +arg('depth', 8);
const LIMIT = +arg('positions', 16);
const ENGINE = arg('engine', path.join(__dirname, 'engine/target/release/chessbot'));

const POSITIONS = JSON.parse(
  fs.readFileSync(path.join(__dirname, 'positions.json'), 'utf8')
);

(async () => {
  const e = await new Engine(ENGINE, 'bench').init();
  let total = 0;
  const depths = [];
  for (const [, fen] of POSITIONS.slice(0, LIMIT)) {
    const r = await e.search({ fen, depth: DEPTH });
    total += r.nodes;
    depths.push(r.depth);
  }
  e.quit();
  depths.sort((a, b) => a - b);
  console.log(
    JSON.stringify({
      depth: DEPTH,
      positions: depths.length,
      totalNodes: total,
      medianDepthReached: depths[Math.floor(depths.length / 2)],
      baseline: 1477036,
      better: total < 1477036,
    })
  );
  setTimeout(() => process.exit(0), 100);
})().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
