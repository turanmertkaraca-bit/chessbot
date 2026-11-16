#!/usr/bin/env node
// Depth-at-fixed-nodes harness — the key metric for "reach more depth for the same work".
//
// For every position and every node budget: run ONE search with `go nodes N` and
// record the depth the engine actually reached. Same node budget, more plies = better
// search. Nothing here is time-limited, because this host thermally throttles (see
// chess/README.md) — a movetime comparison would mostly measure throttle state.
//
// With --baseline the two engines are run INTERLEAVED (baseline, candidate, baseline,
// candidate, ...) for every (position, budget) pair, for the same reason: a sequential
// run would measure which engine got the cooler CPU rather than which engine searches
// better.
//
// `go nodes N` is a hard cap, so an engine reporting more nodes than the budget is a
// contract violation: it is reported as a warning (and the nodes column is marked with
// `!`), never fatal.
//
//   node chess/depth.js --engine ./chess/engine/target/release/chessbot \
//        --baseline chess/engines/stockfish-19 --budgets 1000,5000,20000
//   node chess/depth.js --budget 10000 --epd my-positions.epd
//   node chess/depth.js --json --engine chess/engines/stockfish-19 > depth.json
//
// Flags:
//   --engine <cmd>          candidate engine (default chess/engine/target/release/chessbot)
//   --baseline <cmd>        optional second engine; enables interleaved A/B + delta column
//   --budgets <a,b,c>       node budgets (default 1000,5000,20000)
//   --budget <n>            single-budget alternative to --budgets
//   --epd <file>            positions from a file, one FEN per line ("label FEN" also ok)
//   --setoption name=value  applied to BOTH engines (repeatable)
//   --json                  emit exactly one JSON object on stdout (nothing else)
//   --timeout <ms>          per-search timeout (default 120000)
//   --no-newgame            do not send ucinewgame before each search (default: send it,
//                           so every measurement is independent of TT warmth/order)
//   --help
const fs = require('fs');
const path = require('path');
const { Engine } = require('./uci');

