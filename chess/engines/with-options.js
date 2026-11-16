#!/usr/bin/env node
// Generic UCI option injector. Wraps any UCI engine and forces `setoption`
// values before every `go`, so the existing harness (ladder.js, match.js,
// positional.js) can drive a configured engine without knowing about options.
//
//   node chess/engines/with-options.js --engine <path> --set "StyleRestriction=14" --set "StyleStructure=6"
const path = require('path');
const { spawn } = require('child_process');

const argv = process.argv.slice(2);
function arg(name, fallback) {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 ? argv[i + 1] : fallback;
}
const opts = [];
for (let i = 0; i < argv.length; i++) {
  if (argv[i] === '--set') opts.push(argv[i + 1]);
}

const enginePath = arg('engine', path.join(__dirname, '..', 'engine/target/release/chessbot'));
const child = spawn(enginePath, [], { stdio: ['pipe', 'pipe', 'inherit'] });

function applyOptions(stream) {
  for (const o of opts) {
    if (!o) continue;
    const eq = o.indexOf('=');
    if (eq < 0) continue;
    const name = o.slice(0, eq);
    const value = o.slice(eq + 1);
    stream.write(`setoption name ${name} value ${value}\n`);
  }
}

process.stdin.setEncoding('utf8');
let buf = '';
process.stdin.on('data', (chunk) => {
  buf += chunk;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    const t = line.trim();
    if (t === 'uci') {
      child.stdin.write('uci\n');
    } else if (t === 'isready') {
      child.stdin.write('isready\n');
    } else if (t.startsWith('setoption')) {
      child.stdin.write(line + '\n'); // explicit client option wins
    } else if (t.startsWith('go')) {
      applyOptions(child.stdin);
      child.stdin.write('isready\n');
      child.stdin.write(line + '\n');
    } else {
      child.stdin.write(line + '\n');
      if (t === 'quit') break;
    }
  }
});

child.stdout.setEncoding('utf8');
let obuf = '';
child.stdout.on('data', (c) => {
  obuf += c;
  let i;
  while ((i = obuf.indexOf('\n')) >= 0) {
    const line = obuf.slice(0, i);
    obuf = obuf.slice(i + 1);
    process.stdout.write(line + '\n');
  }
});

process.stdin.on('end', () => { try { child.stdin.end(); } catch {} });
const die = () => { try { child.kill('SIGKILL'); } catch {} process.exit(0); };
process.on('SIGTERM', die);
process.on('SIGINT', die);
process.on('exit', () => { try { child.kill('SIGKILL'); } catch {} });
child.on('exit', () => process.exit(0));
