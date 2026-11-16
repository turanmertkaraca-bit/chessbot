#!/usr/bin/env node
// Does reallocating the node budget across the game help?
//
// The idea: instead of a FLAT nodes-per-move everywhere, spend less early and
// more late (or vice versa). Every serious engine does this in the time domain
// (time management) but almost none do it in the NODE domain, because fixed-node
// testing exists precisely to remove that variable.
//
// This measures it honestly: same openings, same opponent, same total budget-ish,
// only the SCHEDULE differs.
//
//   node chess/schedule.js --opening-tag flat
//   node chess/schedule.js --schedule "3000:30,12000"   # 3000 for plies<30 then 12000
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');
const OURS = path.join(ROOT, 'engine/target/release/chessbot');
const SF = path.join(ROOT, 'engines/sf-limit.js');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}

// "3000:30,12000" => use 3000 nodes while ply < 30, then 12000.
// "flat:5000"      => 5000 always.
function parseSchedule(s) {
  if (!s || s.startsWith('flat')) {
    const v = s && s.includes(':') ? +s.split(':')[1] : 5000;
    return () => v;
  }
  const parts = s.split(',').map((p) => {
    const [n, untilPly] = p.split(':');
    return { nodes: +n, until: untilPly === undefined ? Infinity : +untilPly };
  });
  return (ply) => {
    for (const p of parts) if (ply < p.until) return p.nodes;
    return parts[parts.length - 1].nodes;
  };
}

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

const POSITIONS = JSON.parse(fs.readFileSync(path.join(ROOT, 'positions.json'), 'utf8'));

(async () => {
  const scheduleStr = arg('schedule', 'flat:5000');
  const sched = parseSchedule(scheduleStr);
  const sfNodes = +arg('sfnodes', 40000);
  const maxPlies = +arg('maxplies', 400);
  const limit = +arg('positions', 10);

  let pts = 0, n = 0, totalOurNodes = 0;
  const rows = [];

  for (const [name, fen] of POSITIONS.slice(0, limit)) {
    for (const ourWhite of [true, false]) {
      const arb = new Arb();
      const us = await new Engine(OURS, 'us').init();
      const sf = await new Engine(SF + ' --elo 1320', 'sf').init();
      let st = await arb.ask(`fen ${fen}`);
      let ply = 0, ourNodes = 0;

      while (['ongoing', 'check'].includes(st.status) && ply < maxPlies) {
        const ours = (st.side === 'white') === ourWhite;
        const budget = ours ? sched(ply) : sfNodes;
        if (ours) ourNodes += budget;
        const r = await (ours ? us : sf).search({ fen: st.fen, nodes: budget });
        if (!r.bestmove || r.bestmove === '(none)') break;
        st = await arb.ask(`push ${r.bestmove}`);
        if (!st.ok) break;
        ply++;
      }

      let res;
      if (st.status === 'checkmate') {
        const weMated = (st.side === 'white') === ourWhite;
        res = weMated ? 0 : 1;
      } else {
        res = 0.5;
      }
      pts += res; n++; totalOurNodes += ourNodes;
      rows.push({ name, ourWhite, res, plies: ply, ourNodes });
      us.quit(); sf.quit(); arb.close();
    }
  }

  const score = pts / n;
  const se = Math.sqrt(score * (1 - score) / n);
  console.log(JSON.stringify({
    schedule: scheduleStr,
    games: n,
    score: +(score * 100).toFixed(1),
    ci95: [+((score - 1.96 * se) * 100).toFixed(1), +((score + 1.96 * se) * 100).toFixed(1)],
    meanOurNodesPerGame: Math.round(totalOurNodes / n),
    meanPlies: Math.round(rows.reduce((a, r) => a + r.plies, 0) / n),
  }));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
