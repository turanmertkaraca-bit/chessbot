#!/usr/bin/env node
// Engine-vs-engine match runner with a rules arbiter (shakmaty via chess/tools/arbiter).
//
// Both engines are asked for moves; every move is validated for legality and all
// game-over conditions (mate, stalemate, insufficient material) are detected by the
// arbiter, not by the engines. Openings come from an EPD/PGN-lite file, one FEN per
// line; each opening is played twice with colours reversed.
//
//   node chess/match.js --a chess/engines/stockfish-19 --b ./my-engine \
//        --movetime 100 --openings chess/openings.epd --concurrency 4
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const { Engine } = require('./uci');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const STARTPOS = 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1';

// One FEN per line. Blank lines and `#` comments are skipped; a FEN must have at
// least board + side + castling + ep (4 fields).
function readOpenings(file) {
  return fs
    .readFileSync(file, 'utf8')
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith('#'))
    .filter((l) => l.split(/\s+/).length >= 4);
}

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
}
const flag = (name) => process.argv.includes(`--${name}`);

class Arbiter {
  constructor() {
    this.proc = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = '';
    this.queue = [];
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (chunk) => {
      this.buf += chunk;
      let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i);
        this.buf = this.buf.slice(i + 1);
        const resolve = this.queue.shift();
        if (resolve) resolve(JSON.parse(line));
      }
    });
  }
  ask(cmd) {
    return new Promise((resolve) => {
      this.queue.push(resolve);
      this.proc.stdin.write(cmd + '\n');
    });
  }
  gameOver(status) {
    return status === 'checkmate' || status === 'stalemate' || status === 'insufficient' || status === 'game_over';
  }
  close() { try { this.proc.stdin.write('quit\n'); } catch {} }
}

// Score an engine against a pool of positions at fixed depth: mean centipawn loss
// vs the reference engine's move, measured by re-searching the resulting position.
async function cplCmd() {
  const enginePath = arg('engine');
  const refPath = arg('ref', 'chess/engines/stockfish-19');
  const file = arg('positions');
  const depth = +arg('depth', 14);
  const refDepth = +arg('refdepth', 16);
  if (!enginePath || !file) throw new Error('cpl needs --engine and --positions');

  const positions = fs
    .readFileSync(file, 'utf8')
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith('#'));

  const e = await new Engine(enginePath, 'E').init();
  const ref = await new Engine(refPath, 'R').init();
  const arb = new Arbiter();

  const inCp = (r) => (r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0);

  let total = 0, n = 0, illegal = 0;
  for (const fen of positions) {
    const st = await arb.ask(`fen ${fen}`);
    if (!st.ok) { console.error(`bad fen: ${fen}`); continue; }
    const best = await ref.search({ fen: st.fen, depth: refDepth });
    const mine = await e.search({ fen: st.fen, depth });
    if (!best.bestmove || !mine.bestmove) continue;

    const after = async (uci) => {
      await arb.ask(`fen ${st.fen}`); // reset
      const p = await arb.ask(`push ${uci}`);
      if (!p.ok) return null;
      const r = await ref.search({ fen: p.fen, depth: refDepth - 2 });
      // Search scores are from the side-to-move's point of view, which after the
      // move is the opponent; negate to get the mover's point of view.
      return -inCp(r);
    };

    const mineVal = await after(mine.bestmove);
    if (mineVal == null) { illegal++; console.error(`illegal move ${mine.bestmove} in ${fen}`); continue; }
    const bestVal = (await after(best.bestmove)) ?? mineVal;

    // Loss = how much worse the engine's move is than the reference move.
    total += Math.max(0, bestVal - mineVal);
    n++;
  }
  e.quit(); ref.quit(); arb.close();
  const acpl = total / Math.max(1, n);
  console.log(`${n} positions, ACPL=${acpl.toFixed(1)} cp${illegal ? `, illegal moves: ${illegal}` : ''}`);
  return acpl;
}

async function matchCmd() {
  const aPath = arg('a', 'chess/engines/stockfish-19');
  const bPath = arg('b');
  if (!bPath) throw new Error('match needs --b <engine>');
  const movetime = +arg('movetime', 100);
  const nodes = arg('nodes') ? +arg('nodes') : 0;
  const depth = arg('depth') ? +arg('depth') : 0;
  const maxPlies = +arg('maxplies', 300);
  const openingFile = arg('openings');
  const concurrency = +arg('concurrency', 1);

  const openings = openingFile ? readOpenings(openingFile) : [STARTPOS];
  if (openings.length === 0) throw new Error(`no usable openings in ${openingFile}`);

  // Each opening twice with colours swapped.
  const jobs = [];
  for (const fen of openings) {
    jobs.push({ fen, aIsWhite: true });
    jobs.push({ fen, aIsWhite: false });
  }

  const results = [];
  const runOne = async (job, idx) => {
    const a = await new Engine(aPath, `A${idx}`).init();
    const b = await new Engine(bPath, `B${idx}`).init();
    const arb = new Arbiter();
    let st = await arb.ask(`fen ${job.fen}`);
    if (!st.ok) { a.quit(); b.quit(); arb.close(); return { result: 'void', plies: 0 }; }

    let plies = 0;
    let result = '1/2';
    while (!arb.gameOver(st.status) && plies < maxPlies) {
      const whiteToMove = st.side === 'white';
      const engine = whiteToMove === job.aIsWhite ? a : b;
      const limit = nodes ? { nodes } : depth ? { depth } : { movetime };
      const res = await engine.search({ fen: st.fen, ...limit });
      if (!res.bestmove || res.bestmove === '(none)') break;
      st = await arb.ask(`push ${res.bestmove}`);
      if (!st.ok) {
        // Engine emitted an illegal move: it loses.
        console.error(`  illegal ${res.bestmove} by ${engine.name}: ${st.error}`);
        result = engine === a ? '0-1' : '1-0';
        st = { status: 'game_over' };
        break;
      }
      plies++;
    }
    if (!arb.gameOver(st.status) && plies >= maxPlies) result = '1/2';
    else if (st.status === 'checkmate') {
      // Side to move is mated.
      const aMated = (st.side === 'white') === job.aIsWhite;
      result = aMated ? '0-1' : '1-0';
    } else if (st.status === 'stalemate' || st.status === 'insufficient' || st.status === 'game_over') {
      result = '1/2';
    }
    a.quit(); b.quit(); arb.close();
    return { result, plies, fen: st.fen, status: st.status };
  };

  let next = 0;
  const worker = async () => {
    while (next < jobs.length) {
      const idx = next++;
      const r = await runOne(jobs[idx], idx);
      results[idx] = r;
      console.log(`game ${idx + 1}/${jobs.length}: ${r.result} (${r.plies} plies, ${r.status || r.result})`);
    }
  };
  await Promise.all(Array.from({ length: concurrency }, worker));

  let w = 0, l = 0, d = 0;
  for (const r of results) {
    if (r.result === '1-0') w++;
    else if (r.result === '0-1') l++;
    else d++;
  }
  const score = (w + d / 2) / Math.max(1, w + l + d);
  const elo = score > 0 && score < 1 ? (-400 * Math.log10(1 / score - 1)).toFixed(1) : 'n/a';
  console.log(`\nA=${path.basename(aPath)} vs B=${path.basename(bPath)}`);
  console.log(`A wins ${w}, losses ${l}, draws ${d}  score=${(score * 100).toFixed(1)}%  elo_diff(A-B)=${elo}`);
}

(async () => {
  if (flag('cpl')) return cplCmd();
  await matchCmd();
})().catch((err) => { console.error(err.message); process.exit(1); });
