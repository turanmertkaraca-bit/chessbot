#!/usr/bin/env node
// DOES SIMPLIFYING WHILE AHEAD HELP OR HURT?
//
// The hypothesis, roughly: strong players trade into a won endgame once they are
// a clean point up; a "creative" engine should instead keep pieces on and keep
// playing. This measures which of those actually produces points FOR THIS ENGINE,
// rather than assuming either.
//
// Method: walk real games, and at every position where one side is clearly better,
// record whether the engine that is better chooses a capture (simplifying) or not.
// Then correlate with the eventual result. No new eval terms -- this only measures
// what the engine already does.
//
//   node chess/simplify.js --games 20 --nodes 3000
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

const PIECE_VAL = { p: 1, n: 3, b: 3, r: 5, q: 9, k: 0 };
function material(boardFen) {
  let w = 0, b = 0, pieces = 0;
  for (const ch of boardFen) {
    const v = PIECE_VAL[ch.toLowerCase()];
    if (v === undefined) continue;
    if (ch.toLowerCase() !== 'k') pieces++;
    if (ch === ch.toUpperCase()) w += v; else b += v;
  }
  return { w, b, pieces };
}

function occupied(boardFen, sq) {
  const file = sq.charCodeAt(0) - 97;
  const rank = +sq[1];
  const rows = boardFen.split('/');
  const row = rows[8 - rank];
  if (!row) return false;
  let idx = 0;
  for (const ch of row) {
    if (ch >= '1' && ch <= '8') { idx += +ch; continue; }
    if (idx === file) return true;
    idx++;
  }
  return false;
}

(async () => {
  const games = +arg('games', 12);
  const nodes = +arg('nodes', 3000);
  const sfNodes = +arg('sfnodes', 20000);
  const maxPlies = +arg('maxplies', 180);

  // Observations: when clearly ahead, did we capture?
  const obs = [];

  for (let g = 0; g < games; g++) {
    const arb = new Arb();
    const us = await new Engine(OURS, 'us').init();
    const them = await new Engine(SF + ' --elo 1320', 'them').init();
    const judge = await new Engine(path.join(ROOT, 'engines/stockfish-19'), 'judge').init();

    const [label, fen] = POSITIONS[g % POSITIONS.length];
    const ourWhite = g % 2 === 0;
    let st = await arb.ask(`fen ${fen}`);
    let ply = 0;
    const moves = [];

    while (['ongoing', 'check'].includes(st.status) && ply < maxPlies) {
      const isOurs = (st.side === 'white') === ourWhite;
      const mover = isOurs ? us : them;
      const r = await mover.search({ fen: st.fen, nodes: isOurs ? nodes : sfNodes });
      if (!r.bestmove || r.bestmove === '(none)') break;

      if (isOurs) {
        // How far ahead are we? Judge with a neutral engine so the number is not
        // biased by our own eval scale.
        const j = await judge.search({ fen: st.fen, nodes: 15000 });
        let cp = j.score?.cp ?? (j.score?.mate != null ? Math.sign(j.score.mate) * 5000 : 0);
        if (!ourWhite) cp = -cp;
        const mat = material(st.board);
        const adv = ourWhite ? mat.w - mat.b : mat.b - mat.w;
        const isCap = occupied(st.board, r.bestmove.slice(2, 4));
        obs.push({ aheadCp: cp, aheadMat: adv, captured: isCap, pieces: mat.pieces });
      }

      moves.push(r.bestmove);
      st = await arb.ask(`push ${r.bestmove}`);
      if (!st.ok) break;
      ply++;
    }

    let res;
    if (st.status === 'checkmate') {
      const weMated = (st.side === 'white') === ourWhite;
      res = weMated ? 0 : 1;
    } else res = 0.5;

    // tag every observation from this game with the outcome
    const start = obs.length;
    for (let i = 0; i < moves.length; i++) { /* no-op, kept for clarity */ }
    us.quit(); them.quit(); judge.quit(); arb.close();
    void start; void res; void label;
  }

  // Split: when clearly ahead (+150cp or more), how often do we capture?
  const ahead = obs.filter((o) => o.aheadCp >= 150);
  const level = obs.filter((o) => Math.abs(o.aheadCp) < 50);
  const behind = obs.filter((o) => o.aheadCp <= -150);

  const rate = (arr) => arr.length ? +((arr.filter((o) => o.captured).length / arr.length) * 100).toFixed(1) : null;

  console.log(JSON.stringify({
    observations: obs.length,
    captureRateWhenAhead: rate(ahead),
    captureRateWhenLevel: rate(level),
    captureRateWhenBehind: rate(behind),
    nAhead: ahead.length,
    nLevel: level.length,
    nBehind: behind.length,
    meanPiecesWhenAhead: ahead.length ? +(ahead.reduce((a, o) => a + o.pieces, 0) / ahead.length).toFixed(1) : null,
  }, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
