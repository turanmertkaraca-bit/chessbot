#!/usr/bin/env node
// Compare two batch.js datasets and report the DIFFERENCE with a CI.
//
// Overlapping individual CIs are NOT evidence either way; what matters is whether
// the difference excludes zero. This also runs a paired analysis by
// opening+colour cell, which is more sensitive because it cancels opening effects.
//
//   node chess/compare.js <base-tag> <new-tag>
const fs = require('fs');
const path = require('path');

const OUT = path.join(__dirname, 'data');

function load(tag) {
  const f = path.join(OUT, `${tag}.jsonl`);
  if (!fs.existsSync(f)) return null;
  const rows = fs.readFileSync(f, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l));
  // void/timed-out rows are not results -- exclude, same as batch.js report()
  return rows.filter((r) => r.result === '1-0' || r.result === '0-1' || r.result === '1/2');
}
const sc = (r) => (r.result === '1-0' ? 1 : r.result === '0-1' ? 0 : 0.5);

function stat(rows) {
  const n = rows.length;
  const p = rows.reduce((a, r) => a + sc(r), 0) / n;
  return { n, p, se: Math.sqrt((p * (1 - p)) / n) };
}

function erf(x) {
  // Abramowitz & Stegun 7.1.26
  const s = Math.sign(x);
  x = Math.abs(x);
  const a1 = 0.254829592, a2 = -0.284496736, a3 = 1.421413741,
        a4 = -1.453152027, a5 = 1.061405429, p = 0.3275911;
  const t = 1 / (1 + p * x);
  const y = 1 - ((((a5 * t + a4) * t + a3) * t + a2) * t + a1) * t * Math.exp(-x * x);
  return s * y;
}
const twoSided = (z) => 2 * (1 - 0.5 * (1 + erf(Math.abs(z) / Math.SQRT2)));

const A = load(process.argv[2]);
const B = load(process.argv[3]);
if (!A || !B) {
  console.error('usage: node chess/compare.js <base-tag> <new-tag>   (both must exist in chess/data/)');
  process.exit(2);
}

const a = stat(A), b = stat(B);
const d = b.p - a.p;
const sed = Math.sqrt(a.se ** 2 + b.se ** 2);
const z = d / sed;

const out = {
  base: { tag: process.argv[2], n: a.n, score: +(a.p * 100).toFixed(1) },
  cand: { tag: process.argv[3], n: b.n, score: +(b.p * 100).toFixed(1) },
  differencePts: +(d * 100).toFixed(1),
  diffCI95: [+((d - 1.96 * sed) * 100).toFixed(1), +((d + 1.96 * sed) * 100).toFixed(1)],
  p: +twoSided(z).toFixed(4),
  significant: Math.abs(z) > 1.96,
};

// Paired by opening+colour cell: cancels opening strength differences.
const key = (r) => `${r.opening}|${r.aIsWhite}`;
function byCell(rows) {
  const m = new Map();
  for (const r of rows) {
    const k = key(r);
    if (!m.has(k)) m.set(k, []);
    m.get(k).push(sc(r));
  }
  return m;
}
const ma = byCell(A), mb = byCell(B);
let cells = 0, sum = 0, sumsq = 0;
for (const [k, va] of ma) {
  if (!mb.has(k)) continue;
  const vb = mb.get(k);
  const dd = vb.reduce((x, y) => x + y, 0) / vb.length
           - va.reduce((x, y) => x + y, 0) / va.length;
  cells++; sum += dd; sumsq += dd * dd;
}
if (cells > 2) {
  const md = sum / cells;
  const sd = Math.sqrt(Math.max(0, (sumsq - cells * md * md) / (cells - 1)));
  const se = sd / Math.sqrt(cells);
  out.paired = {
    cells,
    diffPts: +(md * 100).toFixed(1),
    diffCI95: [+((md - 1.96 * se) * 100).toFixed(1), +((md + 1.96 * se) * 100).toFixed(1)],
    significant: Math.abs(md / se) > 1.96,
  };
}
console.log(JSON.stringify(out));
