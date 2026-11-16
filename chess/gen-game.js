#!/usr/bin/env node
// Generate a complete engine-vs-engine game and record every position, so a
// browser can step through it instantly with no engine running client-side.
//
// Output is a JSON file: { meta, plies: [ {fen, board, move, san, eval, ...} ] }
//
//   node chess/gen-game.js [--our-nodes 5000] [--sf-elo 1320] [--out game.json]
const fs = require('fs');
const path = require('path');
const { Engine } = require('./uci');
const { spawn } = require('child_process');

const ARBITER = path.join(__dirname, 'tools/arbiter/target/release/arbiter');
const OUR = path.join(__dirname, 'engine/target/release/chessbot');
const SF = path.join(__dirname, 'engines/stockfish-19');
const SF_LIMIT = path.join(__dirname, 'engines/sf-limit.js');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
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

// Minimal SAN generator: needs disambiguation, so use the arbiter's legal list.
function toSan(board, move, legal, inCheck) {
  if (!move) return '';
  const files = 'abcdefgh';
  const from = move.slice(0, 2);
  const to = move.slice(2, 4);
  const promo = move.length > 4 ? move[4] : null;

  // find piece letter from the board FEN rows
  const rows = board.split('/');
  const sqToIdx = (sq) => {
    const f = files.indexOf(sq[0]);
    const r = 8 - parseInt(sq[1], 10);
    return { f, r };
  };
  const pieceAt = (sq) => {
    const { f, r } = sqToIdx(sq);
    let count = 0;
    for (const ch of rows[r]) {
      if (/[1-8]/.test(ch)) count += +ch;
      else {
        if (count === f) return ch;
        count++;
      }
    }
    return null;
  };
  const p = pieceAt(from);
  const upper = p ? p.toUpperCase() : 'P';
  const isPawn = upper === 'P';
  const capture = pieceAt(to) !== null || (isPawn && from[0] !== to[0]);

  // castling
  if (upper === 'K' && Math.abs(files.indexOf(to[0]) - files.indexOf(from[0])) === 2) {
    const castle = to[0] === 'g' ? 'O-O' : 'O-O-O';
    return castle + (inCheck ? '+' : '');
  }

  let san = '';
  if (!isPawn) {
    san += upper;
    // disambiguation: other same-type pieces that can also reach `to`
    const others = legal.filter((m) => {
      if (m === move) return false;
      if (m.slice(2, 4) !== to) return false;
      const o = pieceAt(m.slice(0, 2));
      return o && o.toUpperCase() === upper;
    });
    if (others.length > 0) {
      const sameFile = others.some((m) => m[0] === from[0]);
      const sameRank = others.some((m) => m[1] === from[1]);
      if (!sameFile) san += from[0];
      else if (!sameRank) san += from[1];
      else san += from;
    }
  } else if (capture) {
    san += from[0];
  }
  if (capture) san += 'x';
  san += to;
  if (promo) san += '=' + promo.toUpperCase();
  if (inCheck) san += '+';
  return san;
}

