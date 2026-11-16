#!/usr/bin/env node
// PLAYABLE interface: play chess against the bot from a browser.
//
// The existing `server.js` + `public/index.html` only REPLAYS a recorded game
// (it steps through public/game.json). This is different: it holds a live
// position, validates every move through the arbiter, and asks the engine for its
// reply. Nothing is recorded -- you are actually playing it.
//
//   ./chess/play.sh            # then open http://<ip>:8081 on your phone
//   ./chess/play.sh 9000       # custom port
//
// Options via query string, e.g. /?nodes=8000&human=1
//   nodes  - engine strength in nodes per move (default 5000)
//   human  - 1 = engine uses HumanMode (misses quiet threats), for the "human-
//            alike" opponent that the style work was aiming at
//   variety- 0..60, root variety (unpredictability); see chess/VARIETY-RESULTS.md
//   prov   - 1 = Provoke mode (prefer moves that give you bad options)
//   you    - w|b, which side you play (default w)
const http = require('http');
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const { Engine } = require('./uci');

const ROOT = __dirname;
const ARBITER = path.join(ROOT, 'tools/arbiter/target/release/arbiter');
const OURS = path.join(ROOT, 'engine/target/release/chessbot');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}
const PORT = +arg('port', process.argv[2] ? process.argv[2] : 8081);

// ---- arbiter: one process, request/response paired by queue -----------------
class Arb {
  constructor() {
    this.p = spawn(ARBITER, [], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = ''; this.q = [];
    this.p.stdout.setEncoding('utf8');
    this.p.stdout.on('data', (c) => {
      this.buf += c; let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const l = this.buf.slice(0, i); this.buf = this.buf.slice(i + 1);
        const r = this.q.shift(); if (r) r(l);
      }
    });
  }
  ask(cmd) {
    return new Promise((res, rej) => {
      this.q.push((line) => { try { res(JSON.parse(line)); } catch (e) { rej(e); } });
      this.p.stdin.write(cmd + '\n');
    });
  }
}

// One live game. Single-user by design -- it is a play-against-the-bot toy, not a
// server, so global state is honest rather than a hidden bug.
const state = {
  arb: null,
  eng: null,
  fen: 'rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1',
  you: 'w',
  nodes: 5000,
  opts: {},
  history: [],
  lastMove: null,
  thinking: false,
};

async function engineOptions(q) {
  const out = {};
  if (q.get('human') === '1') out.HumanMode = 1;
  const variety = +(q.get('variety') || 0);
  if (variety > 0) out.Variety = variety;
  if (q.get('prov') === '1') out.Provoke = 1;
  return out;
}

async function newEngine(opts) {
  if (state.eng) { try { state.eng.quit(); } catch {} }
  const args = Object.entries(opts).map(([k, v]) => `--set ${k}=${v}`).join(' ');
  const cmd = args
    ? `node ${path.join(ROOT, 'engines/with-options.js')} --engine ${OURS} ${args}`
    : OURS;
  state.eng = await new Engine(cmd, 'bot').init();
  state.opts = opts;
}

async function reset(q) {
  if (state.arb) state.arb.p.kill('SIGKILL');
  state.arb = new Arb();
  state.you = q.get('you') === 'b' ? 'b' : 'w';
  state.nodes = Math.max(1000, Math.min(200000, +(q.get('nodes') || 5000)));
  state.history = [];
  state.lastMove = null;
  state.thinking = false;
  const st = await state.arb.ask('startpos');
  state.fen = st.fen;
  await newEngine(await engineOptions(q));
  return st;
}

async function botMove() {
  const st = await state.arb.ask(`fen ${state.fen}`);
  if (st.status !== 'ongoing' && st.status !== 'check') return null;
  const side = st.side === 'white' ? 'w' : 'b';
  if (side === state.you) return null; // not our turn
  state.thinking = true;
  let r;
  try {
    r = await state.eng.search({ fen: st.fen, nodes: state.nodes });
  } finally {
    state.thinking = false;
  }
  if (!r || !r.bestmove || r.bestmove === '(none)') return null;
  const after = await state.arb.ask(`push ${r.bestmove}`);
  if (!after.ok) return null;
  state.fen = after.fen;
  state.lastMove = r.bestmove;
  state.history.push(r.bestmove);
  return { move: r.bestmove, state: after };
}

