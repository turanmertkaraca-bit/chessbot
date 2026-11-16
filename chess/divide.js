#!/usr/bin/env node
// Compare our engine's perft divide against the shakmaty arbiter, move by move.
// Reports divergent subtrees so a movegen bug can be isolated to one move.
//
//   node chess/divide.js "<FEN>" <depth>
const path = require('path');
const { execFileSync, spawnSync } = require('child_process');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const ENGINE = path.join(__dirname, 'engine/target/release/chessbot');

function arbiterDivide(fen, depth) {
  const res = spawnSync(ARBITER, [], {
    input: `fen ${fen}\ndivide ${depth}\nquit\n`,
    encoding: 'utf8',
  });
  const lines = res.stdout.split('\n').map((l) => l.trim()).filter(Boolean);
  const last = lines[lines.length - 1];
  return JSON.parse(last);
}

function engineDivide(fen, depth) {
  const out = execFileSync(ENGINE, ['divide', fen, String(depth)], { encoding: 'utf8' });
  const mine = new Map();
  for (const line of out.split('\n')) {
    const m = line.trim().match(/^(\S+) (\d+)$/);
    if (m && m[1] !== 'total') mine.set(m[1], +m[2]);
  }
  return mine;
}

const fen = process.argv[2];
const depth = +(process.argv[3] || 1);
if (!fen) {
  console.error('usage: node chess/divide.js "<FEN>" <depth>');
  process.exit(2);
}

const refData = arbiterDivide(fen, depth);
const mine = engineDivide(fen, depth);

let bad = 0;
for (const { move, nodes } of refData.divide) {
  if (!mine.has(move)) { console.log(`MISSING  ${move} (ref ${nodes})`); bad++; continue; }
  const got = mine.get(move);
  if (got !== nodes) { console.log(`DIFF     ${move} ref=${nodes} ours=${got} (${got - nodes})`); bad++; }
}
for (const move of mine.keys()) {
  if (!refData.divide.some((d) => d.move === move)) { console.log(`EXTRA    ${move} (ours ${mine.get(move)})`); bad++; }
}
const oursTotal = [...mine.values()].reduce((a, b) => a + b, 0);
console.log(`\nref total ${refData.total}, ours ${oursTotal}`);
console.log(bad === 0 ? 'divide matches' : `${bad} mismatched`);
process.exit(bad === 0 ? 0 : 1);
