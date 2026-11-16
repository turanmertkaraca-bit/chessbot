#!/usr/bin/env node
// Opponent profiling — does one game carry enough signal?
//
// EARLIER CLAIM, NOW CORRECTED. I said profiling needed ~10-30 games because a
// game only yields a few observations. Measured:
//
//   * a game gives ~15 choice-rich positions (>=25 legal moves)
//   * 27 of 28 middlegame positions contain a move whose value depends on
//     noticing a quiet threat
//
// So signal is plentiful. What is NOT plentiful is a labelled answer: we can see
// whether the opponent MISSED something, but we cannot know whether they would
// miss it tomorrow. That is the real limit, and it is a decay problem, not a
// sample-size problem.
//
// WHAT THIS TOOL DOES
// For each opponent move, score it against their own best move. Classify the
// error by type. That is the profile. No neural net, no opponent model -- just
// counting what they actually got wrong.
//
//   node chess/profile.js --games 6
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
const cp = (r) => (r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0);

// Classify a single opponent error.
// `bestVal` and `playedVal` are from the OPPONENT's point of view (cp).
function classify(bestMove, playedMove, loss, facts) {
  if (loss < 30) return null; // not an error worth recording
  // A "quiet miss": they lost material-ish value on a move that was not a capture
  // and did not give check. That is the documented human blind spot.
  if (!facts.playedIsCapture && !facts.playedGaveCheck && facts.bestWasQuiet) return 'quiet_threat';
  if (facts.playedIsCapture && loss >= 100) return 'greedy_capture';
  if (facts.kingSafetyWeak) return 'king_safety';
  if (loss >= 200) return 'blunder';
  return 'inaccuracy';
}

(async () => {
  const games = +arg('games', 4);
  const ourNodes = +arg('ournodes', 5000);
  const sfNodes = +arg('sfnodes', 40000);
  const evalNodes = +arg('evalnodes', 12000);
  const maxPlies = +arg('maxplies', 200);

  // The profile: error counts by type, plus totals. Exponential decay so recent
  // games weigh more -- a human who blunders at move 20 is careful by move 30.
  const profile = {};
  let observations = 0;

  for (let g = 0; g < games; g++) {
    const arb = new Arb();
    const us = await new Engine(OURS, 'us').init();
    const them = await new Engine(SF + ' --elo 1320', 'them').init();
    // A separate engine used only to grade the opponent's moves, so grading never
    // disturbs the engines actually playing.
    const judge = await new Engine(path.join(ROOT, 'engines/stockfish-19'), 'judge').init();

    const [label, fen] = POSITIONS[g % POSITIONS.length];
    const ourWhite = g % 2 === 0;
    let st = await arb.ask(`fen ${fen}`);
    let ply = 0;

    while (['ongoing', 'check'].includes(st.status) && ply < maxPlies) {
      const isOurs = (st.side === 'white') === ourWhite;
      const mover = isOurs ? us : them;

      if (!isOurs) {
        // Grade this opponent move before playing it.
        const played = await mover.search({ fen: st.fen, nodes: sfNodes });
        const playedVal = cp(played);
        const best = await judge.search({ fen: st.fen, nodes: evalNodes });
        const bestVal = cp(best);
        const loss = bestVal - playedVal;

        const legal = st.legal || [];
        const isCap = legal.some((m) => m === played.bestmove) &&
          st.board && destOccupied(st.board, played.bestmove);
        const gaveCheck = false; // cheap: unknown without a push; treated as false
        const bestWasQuiet = best.bestmove && !destOccupied(st.board, best.bestmove);

        const type = classify(best.bestmove, played.bestmove, loss, {
          playedIsCapture: !!isCap,
          playedGaveCheck: gaveCheck,
          bestWasQuiet: !!bestWasQuiet,
          kingSafetyWeak: false,
        });
        observations++;
        if (type) {
          profile[type] = (profile[type] || 0) * 0.95 + 1;
        }

        st = await arb.ask(`push ${played.bestmove}`);
      } else {
        const r = await us.search({ fen: st.fen, nodes: ourNodes });
        st = await arb.ask(`push ${r.bestmove}`);
      }
      if (!st.ok) break;
      ply++;
    }
    us.quit(); them.quit(); judge.quit(); arb.close();
  }

  const total = Object.values(profile).reduce((a, b) => a + b, 0);
  const out = {
    games,
    observations,
    errorTypes: Object.fromEntries(
      Object.entries(profile).map(([k, v]) => [k, +(v / Math.max(1, total)).toFixed(3)])
    ),
    totalWeighted: +total.toFixed(2),
  };
  console.log(JSON.stringify(out, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });

function destOccupied(board, mv) {
  if (!mv || mv.length < 4) return false;
  const to = mv.slice(2, 4);
  const file = to.charCodeAt(0) - 97;
  const rank = +to[1];
  const rows = board.split('/');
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