// 12 varied positions: openings, middlegames, a tactic, and endgames. All verified
// legal and non-terminal with chess/tools/arbiter.
const DEFAULT_POSITIONS = [
  { label: 'startpos', fen: 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1' },
  { label: 'italian', fen: 'r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4' },
  { label: 'sicilian-najdorf', fen: 'rnbqkb1r/pp2pppp/3p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 2 6' },
  { label: 'qgd', fen: 'rnbqkb1r/ppp1pppp/5n2/3p4/2PP4/2N5/PP2PPPP/R1BQKBNR w KQkq - 2 4' },
  { label: 'kid-fianchetto', fen: 'rnbq1rk1/ppp1ppbp/3p1np1/8/2PPP3/2N1BP2/PP4PP/R2QKBNR w KQ - 0 7' },
  { label: 'slav-middlegame', fen: 'r2qkb1r/pp1npppp/2p2n2/3p1b2/3P1B2/2N1PN2/PPP2PPP/R2QKB1R w KQkq - 0 7' },
  { label: 'kiwipete', fen: 'r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1' },
  { label: 'middlegame-quiet', fen: 'r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10' },
  { label: 'tactic-Bxf7', fen: 'r1b2k1r/ppp1bppp/8/1B1Q4/5q2/2P5/PPP2PPP/R3R1K1 w - - 1 1' },
  { label: 'endgame-rook-pawn', fen: '8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1' },
  { label: 'endgame-rook', fen: '6k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1' },
  { label: 'endgame-kp', fen: '8/5p2/4k3/8/8/4K3/5P2/8 w - - 0 1' },
];

const START_TIMEOUT = 30000;

// ---------------------------------------------------------------- output helpers

let JSON_MODE = false;
const WARNINGS = [];

function say(s = '') {
  if (!JSON_MODE) process.stdout.write(s + '\n');
}

function warn(s) {
  WARNINGS.push(s);
  process.stderr.write(`! ${s}\n`);
}

function fail(msg) {
  process.stderr.write(`depth.js: ${msg}\n`);
  process.exit(1);
}

// ---------------------------------------------------------------- small utils

function usage() {
  const out = fs.readFileSync(__filename, 'utf8').split('\n');
  const doc = [];
  for (const line of out) {
    if (!line.startsWith('//') && doc.length) break;
    if (line.startsWith('//')) doc.push(line.replace(/^\/\/ ?/, ''));
  }
  process.stdout.write(doc.join('\n').trimEnd() + '\n');
}

const num = (x) => (Number.isInteger(x) ? String(x) : x.toFixed(1));
const sign = (x) => (x > 0 ? `+${num(x)}` : num(x));

// Pad (or truncate, visibly) to an exact width so columns stay aligned.
function fit(s, width) {
  s = String(s);
  if (s.length > width) return s.slice(0, width - 1) + '~';
  return s.padEnd(width);
}

function stats(xs) {
  if (!xs.length) return { n: 0, median: 0, mean: 0, min: 0, max: 0, sum: 0 };
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  const median = s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
  const sum = s.reduce((a, b) => a + b, 0);
  return { n: s.length, median, mean: sum / s.length, min: s[0], max: s[s.length - 1], sum };
}

// ---------------------------------------------------------------- arguments

function parseArgs(argv) {
  const o = {
    engine: path.join(__dirname, 'engine/target/release/chessbot'),
    baseline: null,
    budgets: null,
    budget: null,
    epd: null,
    json: false,
    newgame: true,
    timeout: 120000,
    setoptions: [],
  };

  for (let i = 0; i < argv.length; i++) {
    const raw = argv[i];
    let flag = raw;
    let inline = null;
    if (raw.startsWith('--')) {
      const eq = raw.indexOf('=');
      if (eq > 2) {
        flag = raw.slice(0, eq);
        inline = raw.slice(eq + 1);
      }
    }
    const value = () => {
      if (inline !== null) return inline;
      const v = argv[++i];
      if (v === undefined) fail(`missing value for ${flag}`);
      return v;
    };

    switch (flag) {
      case '--engine': o.engine = value(); break;
      case '--baseline': o.baseline = value(); break;
      case '--budgets': o.budgets = value(); break;
      case '--budget': o.budget = value(); break;
      case '--epd': o.epd = value(); break;
      case '--json': o.json = true; break;
      case '--no-newgame': o.newgame = false; break;
      case '--timeout': {
        const v = Number(value());
        if (!Number.isFinite(v) || v <= 0) fail(`--timeout must be a positive number of milliseconds, got '${inline !== null ? inline : argv[i]}'`);
        o.timeout = v;
        break;
      }
      case '--setoption': {
        const spec = value();
        const eq = spec.indexOf('=');
        if (eq <= 0 || eq === spec.length - 1) {
          fail(`--setoption needs name=value (e.g. --setoption Hash=128), got '${spec}'`);
        }
        o.setoptions.push([spec.slice(0, eq).trim(), spec.slice(eq + 1).trim()]);
        break;
      }
      case '--help':
      case '-h':
        usage();
        process.exit(0);
        break;
      default:
        fail(`unknown argument '${raw}'\n  try: node chess/depth.js --help`);
    }
  }

  if (o.budget !== null && o.budgets !== null) {
    warn('both --budget and --budgets given; using --budget');
  }

  const rawBudgets = o.budget !== null ? [o.budget] : o.budgets !== null ? String(o.budgets).split(',') : ['1000', '5000', '20000'];
  const budgets = [];
  for (const item of rawBudgets) {
    const s = String(item).trim();
    if (!s) fail(`empty entry in node budgets ('${rawBudgets.join(',')}')`);
    if (!/^\d+$/.test(s) || +s <= 0) fail(`node budget must be a positive integer, got '${s}'`);
    if (!budgets.includes(+s)) budgets.push(+s);
  }
  if (!budgets.length) fail('no node budgets given');
  o.budgets = budgets;

  if (o.setoptions.length && !o.budget && !o.budgets) { /* defaults are fine */ }
  return o;
}

// ---------------------------------------------------------------- positions

function looksLikeFen(f) {
  if (!f || f.length < 6) return false;
  if (!/^[1-8pnbrqkPNBRQK/]+$/.test(f[0]) || !f[0].includes('/')) return false;
  if (f[0].split('/').length !== 8) return false;
  if (f[1] !== 'w' && f[1] !== 'b') return false;
  return true;
}

// One position per line. Blank lines and `#` comments are skipped. A line with 6+
// whitespace fields is a plain FEN (extra EPD operation fields are ignored); a
// "<label> <FEN>" line is accepted when the first token is clearly not a FEN.
function readPositions(file) {
  let text;
  try {
    text = fs.readFileSync(file, 'utf8');
  } catch (e) {
    fail(`cannot read --epd file '${file}' (${e.code || e.message})`);
  }
  const positions = [];
  text.split(/\r?\n/).forEach((raw, idx) => {
    const line = raw.trim();
    const ln = idx + 1;
    if (!line || line.startsWith('#') || line.startsWith(';')) return;
    const f = line.split(/\s+/);
    if (f.length >= 6 && looksLikeFen(f.slice(0, 6))) {
      positions.push({ label: line, fen: f.slice(0, 6).join(' ') });
      return;
    }
    if (f.length >= 7 && looksLikeFen(f.slice(1, 7))) {
      positions.push({ label: f[0], fen: f.slice(1, 7).join(' ') });
      return;
    }
    const hint =
      f.length >= 4 && f.length < 6
        ? ` (only ${f.length} fields: a FEN needs board, side, castling, ep, halfmove, fullmove)`
        : '';
    fail(
      `${file}:${ln}: cannot parse position${hint}\n` +
        `  expected: a plain FEN on one line, or "<label> <FEN>"\n` +
        `  got     : ${line}`
    );
  });
  if (!positions.length) fail(`${file}: no positions found (blank lines and # comments are skipped)`);
  return positions;
}

// ---------------------------------------------------------------- engines

function isExecutable(p) {
  try {
    const st = fs.statSync(p);
    if (!st.isFile()) return false;
    fs.accessSync(p, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

// Resolve a command string the way a shell would loosely do it: a token with a path
// separator is a path (relative to cwd), a bare token is looked up on PATH.
function resolveCommand(cmdStr) {
  const parts = String(cmdStr).split(/\s+/).filter(Boolean);
  if (!parts.length) return { ok: false, path: null };
  const head = parts[0];
  if (head.includes('/') || head.includes(path.sep)) {
    const p = path.resolve(process.cwd(), head);
    return { ok: isExecutable(p), path: p };
  }
  for (const dir of (process.env.PATH || '').split(path.delimiter)) {
    if (!dir) continue;
    const p = path.join(dir, head);
    if (isExecutable(p)) return { ok: true, path: p };
  }
  return { ok: false, path: null };
}

function checkCommand(cmdStr, flagName, hint) {
  const r = resolveCommand(cmdStr);
  if (r.ok) return r;
  if (r.path && fs.existsSync(r.path)) {
    fail(`${flagName}: not executable: ${r.path}\n  fix: chmod +x ${r.path}`);
  }
  fail(`${flagName}: engine not found: ${cmdStr}${hint ? `\n  ${hint}` : ''}`);
}

// Wrap a promise with a timeout and engine-death detection, so a wedged or crashed
// engine produces a clear message instead of a hang.
function guard(engine, promise, what, ms) {
  return new Promise((resolve, reject) => {
    let done = false;
    const finish = (fn, v) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      try { engine.proc.removeListener('exit', onExit); } catch {}
      try { engine.proc.removeListener('error', onError); } catch {}
      fn(v);
    };
    const timer = setTimeout(
      () => finish(reject, new Error(`${engine.name}: ${what} timed out after ${ms}ms`)),
      ms
    );
    const onExit = (code, signal) =>
      finish(reject, new Error(`${engine.name}: engine exited during ${what} (${signal || `code ${code}`})`));
    const onError = (err) => finish(reject, new Error(`${engine.name}: ${err.message}`));
    engine.proc.on('exit', onExit);
    engine.proc.on('error', onError);
    Promise.resolve(promise).then(
      (v) => finish(resolve, v),
      (err) => finish(reject, err)
    );
  });
}

async function startEngine(cmdStr, name, options, flagName, hint) {
  const resolved = checkCommand(cmdStr, flagName, hint);
  let engine;
  try {
    engine = new Engine(cmdStr, name);
  } catch (e) {
    fail(`${flagName}: could not spawn '${cmdStr}': ${e.message}`);
  }
  try {
    await guard(engine, engine.init(), 'uci handshake', START_TIMEOUT);
  } catch (e) {
    try { engine.proc.kill('SIGKILL'); } catch {}
    fail(
      `${flagName}: engine failed to start: ${cmdStr}\n` +
        `  ${e.message}\n` +
        `  (does it speak UCI? try: printf 'uci\\nquit\\n' | ${cmdStr})`
    );
  }
  engine._resolved = resolved.path;

  const merged = new Map([
    ['Threads', '1'],
    ['Hash', '64'],
  ]);
  for (const [k, v] of options) merged.set(k, v);
  for (const [k, v] of merged) engine.send(`setoption name ${k} value ${v}`);
  engine.send('isready');
  try {
    await guard(engine, engine.readUntil((l) => l === 'readyok'), 'isready', START_TIMEOUT);
  } catch (e) {
    try { engine.proc.kill('SIGKILL'); } catch {}
    fail(`${flagName}: engine stopped responding to setoption/isready: ${cmdStr}\n  ${e.message}`);
  }
  engine._options = Object.fromEntries(merged);
  return engine;
}

async function runSearch(engine, pos, budget, opts) {
  if (opts.newgame) {
    engine.send('ucinewgame');
    engine.send('isready');
    await guard(engine, engine.readUntil((l) => l === 'readyok'), 'isready before search', START_TIMEOUT);
  }
  const wall0 = Date.now();
  const res = await guard(
    engine,
    engine.search({ fen: pos.fen, nodes: budget }),
    `search '${pos.label}' @ ${budget} nodes`,
    opts.timeout
  );
  const out = {
    depth: res.depth || 0,
    nodes: res.nodes || 0,
    nps: res.nps || 0,
    time: res.time || 0,
    wallMs: Date.now() - wall0,
    score: res.score || null,
    bestmove: res.bestmove || null,
  };

  if (out.nodes > budget) {
    warn(
      `${pos.label} @ ${budget} nodes: ${engine.name} reported ${out.nodes} nodes ` +
        `(${out.nodes - budget} over the ${budget} node cap) — the engine did not honour 'go nodes'`
    );
    out.overBudget = true;
  }
  if (!out.bestmove || out.bestmove === '(none)') {
    warn(
      `${pos.label} @ ${budget} nodes: ${engine.name} returned no legal bestmove ` +
        `('${out.bestmove === null ? 'none' : out.bestmove}') at depth ${out.depth}`
    );
    out.noMove = true;
  }
  return out;
}

// ---------------------------------------------------------------- reporting

function header(positions, budgets, opts, hasBaseline) {
  const labelW = Math.max(8, Math.min(26, Math.max(...positions.map((p) => p.label.length))));
  const cols = hasBaseline
    ? fit('position', labelW) +
      '  ' + 'budget'.padStart(7) +
      '  ' + 'base d'.padStart(6) +
      '  ' + 'cand d'.padStart(6) +
      '  ' + '+delta'.padStart(7) +
      '  ' + 'base nodes'.padStart(10) +
      '  ' + 'cand nodes'.padStart(10)
    : fit('position', labelW) +
      '  ' + 'budget'.padStart(7) +
      '  ' + 'depth'.padStart(6) +
      '  ' + 'nodes'.padStart(9) +
      '  ' + 'nps'.padStart(8) +
      '  ' + 'time'.padStart(7);

  say(`depth at fixed node budget — 1 search per (position, budget) with 'go nodes N'`);
  say(`  candidate : ${opts.engine}`);
  if (hasBaseline) say(`  baseline  : ${opts.baseline}`);
  say(
    `  budgets   : ${budgets.join(', ')}   positions: ${positions.length}   ` +
      `pairs: ${positions.length * budgets.length} per engine`
  );
  say(
    `  options   : ${Object.entries(opts._optMap || {})
      .map(([k, v]) => `${k}=${v}`)
      .join(' ')}   ` +
      `${opts.newgame ? 'ucinewgame before each search' : 'TT kept warm (no ucinewgame)'}`
  );
  if (hasBaseline) say('  runs are INTERLEAVED (baseline, then candidate) because this host throttles');
  say('');
  say(cols);
  say('-'.repeat(cols.length));
  return labelW;
}

function rowLine(row, labelW, hasBaseline) {
  const c = row.candidate;
  const mark = (s) => (s.overBudget ? `${s.nodes}!` : String(s.nodes));
  if (hasBaseline) {
    const b = row.baseline;
    return (
      fit(row.label, labelW) +
      '  ' + String(row.budget).padStart(7) +
      '  ' + String(b.depth).padStart(6) +
      '  ' + String(c.depth).padStart(6) +
      '  ' + sign(row.delta).padStart(7) +
      '  ' + mark(b).padStart(10) +
      '  ' + mark(c).padStart(10)
    );
  }
  return (
    fit(row.label, labelW) +
    '  ' + String(row.budget).padStart(7) +
    '  ' + String(c.depth).padStart(6) +
    '  ' + mark(c).padStart(9) +
    '  ' + String(c.nps).padStart(8) +
    '  ' + `${c.time}ms`.padStart(7)
  );
}

function sideSummary(rows, side) {
  const s = rows.map((r) => r[side]);
  const st = stats(s.map((x) => x.depth));
  return {
    depth: { median: st.median, mean: st.mean, min: st.min, max: st.max },
    totalNodes: s.reduce((a, x) => a + x.nodes, 0),
    maxNodes: s.reduce((a, x) => Math.max(a, x.nodes), 0),
    overBudget: s.filter((x) => x.overBudget).length,
    noMove: s.filter((x) => x.noMove).length,
    totalSearchMs: s.reduce((a, x) => a + x.time, 0),
  };
}

function deltaSummary(rows) {
  const ds = rows.filter((r) => r.baseline).map((r) => r.delta);
  if (!ds.length) return null;
  const st = stats(ds);
  return {
    median: st.median,
    mean: st.mean,
    min: st.min,
    max: st.max,
    better: ds.filter((d) => d > 0).length,
    same: ds.filter((d) => d === 0).length,
    worse: ds.filter((d) => d < 0).length,
  };
}

function printSummary(rows, budgets, hasBaseline) {
  const cand = sideSummary(rows, 'candidate');
  const base = hasBaseline ? sideSummary(rows, 'baseline') : null;
  const delta = deltaSummary(rows);
  const totalBudget = rows.reduce((a, r) => a + r.budget, 0);

  say('');
  say('summary');
  say('-'.repeat(hasBaseline ? 74 : 56));
  say(`runs                 ${rows.length} pairs x ${hasBaseline ? 2 : 1} engine(s)`);

  if (hasBaseline) {
    say(
      `candidate depth      median ${num(cand.depth.median)}   mean ${cand.depth.mean.toFixed(2)}   ` +
        `min ${cand.depth.min}   max ${cand.depth.max}`
    );
    say(
      `baseline  depth      median ${num(base.depth.median)}   mean ${base.depth.mean.toFixed(2)}   ` +
        `min ${base.depth.min}   max ${base.depth.max}`
    );
    say(
      `delta (cand-base)    median ${sign(delta.median)}   mean ${delta.mean.toFixed(2)}   ` +
        `better ${delta.better}  same ${delta.same}  worse ${delta.worse}`
    );
    say(`per budget`);
    for (const b of budgets) {
      const rs = rows.filter((r) => r.budget === b);
      const cd = stats(rs.map((r) => r.candidate.depth));
      const bd = stats(rs.map((r) => r.baseline.depth));
      const dd = stats(rs.map((r) => r.delta));
      say(
        `  ${String(b).padStart(7)} nodes   cand median ${String(num(cd.median)).padStart(3)}   ` +
          `base median ${String(num(bd.median)).padStart(3)}   ` +
          `median delta ${sign(dd.median).padStart(3)}   (n=${rs.length})`
      );
    }
  } else {
    say(
      `depth                median ${num(cand.depth.median)}   mean ${cand.depth.mean.toFixed(2)}   ` +
        `min ${cand.depth.min}   max ${cand.depth.max}`
    );
  }

  say(
    `nodes used (cand)    ${cand.totalNodes} / ${totalBudget} budgeted   ` +
      `largest single search ${cand.maxNodes}   over budget ${cand.overBudget}`
  );
  if (hasBaseline) {
    say(
      `nodes used (base)    ${base.totalNodes} / ${totalBudget} budgeted   ` +
        `largest single search ${base.maxNodes}   over budget ${base.overBudget}`
    );
  }
  if (cand.noMove || (base && base.noMove)) {
    say(`searches with no move: candidate ${cand.noMove}${base ? `, baseline ${base.noMove}` : ''}`);
  }
  say(`warnings             ${WARNINGS.length}`);
  if (WARNINGS.length) say('                     (see stderr; marked with ! in the nodes column)');
}

// ---------------------------------------------------------------- main

(async () => {
  const opts = parseArgs(process.argv.slice(2));
  JSON_MODE = opts.json;

  const positions = opts.epd
    ? readPositions(path.resolve(process.cwd(), opts.epd))
    : DEFAULT_POSITIONS;

  // the options actually sent to the engines (defaults first, user setoptions win)
  const optMap = new Map([
    ['Threads', '1'],
    ['Hash', '64'],
  ]);
  for (const [k, v] of opts.setoptions) optMap.set(k, v);
  opts._optMap = Object.fromEntries(optMap);

  const hasBaseline = !!opts.baseline;
  const buildHint = 'build it with: (cd chess/engine && cargo build --release)';

  const candidate = await startEngine(opts.engine, 'candidate', opts.setoptions, '--engine', buildHint);
  let baseline = null;
  if (hasBaseline) {
    baseline = await startEngine(opts.baseline, 'baseline', opts.setoptions, '--baseline', null);
  }

  const cleanup = () => {
    try { baseline?.quit(); } catch {}
    try { candidate.quit(); } catch {}
  };
  process.on('SIGINT', () => {
    cleanup();
    process.exit(130);
  });

  const labelW = header(positions, opts.budgets, opts, hasBaseline);
  const rows = [];

  for (const pos of positions) {
    for (const budget of opts.budgets) {
      // Interleaved: baseline first, then candidate, for every pair.
      let base = null;
      if (baseline) base = await runSearch(baseline, pos, budget, opts);
      const cand = await runSearch(candidate, pos, budget, opts);

      const row = {
        label: pos.label,
        fen: pos.fen,
        budget,
        baseline: base,
        candidate: cand,
        delta: base ? cand.depth - base.depth : null,
      };
      rows.push(row);
      say(rowLine(row, labelW, hasBaseline));
    }
  }

  if (hasBaseline) say('');

  const summary = {
    pairs: rows.length,
    engines: hasBaseline ? 2 : 1,
    candidate: sideSummary(rows, 'candidate'),
    baseline: hasBaseline ? sideSummary(rows, 'baseline') : null,
    delta: deltaSummary(rows),
    byBudget: opts.budgets.map((b) => {
      const rs = rows.filter((r) => r.budget === b);
      const cd = stats(rs.map((r) => r.candidate.depth));
      const bd = stats(rs.filter((r) => r.baseline).map((r) => r.baseline.depth));
      const dd = stats(rs.filter((r) => r.delta !== null).map((r) => r.delta));
      return {
        budget: b,
        n: rs.length,
        candidateMedianDepth: cd.median,
        candidateMeanDepth: cd.mean,
        baselineMedianDepth: hasBaseline ? bd.median : null,
        baselineMeanDepth: hasBaseline ? bd.mean : null,
        medianDelta: hasBaseline ? dd.median : null,
        meanDelta: hasBaseline ? dd.mean : null,
      };
    }),
    totalBudget: rows.reduce((a, r) => a + r.budget, 0),
    warnings: WARNINGS,
  };

  if (opts.json) {
    const payload = {
      tool: 'chess/depth.js',
      metric: 'depth reached at a fixed node budget (one search per pair, go nodes N)',
      generatedAt: new Date().toISOString(),
      node: process.version,
      interleaved: hasBaseline,
      newgame: opts.newgame,
      engines: {
        candidate: { cmd: opts.engine, resolved: candidate._resolved, options: candidate._options },
        baseline: baseline
          ? { cmd: opts.baseline, resolved: baseline._resolved, options: baseline._options }
          : null,
      },
      budgets: opts.budgets,
      positions,
      rows,
      summary,
    };
    process.stdout.write(JSON.stringify(payload, null, 2) + '\n');
  } else {
    printSummary(rows, opts.budgets, hasBaseline);
    if (WARNINGS.length) say('  ! = engine reported more nodes than the budget (contract violation)');
  }

  cleanup();
  setTimeout(() => process.exit(0), 400);
})().catch((err) => {
  process.stderr.write(`depth.js: ${err && err.message ? err.message : err}\n`);
  process.exit(1);
});
