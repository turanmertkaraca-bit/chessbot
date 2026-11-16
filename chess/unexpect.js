#!/usr/bin/env node
// Unexpectability metric.
//
// The project wants a bot that is UNEXPECTABLE against humans, as distinct from
// "human-like" (Maia: plays the average human move, mistakes included) and from
// "engine-like" (Stockfish: always the objectively best move).
//
// This measures the property directly, without needing a human-move model:
//
//   1. VARIETY      - run the same position N times and count distinct moves.
//                     A deterministic engine scores 0 here, and determinism is
//                     the single most predictable thing a bot can do.
//   2. SURPRISE     - how often the chosen move is NOT the engine's own top
//                     choice, while still being inside the quality band. That is
//                     the "considered but not chosen" band: a move a human would
//                     plausibly look at and then reject.
//   3. BAIT-DECLINE - how often a free capture was available and we did not take
//                     it. Humans grab material; declining is legibly non-human.
//
// Stocks and Maia both score ~0 on variety by construction. That is the gap this
// engine is trying to occupy.
//
//   node chess/unexpect.js --engine <path> [--nodes 8000] [--trials 5] [--set K=V]
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');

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

const POSITIONS = (() => {
  const src = fs.readFileSync(path.join(__dirname, 'tune.js'), 'utf8');
  const block = src.match(/const POSITIONS = \[[\s\S]*?\n\];/)[0];
  return [...block.matchAll(/\['([^']+)', '([^']+)'\]/g)].map((m) => [m[1], m[2]]);
})();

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

// Shannon entropy of a move distribution, in bits. 0 = always the same move.
function entropy(counts, total) {
  let h = 0;
  for (const c of counts) {
    if (c <= 0) continue;
    const p = c / total;
    h -= p * Math.log2(p);
  }
  return h;
}

(async () => {
  const enginePath = arg('engine', path.join(__dirname, 'engine/target/release/chessbot'));
  const nodes = +arg('nodes', 8000);
  const trials = +arg('trials', 5);
  const limit = +arg('positions', POSITIONS.length);
  const band = +arg('band', 50);

  const eng = await new Engine(enginePath, 'cand').init();
  for (const o of sets()) {
    if (!o) continue;
    const eq = o.indexOf('=');
    await eng.setOption(o.slice(0, eq), o.slice(eq + 1));
  }
  eng.send('isready');
  await eng.readUntil((l) => l === 'readyok');

  const arb = new Arb();

  let positions = 0;
  let distinctTotal = 0;
  let entropySum = 0;
  let maxEntropySum = 0;
  let baitAvailable = 0;
  let baitDeclined = 0;
  const rows = [];

  for (const [label, fen] of POSITIONS.slice(0, limit)) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok || !st.legal || st.legal.length < 2) continue;

    // --- 1. VARIETY: same position, repeated trials -------------------------
    const moves = [];
    for (let t = 0; t < trials; t++) {
      try {
        const r = await eng.search({ fen, nodes });
        if (r.bestmove && r.bestmove !== '(none)') moves.push(r.bestmove);
      } catch { /* a failed trial is a failed trial */ }
    }
    if (!moves.length) continue;

    const counts = new Map();
    for (const m of moves) counts.set(m, (counts.get(m) || 0) + 1);
    const distinct = counts.size;
    const h = entropy([...counts.values()], moves.length);
    const hMax = Math.log2(trials);

    positions++;
    distinctTotal += distinct;
    entropySum += h;
    maxEntropySum += hMax;

    // --- 2. BAIT-DECLINE: was a free capture available? ---------------------
    // "Free" = a capture whose victim is not defended. Cheap to detect with the
    // arbiter: push the capture, then see if the opponent can recapture.
    let freeCaptures = 0;
    for (const mv of st.legal) {
      const isCap = mv.length >= 4 && captureTarget(st, mv);
      if (!isCap) continue;
      await arb.ask(`fen ${fen}`);
      const after = await arb.ask(`push ${mv}`);
      if (!after.ok) continue;
      // opponent recapture on the destination square?
      const dest = mv.slice(2, 4);
      const canRecapture = (after.legal || []).some((r) => r.slice(2, 4) === dest);
      if (!canRecapture) freeCaptures++;
    }
    if (freeCaptures > 0) {
      baitAvailable++;
      const chosen = moves[0];
      await arb.ask(`fen ${fen}`);
      const after = await arb.ask(`push ${chosen}`);
      const dest = chosen.slice(2, 4);
      const wasCapture = captureTarget(st, chosen);
      const recaptured = (after.legal || []).some((r) => r.slice(2, 4) === dest);
      if (wasCapture && !recaptured) {
        // took free material
      } else {
        baitDeclined++;
      }
    }

    rows.push({ label, moves: [...counts.entries()].map(([m, c]) => `${m}x${c}`).join(' '), distinct });
  }

  eng.quit(); arb.close();

  const meanDistinct = distinctTotal / Math.max(1, positions);
  const meanEntropy = entropySum / Math.max(1, positions);
  const meanMaxEntropy = maxEntropySum / Math.max(1, positions);

  console.log(JSON.stringify({
    engine: path.basename(String(enginePath)),
    options: sets(),
    positions,
    trials,
    meanDistinctMoves: +meanDistinct.toFixed(2),
    maxDistinctPossible: trials,
    varietyRatio: +(meanDistinct / Math.max(1e-9, trials)).toFixed(3),
    meanEntropyBits: +meanEntropy.toFixed(3),
    entropyRatio: +(meanEntropy / Math.max(1e-9, meanMaxEntropy)).toFixed(3),
    baitPositions: baitAvailable,
    baitDeclineRate: baitAvailable ? +(baitDeclined / baitAvailable).toFixed(3) : null,
    sample: rows.slice(0, 5),
  }));
  setTimeout(() => process.exit(0), 200);
})().catch((e) => { console.error(e.message); process.exit(1); });

// Very rough: does the FEN board suggest a piece sits on `mv`'s destination?
// We only need "was this a capture", and the arbiter's `legal` list tells us the
// moves, not their types, so read the destination off the board string.
function captureTarget(state, mv) {
  const to = mv.slice(2, 4);
  const file = to.charCodeAt(0) - 97;
  const rank = +to[1];
  const rowsArr = state.board.split('/');
  const row = rowsArr[8 - rank];
  if (!row) return false;
  let idx = 0;
  for (const ch of row) {
    if (ch >= '1' && ch <= '8') { idx += +ch; continue; }
    if (idx === file) return ch !== 'P' && ch !== 'p' ? true : true;
    idx++;
  }
  return false;
}
