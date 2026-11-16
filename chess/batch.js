#!/usr/bin/env node
// Batch match runner that survives being interrupted and accumulates results.
//
// Runs N games between two engine configs, appending each finished game to a
// JSONL file so a run spanning several invocations still yields ONE dataset.
// Re-invoking with the same --tag resumes where it left off.
//
//   node chess/batch.js --tag base --games 200 [--engine-a ...] [--engine-b ...]
//   node chess/batch.js --tag base --report      # summarise
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const { Engine } = require('./uci');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');
const OUTDIR = path.join(ROOT, 'data');
const STARTPOS = 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1';

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
const has = (n) => process.argv.includes(`--${n}`);

function readOpenings(file) {
  return fs.readFileSync(file, 'utf8').split('\n').map((l) => l.trim())
    .filter((l) => l && !l.startsWith('#')).filter((l) => l.split(/\s+/).length >= 4);
}

class Arbiter {
  constructor() {
    this.proc = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = ''; this.q = [];
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (c) => {
      this.buf += c; let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i); this.buf = this.buf.slice(i + 1);
        const r = this.q.shift(); if (r) r(JSON.parse(line));
      }
    });
  }
  ask(cmd) { return new Promise((r) => { this.q.push(r); this.proc.stdin.write(cmd + '\n'); }); }
  over(s) { return ['checkmate', 'stalemate', 'insufficient', 'game_over'].includes(s); }
  close() { try { this.proc.stdin.write('quit\n'); } catch {} }
}

// Deterministic opening assignment so a resumed run stays balanced and the
// colour split is exact.
//
// EACH OPENING IS PLAYED WITH BOTH COLOURS, as adjacent games g=2k / g=2k+1.
// The previous scheme paired `g % openings.length` for the opening with
// `g % 2` for the colour. With an EVEN opening count (openings.epd has 10)
// those two cycles are commensurate, so each opening was ALWAYS played with the
// same colour -- openings 0,2,4,6,8 only as White and 1,3,5,7,9 only as Black.
// That silently destroyed the colour-reversal control that openings.epd's own
// header promises ("Each is played twice per match with colours reversed"), and
// confounded opening with colour. Interleaving the colour inside the opening
// cycle makes the pairing exact for any opening count.
//
// Adjacent pairing also means a speed fluctuation affects both colours of the
// same opening equally, instead of biasing one side of the pair.
function jobsFor(total, openings) {
  const jobs = [];
  for (let g = 0; g < total; g++) {
    jobs.push({
      g,
      opening: openings[Math.floor(g / 2) % openings.length],
      aIsWhite: g % 2 === 0,
    });
  }
  return jobs;
}

// FNV-1a over the move sequence. Not cryptographic -- it only needs to make
// accidental collisions between genuinely different games vanishingly unlikely.
function hashMoves(moves) {
  let h = 0x811c9dc5;
  for (const mv of moves) {
    for (let i = 0; i < mv.length; i++) {
      h ^= mv.charCodeAt(i);
      h = Math.imul(h, 0x01000193) >>> 0;
    }
    h ^= 0x2c; // move separator, so ["a1b1","c1d1"] != ["a1b1c1d1"]
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, '0');
}

async function playOne(opts) {
  // HARD DEADLINE PER GAME.
  //
  // The run-level `--seconds` deadline is only checked BETWEEN games, so a single
  // wedged game could hold the whole process -- and the tool shell -- indefinitely.
  // That happened twice: JSONL stopped growing, the process never exited, and
  // every later command was refused with "another agent command is still running".
  //
  // Causes: an engine that wedges mid-search (Engine.search waits up to 10 min per
  // call, playOne retries 3 times => 30 min for one position), or simply a 400-ply
  // endgame at 5000 nodes on a 728 MHz core.
  //
  // Resolve to a recorded timeout instead of blocking. `report()` counts this
  // separately so it cannot silently inflate the score.
  const hardMs = opts.hardTimeoutMs || 240000;
  let timer;
  const guard = new Promise((resolve) => {
    timer = setTimeout(() => {
      resolve({
        result: 'void',
        plies: 0,
        status: 'timeout',
        illegal: false,
        gameHash: 'timeout-' + String(opts.seed || 0),
        timedOut: true,
      });
    }, hardMs);
  });
  try {
    const outcome = await Promise.race([playOneInner(opts), guard]);
    if (outcome && outcome.timedOut) {
      // NOTE: do NOT try to kill the abandoned game's engines from here. The
      // obvious `process.kill(-process.pid)` would kill the HARNESS itself, and
      // we do not have handles for the children (playOneInner owns them and is
      // still running). Reaping them properly needs playOneInner to register its
      // engines somewhere the timeout path can reach -- that is the real fix and
      // it is deliberately NOT done here rather than done wrongly.
      //
      // Consequence while unpatched: a timed-out game can leak two engine
      // processes (~250 MB with Stockfish's NNUE). `report()` now shows
      // `voidGames` so a leak shows up as a number instead of silent memory loss.
      if (process.env.BATCH_VERBOSE) {
        console.error(`  game ${opts.seed} TIMED OUT after ${hardMs}ms`);
      }
    }
    return outcome;
  } finally {
    clearTimeout(timer);
  }
}

