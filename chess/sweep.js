#!/usr/bin/env node
// Strength sweep: play the engine against Stockfish at several calibrated levels
// and report the score at each. Answers "where does it stop winning?" rather than
// guessing an Elo.
//
//   node chess/sweep.js --engine ./chess/engine/target/release/chessbot \
//        --elos 1320,1500,1700,1900 --games 10 --nodes 5000
const path = require('path');
const { spawnSync } = require('child_process');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}

const engine = arg('engine', path.join(__dirname, 'engine/target/release/chessbot'));
const elos = arg('elos', '1320,1500,1700,1900').split(',').map((s) => s.trim()).filter(Boolean);
const games = arg('games', '10');
const nodes = arg('nodes', '5000');
const openings = arg('openings', path.join(__dirname, 'openings.epd'));
const concurrency = arg('concurrency', '1');

for (const elo of elos) {
  const args = [
    path.join(__dirname, 'match.js'),
    '--a', engine,
    '--b', `node ${path.join(__dirname, 'engines/sf-limit.js')} --elo ${elo}`,
    '--nodes', nodes,
    '--openings', openings,
    '--concurrency', concurrency,
    '--maxplies', '150',
  ];
  const res = spawnSync(process.execPath, args, { encoding: 'utf8', timeout: 3_600_000 });
  const out = (res.stdout || '') + (res.stderr || '');
  const summary = out.split('\n').filter((l) => l.includes('score=')).pop() || 'no result';
  console.log(`SF elo ${String(elo).padStart(4)} | ${summary.trim()}`);
}
