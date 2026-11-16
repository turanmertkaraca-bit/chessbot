#!/usr/bin/env node
// Three-level Stockfish ladder.
//
// Floor and Mid are pass/fail strength checks: does the engine beat Stockfish
// at a calibrated level? Top is an ENDURANCE test: the engine will not win, so
// what we measure is how long it survives and how gracefully it loses.
//
//   node chess/ladder.js --engine ./chess/engine/target/release/chessbot \
//        --games 10 --nodes 20000
//
//   node chess/ladder.js --level top --games 2 --movetime 1000 --endurance
const path = require('path');
const fs = require('fs');
const { spawnSync } = require('child_process');
const { Engine } = require('./uci');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
const ROOT = __dirname;
const STARTPOS = 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1';
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');

function readOpenings(file) {
  return fs
    .readFileSync(file, 'utf8')
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith('#'))
    .filter((l) => l.split(/\s+/).length >= 4);
}

class Arbiter {
  constructor() {
    const { spawn } = require('child_process');
    this.proc = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = '';
    this.q = [];
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (c) => {
      this.buf += c;
      let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i);
        this.buf = this.buf.slice(i + 1);
        const r = this.q.shift();
        if (r) r(JSON.parse(line));
      }
    });
  }
  ask(cmd) {
    return new Promise((res) => {
      this.q.push(res);
      this.proc.stdin.write(cmd + '\n');
    });
  }
  over(s) {
    return s === 'checkmate' || s === 'stalemate' || s === 'insufficient' || s === 'game_over';
  }
  close() { try { this.proc.stdin.write('quit\n'); } catch {} }
}

const LEVELS = {
  floor: { elo: '1320', mode: 'strength', label: 'Floor (SF UCI_Elo 1320)' },
  mid: { elo: '2250', mode: 'strength', label: 'Mid (SF UCI_Elo 2250)' },
  top: { elo: null, mode: 'endurance', label: 'Top (SF unrestricted)' },
};

(async () => {
  const only = arg('level', null);
  const games = +arg('games', 6);
  const nodes = arg('nodes', null);
  const movetime = arg('movetime', null);
  const maxPlies = +arg('maxplies', 200);
  const concurrency = +arg('concurrency', 3); // 3 is fastest on 6 cores; 4+ oversubscribes
  const openings = readOpenings(arg('openings', path.join(ROOT, 'openings.epd')));
  const limit = nodes ? { nodes: +nodes } : movetime ? { movetime: +movetime } : { depth: 8 };

  const levels = only ? [only] : ['floor', 'mid', 'top'];
  for (const lv of levels) {
    const cfg = LEVELS[lv];
    if (!cfg) throw new Error(`unknown level ${lv}`);
    // The opponent command: limited Stockfish for floor/mid, plain for top.
    const opp = cfg.elo
      ? `node ${path.join(ROOT, 'engines/sf-limit.js')} --elo ${cfg.elo}`
      : path.join(ROOT, 'engines/stockfish-19');

    console.log(`\n=== ${cfg.label} · ${cfg.mode} ===`);
    console.log(`limit per move: ${JSON.stringify(limit)} · games ${games} · openings ${openings.length}`);

    let w = 0, l = 0, d = 0;
    const lengths = [];
    // Games are independent, so run several at once. They were sequential, which
    // used 1 of 6 cores and dominated wall time.
    const jobs = [];
    for (let g = 0; g < games; g++) {
      jobs.push({ g, opening: openings[g % openings.length], aIsWhite: g % 2 === 0 });
    }
    let next = 0;
    const results = new Array(jobs.length);
    const worker = async () => {
      while (next < jobs.length) {
        const job = jobs[next++];
        const r = await playGameWith(opp, {
          opening: job.opening,
          aIsWhite: job.aIsWhite,
          limit,
          maxPlies,
          sfNodes: cfg.elo ? null : undefined,
        });
        results[job.g] = r;
        lengths.push(r.plies);
        if (r.result === '1-0') w++;
        else if (r.result === '0-1') l++;
        else d++;
        console.log(
          `  game ${String(job.g + 1).padStart(2)}: ${r.result}  ${String(r.plies).padStart(3)} plies  ${r.status}`
        );
      }
    };
    await Promise.all(Array.from({ length: Math.min(concurrency, jobs.length) }, worker));

    const score = (w + d / 2) / Math.max(1, w + l + d);
    lengths.sort((x, y) => x - y);
    const median = lengths[Math.floor(lengths.length / 2)];
    if (cfg.mode === 'strength') {
      const pass = score >= 0.5;
      console.log(
        `  RESULT: ${w}W ${l}L ${d}D · score ${(score * 100).toFixed(0)}% · ${pass ? 'PASS' : 'FAIL'} (>=50% needed)`
      );
    } else {
      console.log(`  ENDURANCE: ${w}W ${l}L ${d}D`);
      console.log(`  survived median ${median} plies (min ${lengths[0]}, max ${lengths[lengths.length - 1]})`);
      console.log('  Top level is not a win condition — losing is expected. Track survival length instead.');
    }
  }
  process.exit(0);
})().catch((e) => {
  console.error(e.message);
  process.exit(1);
});

async function playGameWith(opp, opts) {
  const sfNodes = opts.sfNodes == null ? (+arg('sfnodes', 40000)) : opts.sfNodes;
  const { Engine: E } = require('./uci');
  const a = await new E(arg('engine', path.join(ROOT, 'engine/target/release/chessbot')), 'ours').init();
  const b = await new E(opp, 'sf').init();
  const arb = new Arbiter();
  let st = await arb.ask(`fen ${opts.opening}`);
  let plies = 0;
  let result = '1/2';
  while (!arb.over(st.status) && plies < opts.maxPlies) {
    const whiteToMove = st.side === 'white';
    const us = whiteToMove === opts.aIsWhite;
    // Our engine gets the declared limit; the Stockfish opponent gets its own
    // node budget, which is the main lever on wall time.
    const limit = us ? opts.limit : (opts.limit.nodes ? { nodes: opts.limit.nodes } : { nodes: sfNodes });
    const res = await (us ? a : b).search({ fen: st.fen, ...limit });
    if (!res.bestmove || res.bestmove === '(none)') break;
    const next = await arb.ask(`push ${res.bestmove}`);
    if (!next.ok) { result = us ? '0-1' : '1-0'; st = { status: 'illegal' }; break; }
    st = next;
    plies++;
  }
  if (st.status === 'checkmate') {
    const aMated = (st.side === 'white') === opts.aIsWhite;
    result = aMated ? '0-1' : '1-0';
  } else if (['stalemate', 'insufficient', 'game_over'].includes(st.status)) {
    result = '1/2';
  }
  a.quit();
  b.quit();
  arb.close();
  return { result, plies, status: st.status };
}