async function playOneInner(opts) {
  // Per-game seed. The engine's opt-in stochastic modes (HumanMode, Variety)
  // derive their randomness from this, so games differ from each other while any
  // ONE game stays reproducible. Without it every game replays identically and
  // the result set is pseudo-replicated: measured 130 rows that were 20 games.
  process.env.GAME_SEED = String(opts.seed || 0);
  const a = await new Engine(opts.engineA, 'A').init();
  const b = await new Engine(opts.engineB, 'B').init();
  const arb = new Arbiter();
  let st = await arb.ask(`fen ${opts.opening}`);
  let plies = 0;
  let result = '1/2';
  let illegal = false;
  const moves = [];

  while (!arb.over(st.status) && plies < opts.maxPlies) {
    const us = (st.side === 'white') === opts.aIsWhite;
    const eng = us ? a : b;
    const limit = us ? opts.limitA : opts.limitB;
    let res = null;
    for (let attempt = 0; attempt < 3 && res === null; attempt++) {
      try { res = await eng.search({ fen: st.fen, ...limit }); }
      catch (e) { /* retry: wrapper occasionally races option injection */ }
    }
    if (!res) { result = 'void'; break; }
    const next = await arb.ask(`push ${res.bestmove}`);
    if (!next.ok) { illegal = true; result = us ? '0-1' : '1-0'; st = { status: 'illegal' }; break; }
    moves.push(res.bestmove);
    st = next;
    plies++;
  }

  if (st.status === 'checkmate') {
    const aMated = (st.side === 'white') === opts.aIsWhite;
    result = aMated ? '0-1' : '1-0';
  } else if (['stalemate', 'insufficient', 'game_over'].includes(st.status)) {
    result = '1/2';
  }

  a.quit(); b.quit(); arb.close();
  // A stable hash of the exact move sequence. Two INDEPENDENT games that produce
  // the same hash played identically, which means the sample contains fewer
  // distinct games than it claims. This engine is deterministic at fixed nodes,
  // so an A-vs-B self-comparison silently degenerates into ~10 distinct games
  // reported as n=200. Recording the hash lets `report` count the real number of
  // distinct games instead of trusting the row count.
  return { result, plies, status: st.status, illegal, gameHash: hashMoves(moves) };
}

function report(tag) {
  const file = path.join(OUTDIR, `${tag}.jsonl`);
  if (!fs.existsSync(file)) { console.log(`no data for ${tag}`); return; }
  const all = fs.readFileSync(file, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l));

  // TIMED-OUT / VOID GAMES ARE NOT DRAWS.
  //
  // The loop below scores `1-0` as a win and anything else as a draw, so a row
  // with result `void` (a wedged engine, or the per-game hard timeout in
  // playOne) was silently counted as half a point. That is the same class of bug
  // as the 200-ply cap, which scored truncated games as draws and inflated this
  // project's baseline by 8 points. Excluded from the score, reported separately.
  const rows = all.filter((r) => r.result === '1-0' || r.result === '0-1' || r.result === '1/2');
  const voidRows = all.length - rows.length;

  let w = 0, l = 0, d = 0, plies = 0;
  for (const r of rows) {
    if (r.result === '1-0') w++; else if (r.result === '0-1') l++; else d++;
    plies += r.plies || 0;
  }
  const n = rows.length;
  const score = (w + d / 2) / Math.max(1, n);
  const se = Math.sqrt(score * (1 - score) / Math.max(1, n));
  // 95% interval on score, and the Elo implied by it
  const lo = Math.max(0.001, score - 1.96 * se);
  const hi = Math.min(0.999, score + 1.96 * se);
  const elo = (s) => (-400 * Math.log10(1 / s - 1));
  const out = {
    tag, games: n, w, l, d,
    score: +(score * 100).toFixed(1),
    ci95: [+(lo * 100).toFixed(1), +(hi * 100).toFixed(1)],
    eloDiff: Math.round(elo(score)),
    eloCI: [Math.round(elo(lo)), Math.round(elo(hi))],
    meanPlies: Math.round(plies / Math.max(1, n)),
  };
  if (voidRows) {
    out.voidGames = voidRows;
    out.warn = `${voidRows} void/timed-out game(s) EXCLUDED from score`;
  }

  // DIAGNOSTICS. These are printed instead of silently producing a valid-looking
  // score, because both of them invalidate the number above and neither shows up
  // in `score`:
  //
  //  - capDraws: games that reached --maxplies and were scored 1/2 no matter what
  //    the position was. If we were winning at the cap, that is a win we threw
  //    away, so the reported score is a LOWER bound and the cap is the bind.
  //  - colour split: if A wins nearly everything as White and loses as Black, the
  //    result is a colour artifact (or a broken opening/colour pairing), not
  //    strength. `jobsFor` used to produce exactly that by confounding the two.
  const cap = rows.length && rows[0].cfg ? rows[0].cfg.maxPlies : null;
  const capDraws = cap ? rows.filter((r) => r.result === '1/2' && r.plies >= cap).length : 0;
  if (capDraws) {
    out.capDraws = capDraws;
    out.capDrawPct = +((capDraws / n) * 100).toFixed(1);
  }
  // DISTINCT GAMES. If this is much smaller than `games`, the rows are not
  // independent samples and the CI above is far too narrow.
  if (rows.every((r) => typeof r.gameHash === 'string')) {
    const distinct = new Set(rows.map((r) => r.gameHash)).size;
    out.distinctGames = distinct;
    if (distinct < n * 0.9) {
      out.warn = `only ${distinct} distinct games among ${n} rows -- rows are NOT independent; CI is too narrow`;
    }
  }

  const haveColour = rows.every((r) => typeof r.aIsWhite === 'boolean');
  if (haveColour) {
    const tally = (asWhite) => {
      let aw = 0, al = 0, ad = 0;
      for (const r of rows) {
        if (r.aIsWhite !== asWhite) continue;
        if (r.result === '1/2') { ad++; continue; }
        if (r.result === '1-0') aw++; else al++;
      }
      const m = aw + al + ad;
      return { n: m, w: aw, d: ad, l: al, pct: m ? +(((aw + ad / 2) / m) * 100).toFixed(1) : 0 };
    };
    out.asWhite = tally(true);
    out.asBlack = tally(false);
    const spread = Math.abs(out.asWhite.pct - out.asBlack.pct);
    if (out.asWhite.n > 0 && out.asBlack.n > 0 && spread > 25) {
      out.warn = (out.warn ? out.warn + ' | ' : '') +
        `colour spread ${spread.toFixed(1)}pts -- check opening/colour pairing`;
    }
  }
  console.log(JSON.stringify(out));
  return out;
}

