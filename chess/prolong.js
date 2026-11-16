#!/usr/bin/env node
// Does prolonging the game help or hurt this engine?
//
// CONTEXT. Pooled over n=896 games, our score falls sharply with game length:
//
//     plies    0-60   60-100  100-140  140-200   200+
//     score    91.6%   88.4%    78.5%    58.9%   44.9%
//
// The obvious reading -- "we are bad at long games, so avoid them" -- needs care.
// Two competing causal stories produce that table:
//
//   A) LONG GAMES ARE HARD. Positions that stay tense for 150 plies outrun our
//      depth, so we lose them. => shorter games would be better, do not prolong.
//   B) LOSES TAKE LONGER. A lost game simply lasts more moves (the winner needs
//      time to convert), so length is a SYMPTOM. => the table is reverse
//      causality and prolonging is neutral.
//
// This tool tests A directly by forcing the engine to prolong -- avoiding
// simplification and repetition -- and seeing whether its SCORE changes. If the
// table is reverse causality, prolonging cannot hurt. If it is A, prolonging
// lowers the score and lengthens games at the same time.
//
//   node chess/prolong.js --mode off
//   node chess/prolong.js --mode slow     # avoid trades + avoid repetition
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

// Style options that implement "prolong":
//   StyleRetention  > 0  penalises non-pawn material leaving the board (avoid trades)
//   Contempt        < 0  makes a draw worth less than a level position (avoid repetition)
const MODES = {
  off: {},
  slow: { StyleRetention: 8, Contempt: -40 },
  slower: { StyleRetention: 14, Contempt: -80 },
};

(async () => {
  const mode = arg('mode', 'off');
  const opts = MODES[mode];
  if (!opts) { console.error(`unknown mode ${mode}`); process.exit(2); }
  const nodes = +arg('nodes', 5000);
  const sfNodes = +arg('sfnodes', 40000);
  const maxPlies = +arg('maxplies', 400);
  const limit = +arg('positions', 10);

  let pts = 0, n = 0, pliesSum = 0;
  const rows = [];

  for (const [name, fen] of POSITIONS.slice(0, limit)) {
    for (const ourWhite of [true, false]) {
      const arb = new Arb();
      const us = await new Engine(
        'node ' + path.join(ROOT, 'engines/with-options.js') + ' --engine ' + OURS +
          Object.entries(opts).map(([k, v]) => ` --set ${k}=${v}`).join(''),
        'us').init();
      const sf = await new Engine(SF + ' --elo 1320', 'sf').init();
      let st = await arb.ask(`fen ${fen}`);
      let ply = 0;

      while (['ongoing', 'check'].includes(st.status) && ply < maxPlies) {
        const ours = (st.side === 'white') === ourWhite;
        const r = await (ours ? us : sf).search({ fen: st.fen, nodes: ours ? nodes : sfNodes });
        if (!r.bestmove || r.bestmove === '(none)') break;
        st = await arb.ask(`push ${r.bestmove}`);
        if (!st.ok) break;
        ply++;
      }

      let res;
      if (st.status === 'checkmate') {
        const weMated = (st.side === 'white') === ourWhite;
        res = weMated ? 0 : 1;
      } else res = 0.5;

      pts += res; n++; pliesSum += ply;
      rows.push({ name, ourWhite, res, plies: ply });
      us.quit(); sf.quit(); arb.close();
    }
  }

  const score = pts / n;
  const se = Math.sqrt((score * (1 - score)) / n);
  console.log(JSON.stringify({
    mode,
    options: opts,
    games: n,
    score: +(score * 100).toFixed(1),
    ci95: [+((score - 1.96 * se) * 100).toFixed(1), +((score + 1.96 * se) * 100).toFixed(1)],
    meanPlies: Math.round(pliesSum / n),
  }));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => { console.error(e.message); process.exit(1); });