(async () => {
  const ourNodes = +arg('our-nodes', 5000);
  const sfElo = +arg('sf-elo', 1320);
  const maxPlies = +arg('maxplies', 200);
  const outPath = arg('out', path.join(__dirname, 'public', 'game.json'));
  const ourIsWhite = !process.argv.includes('--our-black');

  const arb = new Arb();
  let st = await arb.ask('startpos');

  const ourCmd = process.env.OUR_ENGINE || OUR;
  const our = await new Engine(ourCmd, 'ours').init();
  const sfSkill = arg('sf-skill', null);
  const sfCmd = sfSkill != null
    ? `node ${SF_LIMIT} --elo ${sfElo} --skill ${sfSkill}`
    : `node ${SF_LIMIT} --elo ${sfElo}`;
  const sf = await new Engine(sfCmd, 'sf').init();

  const plies = [];
  // opening position (ply 0) with Stockfish's assessment
  const ev0 = await sf.search({ fen: st.fen, nodes: 150000 });
  plies.push({
    ply: 0,
    fen: st.fen,
    board: st.board,
    side: st.side,
    move: null,
    san: '',
    status: st.status,
    legal: st.legal,
    evalCp: evalToWhite(ev0, st.side),
    evalText: evalLabel(ev0, st.side),
    by: 'start',
    depth: ev0.depth,
  });

  let ply = 0;
  while (plies[plies.length - 1].legal.length > 0 && ply < maxPlies) {
    const cur = plies[plies.length - 1];
    const whiteToMove = cur.side === 'white';
    const weMove = whiteToMove === ourIsWhite;
    const eng = weMove ? our : sf;

    let res = null;
    for (let attempt = 0; attempt < 4 && res === null; attempt++) {
      try {
        res = await eng.search({
          fen: cur.fen,
          ...(weMove ? { nodes: ourNodes } : { nodes: 200000 }),
        });
      } catch (err) {
        // The sf-limit wrapper occasionally races its option injection and comes
        // back with no move, and uci.js rightly refuses to treat that as a real
        // result. Retry a few times before giving up on the game.
        console.error(`  retry ${attempt + 1}: ${weMove ? 'ours' : 'sf'} at ply ${cur.ply + 1}: ${err.message.slice(0, 60)}`);
      }
    }
    if (res === null || !res.bestmove || res.bestmove === '(none)') {
      console.error(`  giving up at ply ${cur.ply + 1}; ${cur.legal.length} legal moves exist`);
      break;
    }

    const next = await arb.ask(`push ${res.bestmove}`);
    if (!next.ok) {
      console.error(`illegal move ${res.bestmove}`);
      break;
    }
    ply++;

    // Stockfish's view of the resulting position, for the analysis panel
    const ev = await sf.search({ fen: next.fen, nodes: 150000 });

    plies.push({
      ply,
      fen: next.fen,
      board: next.board,
      side: next.side,
      move: res.bestmove,
      san: toSan(cur.board, res.bestmove, cur.legal, next.status === 'check' || next.status === 'checkmate'),
      status: next.status,
      legal: next.legal,
      evalCp: evalToWhite(ev, next.side),
      evalText: evalLabel(ev, next.side),
      by: weMove ? 'ours' : 'sf',
      depth: res.depth,
      nodes: res.nodes,
      ourScore: res.score ?? null,
    });
  }

  our.quit(); sf.quit(); arb.close();

  const last = plies[plies.length - 1];
  let result = '1/2-1/2';
  if (last.status === 'checkmate') {
    // side to move is mated
    const whiteMated = last.side === 'white';
    result = whiteMated ? '0-1' : '1-0';
  }

  const game = {
    meta: {
      ourEngine: 'chessbot + style (restriction 14, structure 6, steadiness 6)',
      ourElo: '~1600',
      opponent: `Stockfish 19 @ ${sfElo} Elo` + (arg('sf-skill', null) != null ? ` (skill ${arg('sf-skill', null)})` : ''),
      ourSide: ourIsWhite ? 'white' : 'black',
      ourNodes,
      result,
      plies: plies.length - 1,
      generated: new Date().toISOString(),
    },
    plies,
  };

  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, JSON.stringify(game, null, 2));
  console.log(`wrote ${outPath}`);
  console.log(`result ${result} in ${plies.length - 1} plies`);
  console.log(`final: ${last.status}`);
  setTimeout(() => process.exit(0), 200);
})().catch((e) => { console.error(e.message); process.exit(1); });

// Stockfish reports from the side to move; convert to white's point of view.
function evalToWhite(r, side) {
  const cp = r.score?.cp != null ? r.score.cp : r.score?.mate != null ? Math.sign(r.score.mate) * 10000 : 0;
  return side === 'white' ? cp : -cp;
}
function evalLabel(r, side) {
  if (r.score?.mate != null) {
    const m = r.score.mate;
    const whiteMate = side === 'white' ? m : -m;
    return `#${Math.abs(whiteMate)} for ${whiteMate > 0 ? 'White' : 'Black'}`;
  }
  // show from white's perspective so the graph is stable
  const cp = r.score?.cp ?? 0;
  const w = side === 'white' ? cp : -cp;
  return (w / 100).toFixed(2);
}
