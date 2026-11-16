#!/usr/bin/env node
// Reference opponent: a legal-but-random UCI engine. Used to validate the harness
// (any engine that cannot beat this one is broken) and as a strength floor.
//
//   node chess/engines/random.js
const readline = require('readline');
const path = require('path');
const { spawn } = require('child_process');

const ARBITER = path.join(__dirname, '../tools/arbiter/target/release/arbiter');
const arb = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
arb.stdout.setEncoding('utf8');
let buf = '';
const queue = [];
arb.stdout.on('data', (c) => {
  buf += c;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    const r = queue.shift();
    if (r) r(JSON.parse(line));
  }
});
const ask = (cmd) => new Promise((res) => { queue.push(res); arb.stdin.write(cmd + '\n'); });

const rl = readline.createInterface({ input: process.stdin });
rl.on('line', async (line) => {
  line = line.trim();
  if (line === 'uci') {
    console.log('id name RandomMover');
    console.log('id author bench harness');
    console.log('uciok');
  } else if (line === 'isready') {
    console.log('readyok');
  } else if (line.startsWith('position')) {
    // position [startpos | fen <FEN>] [moves <m1> <m2> ...]
    const rest = line.slice('position'.length).trim();
    if (rest.startsWith('startpos')) {
      await ask('startpos');
      const mv = rest.match(/moves\s+(.*)$/);
      if (mv) for (const m of mv[1].split(/\s+/)) await ask(`push ${m}`);
    } else if (rest.startsWith('fen')) {
      const body = rest.slice(3).trim();
      const mv = body.match(/^(.*?)\s+moves\s+(.*)$/);
      const fen = mv ? mv[1] : body;
      await ask(`fen ${fen}`);
      if (mv) for (const m of mv[2].split(/\s+/)) await ask(`push ${m}`);
    }
  } else if (line.startsWith('go')) {
    const st = await ask('legal');
    if (!st.legal || st.legal.length === 0) { console.log('bestmove (none)'); return; }
    const pick = st.legal[Math.floor(Math.random() * st.legal.length)];
    console.log('info depth 1 score cp 0 pv ' + pick);
    console.log('bestmove ' + pick);
  } else if (line === 'quit') {
    process.exit(0);
  }
});
