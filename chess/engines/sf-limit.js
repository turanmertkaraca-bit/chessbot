#!/usr/bin/env node
// Wrapper: launches Stockfish with a strength limit, so it can be used as a
// calibrated opponent. Stockfish's UCI_Elo range is 1320..3190.
//
//   node chess/engines/sf-limit.js --elo 1400 [--engine path]
const path = require('path');
const { spawn } = require('child_process');

const argv = process.argv.slice(2);
const get = (name, fallback) => {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 ? argv[i + 1] : fallback;
};

const enginePath = get('engine', path.join(__dirname, 'stockfish-19'));
let elo = parseInt(get('elo', '1320'), 10);
const skill = get('skill', null);

elo = Math.max(1320, Math.min(3190, elo));

const sf = spawn(enginePath, [], { stdio: ['pipe', 'pipe', 'inherit'] });

// Intercept the client's stream so we can inject limit options before search.
process.stdin.setEncoding('utf8');
let buf = '';
process.stdin.on('data', (chunk) => {
  buf += chunk;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    const trimmed = line.trim();

    if (trimmed === 'uci') {
      // Relay Stockfish's identity, then add our limiting options.
      sf.stdin.write('uci\n');
      continue;
    }
    if (trimmed === 'isready') {
      sf.stdin.write('isready\n');
      continue;
    }
    if (trimmed.startsWith('setoption')) {
      // Let explicit client options win.
      sf.stdin.write(line + '\n');
      continue;
    }
    if (trimmed.startsWith('go')) {
      sf.stdin.write('setoption name UCI_LimitStrength value true\n');
      sf.stdin.write(`setoption name UCI_Elo value ${elo}\n`);
      if (skill !== null) sf.stdin.write(`setoption name Skill Level value ${skill}\n`);
      sf.stdin.write('isready\n');
      sf.stdin.write(line + '\n');
      continue;
    }
    sf.stdin.write(line + '\n');
    if (trimmed === 'quit') break;
  }
});

sf.stdout.setEncoding('utf8');
let obuf = '';
sf.stdout.on('data', (chunk) => {
  obuf += chunk;
  let i;
  while ((i = obuf.indexOf('\n')) >= 0) {
    const line = obuf.slice(0, i);
    obuf = obuf.slice(i + 1);
    process.stdout.write(line + '\n');
  }
});

process.stdin.on('end', () => { try { sf.stdin.end(); } catch {} });

// Never leave the real engine behind: if we are killed, take it with us.
const die = () => { try { sf.kill('SIGKILL'); } catch {} process.exit(0); };
process.on('SIGTERM', die);
process.on('SIGINT', die);
process.on('SIGHUP', die);
process.on('exit', () => { try { sf.kill('SIGKILL'); } catch {} });
sf.on('exit', () => process.exit(0));
