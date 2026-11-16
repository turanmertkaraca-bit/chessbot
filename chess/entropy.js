#!/usr/bin/env node
// How much CHOICE does our move give the opponent?
//
// The idea: a move is psychologically hard not when it is objectively best, but
// when the position after it has MANY plausible replies. If ten moves are within
// 50cp of their best, a human must actually think; if only one is playable, they
// just recapture and move on.
//
// This measures that with no clock and no opponent model, so it is testable here:
//
//   replySpread = number of opponent replies within `band` cp of their best
//   entropy     = Shannon entropy of that reply distribution
//
// Stockfish computes the reply scores (MultiPV is not needed -- we score each
// reply directly by searching the resulting position, same trick as styleband.js).
//
// WHY THIS MATTERS: the harness is fixed-node, so anything that only costs the
// opponent TIME is invisible. Reply spread is the closest proxy that IS visible:
// it is a property of the position, not of the opponent's clock.
//
//   node chess/entropy.js [--engine path] [--nodes 8000] [--band 50] [--positions 14]
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');
const SF = path.join(ROOT, 'engines/stockfish-19');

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

const cp = (r) =>
  r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0;

// Score every legal reply from the OPPONENT's point of view after they make it.
async function replyScores(sf, arb, fen, nodes) {
  const st = await arb.ask(`fen ${fen}`);
  if (!st.ok || !st.legal || !st.legal.length) return [];
  const sign = st.side === 'white' ? 1 : -1;
  const out = [];
  for (const mv of st.legal) {
    await arb.ask(`fen ${fen}`);
    const after = await arb.ask(`push ${mv}`);
    if (!after.ok) continue;
    const r = await sf.search({ fen: after.fen, nodes });
    // value for the side that just moved (the opponent)
    out.push({ move: mv, val: cp(r) * sign });
  }
  out.sort((a, b) => b.val - a.val);
  return out;
}

function shannon(vals) {
  const total = vals.reduce((a, b) => a + b, 0);
  if (total <= 0) return 0;
  let h = 0;
  for (const v of vals) {
    if (v <= 0) continue;
    const p = v / total;
    h -= p * Math.log2(p);
  }
  return h;
}

(async () => {
  const enginePath = arg('engine', path.join(ROOT, 'engine/target/release/chessbot'));
  const nodes = +arg('nodes', 8000);
  const band = +arg('band', 50);
  const sfNodes = +arg('sfnodes', 20000);
  const limit = +arg('positions', 14);

  const eng = await new Engine(enginePath, 'cand').init();
  for (const o of sets()) {
    if (!o) continue;
    const eq = o.indexOf('=');
    await eng.setOption(o.slice(0, eq), o.slice(eq + 1));
  }
  eng.send('isready');
  await eng.readUntil((l) => l === 'readyok');

  const sf = await new Engine(SF, 'sf').init();
  const arb = new Arb();

  const rows = [];
  let spreadSum = 0, entSum = 0, n = 0;

  for (const [label, fen] of POSITIONS.slice(0, limit)) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok || st.legal.length < 2) continue;

    const ours = await eng.search({ fen, nodes });
    if (!ours.bestmove || ours.bestmove === '(none)') continue;

    // position AFTER our move -> how much choice does the opponent have?
    await arb.ask(`fen ${fen}`);
    const after = await arb.ask(`push ${ours.bestmove}`);
    if (!after.ok) continue;

    const replies = await replyScores(sf, arb, after.fen, sfNodes);
    if (replies.length < 2) continue;

    const best = replies[0].val;
    const inBand = replies.filter((r) => best - r.val <= band);
    // weight each in-band reply by how close it is to the best -- a reply that is
    // 49cp worse is a much weaker temptation than one that is 2cp worse.
    const weights = inBand.map((r) => Math.max(0, band - (best - r.val)) + 1);
    const H = shannon(weights);

    spreadSum += inBand.length;
    entSum += H;
    n++;
    rows.push({
      label,
      move: ours.bestmove,
      legalReplies: replies.length,
      inBand: inBand.length,
      entropy: +H.toFixed(2),
    });
  }

  eng.quit(); sf.quit(); arb.close();

  const mean = (x) => +(x / Math.max(1, n)).toFixed(2);
  console.log(JSON.stringify({
    engine: path.basename(String(enginePath)),
    options: sets(),
    positions: n,
    band,
    meanReplySpread: mean(spreadSum),
    meanReplyEntropy: mean(entSum),
    // reference points: 1 = only one real reply (forced), higher = more choice
    sample: rows.slice(0, 6),
  }, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