(async () => {
  const tag = arg('tag', 'run');
  fs.mkdirSync(OUTDIR, { recursive: true });
  const file = path.join(OUTDIR, `${tag}.jsonl`);

  if (has('report')) { report(tag); return; }

  const total = +arg('games', 100);
  const openings = readOpenings(arg('openings', path.join(ROOT, 'openings.epd')));
  const jobs = jobsFor(total, openings);

  // resume: skip indices already recorded
  const done = new Set();
  if (fs.existsSync(file)) {
    for (const line of fs.readFileSync(file, 'utf8').split('\n')) {
      if (!line.trim()) continue;
      try { done.add(JSON.parse(line).g); } catch {}
    }
  }

  const engineA = arg('engine-a', process.env.A || path.join(ROOT, 'engine/target/release/chessbot'));
  const engineB = arg('engine-b', process.env.B || `node ${path.join(ROOT, 'engines/sf-limit.js')} --elo 1320`);
  const nodesA = +arg('nodes-a', 5000);
  const nodesB = +arg('nodes-b', 40000);
  const concurrency = +arg('concurrency', 3);
  // 200 was the old default and it was TRUNCATING a quarter of all games: at
  // 200 the cap draw rate was 25%, and raising it to 400 dropped that to 3.8%.
  // A natural game is short (median 109 plies, p90 272, p95 354), so raising the
  // cap costs almost nothing in wall time -- it only affects the tail it was
  // previously cutting off -- while removing a 25% bias that made every score a
  // LOWER BOUND. Never lower this to save time; shorten games is not what the
  // cap is for.
  const maxPlies = +arg('maxplies', 400);

  const pending = jobs.filter((j) => !done.has(j.g));
  console.error(`tag=${tag} total=${total} done=${done.size} pending=${pending.length}`);
  if (pending.length === 0) { report(tag); return; }

  const deadline = Date.now() + (+arg('seconds', 540)) * 1000;
  let next = 0;
  let finished = 0;
  const stream = fs.createWriteStream(file, { flags: 'a' });

  const worker = async () => {
    while (next < pending.length && Date.now() < deadline) {
      const job = pending[next++];
      const r = await playOne({
        seed: job.g,
        opening: job.opening,
        aIsWhite: job.aIsWhite,
        engineA, engineB,
        limitA: { nodes: nodesA },
        limitB: { nodes: nodesB },
        maxPlies,
      });
      stream.write(
        JSON.stringify({
          g: job.g,
          ...r,
          opening: job.opening,
          aIsWhite: job.aIsWhite,
          cfg: { engineA: path.basename(engineA), engineB, nodesA, nodesB, maxPlies },
        }) + '\n'
      );
      finished++;
      if (finished % 10 === 0) console.error(`  ${finished}/${pending.length} (${done.size + finished} total)`);
    }
  };

  await Promise.all(Array.from({ length: concurrency }, worker));
  await new Promise((res) => stream.end(res));
  console.error(`finished ${finished} this run`);
  report(tag);
  process.exit(0);
})().catch((e) => { console.error(e.message); process.exit(1); });
