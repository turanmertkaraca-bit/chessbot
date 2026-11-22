#!/usr/bin/env node
// PAIRED agreement test: does build B disagree with Stockfish more than build A?
//
// THE PROBLEM THIS SOLVES. `distinct.js` reports agreement on 28 positions, where
// the 95% CI is roughly +-16 points. That is wide enough that "25.0%" and "17.9%"
// are statistically indistinguishable, so every comparison of style settings in this
// project's history was made on a sample too small to resolve the difference being
// claimed. Two overlapping CIs are also not evidence either way.
//
// THE FIX. Run A and B on the SAME positions and compare them PAIRED, which removes
// position difficulty as a source of variance. Because the quantity is a proportion
// of discordant pairs, the right test is McNemar's:
//
//     b = positions where A agreed and B did not   (B gained distinctiveness)
//     c = positions where B agreed and A did not   (B lost distinctiveness)
//
// Under the null (no difference) b ~ Binomial(b + c, 0.5). We report the exact
// two-sided binomial p-value, plus the paired difference CI.
//
// Stockfish's answer is computed ONCE per position and reused for both builds, which
// is what makes the pairing valid and also makes this faster than two distinct.js
// runs.
//
//   node chess/agree-paired.js --a <engineA> --b <engineB> [--nodes 5000] [--epd ...]
//   node chess/agree-paired.js --a build1 --b build2 --positions 60
const path = require('path');
const fs = require('fs');
const { Engine } = require('./uci');

const ROOT = __dirname;
const SF = path.join(ROOT, 'engines/stockfish-19');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}

// Read positions from an EPD file (first field of each non-comment line) or from
// positions.json if none is given.
function readPositions() {
  const epd = arg('epd', path.join(ROOT, 'agree.epd'));
  if (fs.existsSync(epd)) {
    return fs
      .readFileSync(epd, 'utf8')
      .split('\n')
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith('#'))
      .map((l) => (l.includes(';') ? l.split(';')[0].trim() : l))
      .filter((l) => l.split(/\s+/).length >= 4);
  }
  return JSON.parse(fs.readFileSync(path.join(ROOT, 'positions.json'), 'utf8')).map((p) => p[1]);
}

// Exact two-sided binomial test for McNemar (small n friendly: p = 2 * P(X <= min)).
function binomTwoSided(b, c) {
  const n = b + c;
  if (n === 0) return 1;
  const k = Math.min(b, c);
  let sum = 0;
  let term = 1; // C(n,0)
  for (let i = 0; i <= k; i++) {
    if (i > 0) term = (term * (n - i + 1)) / i;
    sum += term;
  }
  const p = sum / Math.pow(2, n);
  return Math.min(1, 2 * p);
}

const A = arg('a', '');
const B = arg('b', '');
if (!A || !B) {
  console.error('usage: node chess/agree-paired.js --a <engineA> --b <engineB> [--nodes N] [--epd file] [--positions N]');
  process.exit(2);
}

const NODES = +arg('nodes', 5000);
const SF_NODES = +arg('sfnodes', 200000);
const LIMIT = +arg('positions', 1e9);

(async () => {
  const ea = await new Engine(A, 'A').init();
  const eb = await new Engine(B, 'B').init();
  const sf = await new Engine(SF, 'sf').init();

  const positions = readPositions().slice(0, LIMIT);
  let bWin = 0; // A agreed, B did not  -> B more distinct
  let cWin = 0; // B agreed, A did not  -> B less distinct
  let bothAgree = 0;
  let neither = 0;
  let n = 0;
  const examples = [];

  for (const fen of positions) {
    let a, bm, s;
    try {
      a = await ea.search({ fen, nodes: NODES });
      bm = await eb.search({ fen, nodes: NODES });
      s = await sf.search({ fen, nodes: SF_NODES });
    } catch (e) {
      continue; // illegal/terminal position or a transient wrapper failure
    }
    if (!s.bestmove) continue;
    n++;
    const aAgree = a.bestmove === s.bestmove;
    const bAgree = bm.bestmove === s.bestmove;
    if (aAgree && bAgree) bothAgree++;
    else if (aAgree && !bAgree) bWin++;
    else if (!aAgree && bAgree) cWin++;
    else neither++;
    if (aAgree !== bAgree && examples.length < 5) {
      examples.push({ fen, sf: s.bestmove, a: a.bestmove, b: bm.bestmove });
    }
  }

  ea.quit(); eb.quit(); sf.quit();

  const agreeA = (bothAgree + bWin) / Math.max(1, n);
  const agreeB = (bothAgree + cWin) / Math.max(1, n);
  const diff = agreeB - agreeA; // negative = B is MORE distinct
  // Paired (McNemar) standard error on the proportion of discordant pairs.
  const discord = bWin + cWin;
  const se = Math.sqrt(discord) / Math.max(1, n);
  const p = binomTwoSided(bWin, cWin);

  const out = {
    positions: n,
    seconds: 'engine A = ' + path.basename(String(A).split(/\s+/)[0]) + ', B = ' + path.basename(String(B).split(/\s+/)[0]),
    agreementA: +(agreeA * 100).toFixed(1),
    agreementB: +(agreeB * 100).toFixed(1),
    // Negative = B disagrees with Stockfish more often, i.e. MORE distinct.
    diffPtsBminusA: +(diff * 100).toFixed(1),
    diffCI95: [
      +((diff - 1.96 * se) * 100).toFixed(1),
      +((diff + 1.96 * se) * 100).toFixed(1),
    ],
    mcnemar: { bOnlyA: bWin, cOnlyB: cWin, bothAgree, neither },
    p: +p.toFixed(4),
    significant: p < 0.05,
    verdict:
      p < 0.05
        ? diff < 0
          ? 'B is MORE distinct (significant)'
          : 'B is LESS distinct (significant)'
        : 'no significant difference -- do not claim a change',
    examples,
  };
  console.log(JSON.stringify(out, null, 1));
  setTimeout(() => process.exit(0), 100);
})().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