const HTML = `<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1">
<title>chessbot</title>
<style>
  :root{--sq:min(11vw,52px);--lt:#eeeed2;--dk:#769656;--sel:#f6f669;--tgt:#f6b669}
  body{margin:0;font:15px system-ui,-apple-system,sans-serif;background:#262421;color:#e8e6e3;
       display:flex;flex-direction:column;align-items:center;padding:10px;gap:10px;-webkit-user-select:none;user-select:none}
  #board{display:grid;grid-template-columns:repeat(8,var(--sq));grid-template-rows:repeat(8,var(--sq));
         border-radius:4px;overflow:hidden;box-shadow:0 4px 24px #0008;touch-action:manipulation}
  .s{display:flex;align-items:center;justify-content:center;font-size:calc(var(--sq)*0.72);cursor:pointer;position:relative}
  .lt{background:var(--lt);color:#2b2b2b}.dk{background:var(--dk);color:#1e1e1e}
  .sel{outline:3px solid var(--sel);outline-offset:-3px}
  .tgt::after{content:"";position:absolute;width:26%;height:26%;border-radius:50%;background:#0004}
  .lastm{box-shadow:inset 0 0 0 3px #f6f66988}
  #status{font-weight:600;min-height:22px;text-align:center}
  #bar{display:flex;gap:8px;flex-wrap:wrap;justify-content:center;font-size:13px}
  button,select{background:#3d3a37;color:#e8e6e3;border:1px solid #555;border-radius:6px;padding:7px 12px;font-size:13px}
  button:active{background:#555}
  #moves{max-width:96vw;font-size:12px;color:#9a9793;word-break:break-word;line-height:1.5;text-align:center}
</style>
<div id="status">loading…</div>
<div id="board"></div>
<div id="bar">
  <button onclick="restart()">New game</button>
  <button onclick="flip()">Flip</button>
  <select id="nodes">
    <option value="2000">easy</option>
    <option value="5000" selected>normal</option>
    <option value="12000">hard</option>
    <option value="30000">brutal</option>
  </select>
  <label><input type="checkbox" id="human"> human-ish</label>
</div>
<div id="moves"></div>
<script>
const P={p:'♟',n:'♞',b:'♝',r:'♜',q:'♛',k:'♚',P:'♙',N:'♘',B:'♗',R:'♖',Q:'♕',K:'♔'};
let S=null, sel=null, flipped=false;
const el=id=>document.getElementById(id);

function parseBoard(boardFen){
  const rows=boardFen.split('/'), grid=[];
  for(const row of rows){
    const line=[];
    for(const ch of row){
      if(ch>='1'&&ch<='8'){for(let i=0;i<+ch;i++)line.push(null);}
      else line.push(ch);
    }
    grid.push(line);
  }
  return grid; // grid[0] = rank 8
}

function render(){
  if(!S)return;
  const g=parseBoard(S.board||'8/8/8/8/8/8/8/8');
  const b=el('board'); b.innerHTML='';
  const ranks=flipped?[...Array(8).keys()]:[...Array(8).keys()].reverse();
  const files=flipped?[...Array(8).keys()].reverse():[...Array(8).keys()];
  for(const r of ranks){
    for(const f of files){
      const piece=g[7-r][f];
      const sq='abcdefgh'[f]+(r+1);
      const d=document.createElement('div');
      d.className='s '+(((r+f)%2)?'dk':'lt');
      if(sel===sq)d.classList.add('sel');
      if(sel&&S.legal&&S.legal.some(m=>m.slice(0,2)===sel&&m.slice(2,4)===sq))d.classList.add('tgt');
      if(S.lastMove&&(S.lastMove.slice(0,2)===sq||S.lastMove.slice(2,4)===sq))d.classList.add('lastm');
      if(piece)d.textContent=P[piece]||piece;
      d.onclick=()=>click(sq);
      b.appendChild(d);
    }
  }
  el('moves').textContent=(S.history||[]).join(' ');
}

async function api(p){ const r=await fetch(p); return r.json(); }

async function click(sq){
  if(!S||S.status!=='ongoing'&&S.status!=='check')return;
  if(sel===null){
    if(S.legal.some(m=>m.slice(0,2)===sq)){sel=sq;render();}
    return;
  }
  const mv=sel+sq;
  const cand=S.legal.filter(m=>m.slice(0,2)===sel&&m.slice(2,4)===sq);
  if(!cand.length){ sel=null; render(); return; }
  let chosen=cand[0];
  if(cand.length>1){ // promotion
    const up=prompt('Promote to (q,r,b,n)?','q')||'q';
    const hit=cand.find(m=>m[4]===up); if(hit)chosen=hit;
  }
  sel=null;
  el('status').textContent='thinking…';
  const r=await api('/move?m='+chosen);
  if(r.error){ el('status').textContent=r.error; return; }
  S=r; render(); updateStatus();
}

function updateStatus(){
  if(!S)return;
  const st=el('status');
  if(S.status==='checkmate') st.textContent = (S.side==='white'?'Black':'White')+' wins by checkmate';
  else if(S.status==='stalemate') st.textContent='Stalemate — draw';
  else if(S.status==='insufficient') st.textContent='Draw — insufficient material';
  else if(S.status==='game_over') st.textContent='Draw';
  else st.textContent = (S.side==='white'?'White':'Black')+' to move'+(S.status==='check'?' — check!':'');
  const youTurn = (S.side==='white'?'w':'b')===(S.you||'w');
  if(youTurn&&(S.status==='ongoing'||S.status==='check')) st.textContent+=' (your move)';
}

async function restart(){
  const q=new URLSearchParams();
  q.set('nodes',el('nodes').value);
  if(el('human').checked)q.set('human','1');
  S=await api('/new?'+q.toString());
  sel=null; render(); updateStatus();
}
function flip(){ flipped=!flipped; render(); }

(async()=>{ await restart(); })();
</script>`;

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, `http://${req.headers.host}`);
  const send = (code, type, body) => {
    res.writeHead(code, { 'Content-Type': type, 'Cache-Control': 'no-store' });
    res.end(body);
  };

  try {
    if (url.pathname === '/') {
      return send(200, 'text/html; charset=utf-8', HTML);
    }

    if (url.pathname === '/new') {
      const st = await reset(url.searchParams);
      // If the bot moves first (you play Black), answer immediately.
      if (state.you === 'b') await botMove();
      const cur = await state.arb.ask(`fen ${state.fen}`);
      return send(200, 'application/json', JSON.stringify({
        ...cur, you: state.you, lastMove: state.lastMove, history: state.history,
      }));
    }

    if (url.pathname === '/move') {
      const mv = url.searchParams.get('m');
      const before = await state.arb.ask(`fen ${state.fen}`);
      if (!before.legal.includes(mv)) {
        return send(200, 'application/json', JSON.stringify({ error: 'illegal move' }));
      }
      const after = await state.arb.ask(`push ${mv}`);
      state.fen = after.fen;
      state.history.push(mv);
      state.lastMove = mv;

      // Bot replies unless the game is over.
      if (after.status === 'ongoing' || after.status === 'check') {
        await botMove();
      }
      const cur = await state.arb.ask(`fen ${state.fen}`);
      return send(200, 'application/json', JSON.stringify({
        ...cur, you: state.you, lastMove: state.lastMove, history: state.history,
      }));
    }

    if (url.pathname === '/state') {
      const cur = await state.arb.ask(`fen ${state.fen}`);
      return send(200, 'application/json', JSON.stringify({
        ...cur, you: state.you, lastMove: state.lastMove, history: state.history,
      }));
    }

    return send(404, 'text/plain', 'not found');
  } catch (e) {
    return send(500, 'application/json', JSON.stringify({ error: e.message }));
  }
});

(async () => {
  await reset(new URLSearchParams());
  server.listen(PORT, () => {
    const nets = require('os').networkInterfaces();
    const ips = [];
    for (const list of Object.values(nets)) {
      for (const n of list || []) {
        if (n.family === 'IPv4' && !n.internal) ips.push(n.address);
      }
    }
    console.log(`chessbot playable on:`);
    console.log(`  http://localhost:${PORT}`);
    for (const ip of ips) console.log(`  http://${ip}:${PORT}   <-- phone, same wifi`);
    console.log(`options: /?nodes=12000&human=1&variety=30&prov=1&you=b`);
  });
})();

process.on('SIGINT', () => {
  try { state.eng && state.eng.quit(); } catch {}
  try { state.arb && state.arb.p.kill('SIGKILL'); } catch {}
  process.exit(0);
});
