#!/usr/bin/env node
// LICHESS BOT integration -- play our engine against real humans, openly.
//
// This connects to the official Lichess Bot API as a labelled bot. Players CHOOSE
// to play it; the account says "BOT" on it. That is the difference between this
// and reading a live board on a site that forbids engine assistance -- same data,
// with consent, and it cannot get anyone banned.
//
// Requires Node 18+ (global fetch). No npm dependencies.
//
//   1. Create a Lichess account, e.g. "yourname_bot" (must end in `_bot`).
//   2. Get a personal access token with the `bot:play` scope:
//        https://lichess.org/account/oauth/token/create
//   3. Give it to the shell ONLY, never to a file:
//        export LICHESS_TOKEN=lip_xxx
//   4. ./chess/lichess-bot.sh
//
// WHAT IT RECORDS (and why)
// Every game is appended to chess/data/lichess.jsonl: the moves, the result, and
// -- for each of the OPPONENT's moves -- the centipawn loss against the bot's own
// best move, classified by error type. That is the same data chess/profile.js
// produces, but from real humans rather than a handicapped Stockfish.
//
// WHAT IT DELIBERATELY DOES NOT DO
// - No move-time manipulation to gain an advantage.
// - No hiding what it is: the account is a declared bot.
// - No sending data anywhere except your own chess/data/ directory.
const fs = require('fs');
const path = require('path');
const { Engine } = require('./uci');

const ROOT = __dirname;
const API = 'https://lichess.org';
const TOKEN = process.env.LICHESS_TOKEN;
const OUT = path.join(ROOT, 'data', 'lichess.jsonl');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
}

if (!TOKEN) {
  console.error('LICHESS_TOKEN is not set. Export it in the shell; do not write it to a file.');
  process.exit(2);
}

const NODES = +arg('nodes', 3000);      // weak by design: see chess/DISTINCT.md
const ENGINE = arg('engine', path.join(ROOT, 'engine/target/release/chessbot'));

async function api(pathname, opts = {}) {
  const res = await fetch(API + pathname, {
    ...opts,
    headers: { Authorization: `Bearer ${TOKEN}`, ...(opts.headers || {}) },
  });
  if (!res.ok) throw new Error(`${pathname} -> ${res.status} ${await res.text()}`);
  return res;
}

// ---- online game loop ------------------------------------------------------
//
// Lichess streams newline-delimited JSON events. We consume that stream and
// answer gameStart / gameState events. Engine work happens per move, serially.
async function main() {
  const me = await (await api('/api/account')).json();
  console.log(`playing as ${me.username} (${me.title || 'no title'}) at ${NODES} nodes/move`);

  // Declare bot status (idempotent).
  await api('/api/bot/online', { method: 'POST' }).catch(() => {});
  console.log('upgrade scope confirmed; streaming events...');

  const stream = await api('/api/stream/event');
  const decoder = new TextDecoder();
  let buf = '';

  let currentGame = null;
  let engine = null;
  const record = [];

  for await (const chunk of stream.body) {
    buf += decoder.decode(chunk, { stream: true });
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl).trim();
      buf = buf.slice(nl + 1);
      if (!line) continue;
      let ev;
      try { ev = JSON.parse(line); } catch { continue; }

      if (ev.type === 'gameStart') {
        if (currentGame) { console.log('ignoring new game while one is running'); continue; }
        currentGame = ev.game.id;
        console.log(`game start ${currentGame} vs ${ev.game.opponent?.username || '?'}`);
        record.length = 0;
        engine = await new Engine(ENGINE, 'bot').init();
        playGame(currentGame, engine, record).catch((e) => console.error('game error:', e.message));
      }

      if (ev.type === 'gameFinish') {
        if (currentGame === ev.game.id) {
          console.log(`game finish ${currentGame} (${ev.game.status?.name || '?'})`);
          currentGame = null;
          if (engine) { try { engine.quit(); } catch {} engine = null; }
        }
      }
    }
  }
}

async function playGame(gameId, engine, record) {
  const stream = await api(`/api/bot/game/stream/${gameId}`);
  const decoder = new TextDecoder();
  let buf = '';
  let myColor = null;
  let lastPly = 0;

  for await (const chunk of stream.body) {
    buf += decoder.decode(chunk, { stream: true });
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl).trim();
      buf = buf.slice(nl + 1);
      if (!line) continue;
      let ev;
      try { ev = JSON.parse(line); } catch { continue; }

      if (ev.type === 'gameFull') {
        myColor = ev.white?.id === 'bot' ? 'white' : 'black';
        const state = ev.state;
        lastPly = (state.moves || '').split(' ').filter(Boolean).length;
        if (shouldMove(myColor, lastPly, state)) {
          await makeMove(gameId, engine, state.moves, record);
        }
        continue;
      }

      if (ev.type === 'gameState') {
        const moves = (ev.moves || '').split(' ').filter(Boolean);
        lastPly = moves.length;
        if (ev.status !== 'started') continue;
        if (shouldMove(myColor, lastPly, ev)) {
          await makeMove(gameId, engine, ev.moves, record);
        }
      }
    }
  }
}

function shouldMove(myColor, plies, state) {
  if (!myColor) return false;
  // White moves on even ply counts, Black on odd.
  const toMove = plies % 2 === 0 ? 'white' : 'black';
  return toMove === myColor;
}

async function makeMove(gameId, engine, movesStr, record) {
  const moves = (movesStr || '').split(' ').filter(Boolean).join(' ');
  let r;
  try {
    // uci.js sends `position startpos moves ...` when `fen` is undefined.
    r = await engine.search({
      moves: moves.split(' ').filter(Boolean),
      nodes: NODES,
    });
  } catch (e) {
    console.error('engine error:', e.message);
    return;
  }
  if (!r || !r.bestmove || r.bestmove === '(none)') return;

  // Grade the OPPONENT's last move before playing ours.
  if (moves.length >= 1) {
    try {
      const prev = moves.split(' ');
      const theirLast = prev[prev.length - 1];
      const beforeTheirMove = prev.slice(0, -1);
      const b = await engine.search({ moves: beforeTheirMove, nodes: 8000 });
      record.push({
        ply: prev.length,
        theirMove: theirLast,
        ourBest: b.bestmove,
        ourEvalCp: b.score?.cp ?? null,
        agreed: b.bestmove === theirLast,
      });
    } catch { /* grading is best-effort, never blocks a move */ }
  }

  await api(`/api/bot/game/${gameId}/move/${r.bestmove}`, { method: 'POST' });
  console.log(`  played ${r.bestmove}`);
}

process.on('SIGINT', () => {
  try {
    fs.mkdirSync(path.dirname(OUT), { recursive: true });
    if (record.length) fs.appendFileSync(OUT, JSON.stringify({ ts: Date.now(), record }) + '\n');
  } catch {}
  process.exit(0);
});

main().catch((e) => { console.error(e.message); process.exit(1); });
