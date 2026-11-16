// Minimal UCI client. Spawns an engine, sends commands, parses info lines.
const { spawn } = require('child_process');

class Engine {
  // `cmd` may be a plain path, or a path plus arguments
  // ("chess/engines/sf-limit.js --elo 1320"). Executables with a shebang run
  // directly; anything else must be a binary.
  constructor(cmd, name = cmd) {
    this.name = name;
    const parts = String(cmd).split(/\s+/).filter(Boolean);
    const bin = parts[0];
    const args = parts.slice(1);
    this.proc = spawn(bin, args, { stdio: ['pipe', 'pipe', 'pipe'] });
    this.proc.stderr.resume();
    this.buf = '';
    this.lines = [];
    this.waiters = [];
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (chunk) => {
      this.buf += chunk;
      let i;
      while ((i = this.buf.indexOf('\n')) >= 0) {
        const line = this.buf.slice(0, i).trim();
        this.buf = this.buf.slice(i + 1);
        if (line) this.lines.push(line);
      }
      this.pump();
    });
  }

  pump() {
    for (let w = 0; w < this.waiters.length; w++) {
      const waiter = this.waiters[w];
      for (let i = 0; i < this.lines.length; i++) {
        if (waiter.test(this.lines[i])) {
          const matched = this.lines.slice(0, i + 1);
          this.lines = this.lines.slice(i + 1);
          this.waiters.splice(w, 1);
          waiter.resolve(matched);
          w--;
          break;
        }
      }
    }
  }

  // Resolves with all lines up to and including the first one matching `test`.
  readUntil(test, timeoutMs = 30000) {
    return new Promise((resolve, reject) => {
      const waiter = { test, resolve, reject };
      this.waiters.push(waiter);
      const timer = setTimeout(() => {
        const idx = this.waiters.indexOf(waiter);
        if (idx >= 0) this.waiters.splice(idx, 1);
        reject(new Error(`${this.name}: timeout waiting for ${test}`));
      }, timeoutMs);
      const done = waiter.resolve;
      waiter.resolve = (lines) => { clearTimeout(timer); done(lines); };
      this.pump();
    });
  }

  send(cmd) { this.proc.stdin.write(cmd + '\n'); }
  async cmd(cmd) { this.send(cmd); }

  async init() {
    this.send('uci');
    await this.readUntil((l) => l === 'uciok');
    this.send('isready');
    await this.readUntil((l) => l === 'readyok');
    return this;
  }

  async setOption(name, value) {
    this.send(`setoption name ${name} value ${value}`);
  }

  // Returns { bestmove, depth, seldepth, score, nodes, nps, time, pv }
  async search({ fen, moves = [], depth, nodes, movetime }) {
    const pos = fen
      ? `position fen ${fen}${moves.length ? ' moves ' + moves.join(' ') : ''}`
      : `position startpos${moves.length ? ' moves ' + moves.join(' ') : ''}`;
    this.send(pos);
    this.send('isready');
    await this.readUntil((l) => l === 'readyok');

    let go = 'go';
    if (depth) go += ` depth ${depth}`;
    if (nodes) go += ` nodes ${nodes}`;
    if (movetime) go += ` movetime ${movetime}`;
    this.send(go);

    const lines = await this.readUntil((l) => l.startsWith('bestmove'), 600000);
    const result = parseSearch(lines);

    // REJECT A DEGENERATE RESULT RATHER THAN RETURNING IT.
    //
    // The BUG-1 race (sending `quit` while `go` is still searching) makes an
    // engine emit a default bestmove with `depth 1 ... nodes 0 ... score cp 0`.
    // Stockfish prints `a2a3` regardless of the position in that state. The old
    // code accepted it silently, so a corrupt measurement looked like a real one
    // — and it made a subagent's correct work look fabricated.
    //
    // A search that consumed no nodes tells us nothing, so treat it as a failed
    // measurement instead of a data point. `nodes === 0` is the tell: even a
    // genuinely forced move inspects at least one node.
    //
    // `nodes === 0` alone is NOT proof of the race: a genuine `go nodes 1` can
    // consume zero internal nodes before returning its seeded move, and some
    // engines omit the node count on a shallow line. The reliable tell is the
    // COMBINATION a raced search produces — no depth progress, no nodes, and a
    // neutral score. Requiring all three avoids rejecting honest tiny-budget
    // searches while still catching the corruption.
    const raced =
      result.nodes === 0 &&
      result.depth <= 1 &&
      result.score !== null &&
      result.score.cp === 0;
    if (raced) {
      throw new Error(
        `${this.name}: degenerate search (0 nodes, depth ${result.depth}, cp 0, ` +
          `bestmove=${result.bestmove}). This is the \`quit\`-racing-\`go\` symptom: ` +
          `results are meaningless. Drive engines through this client, never ` +
          `through a raw shell pipe.`
      );
    }
    if (!result.bestmove || result.bestmove === '(none)') {
      // A real terminal position legitimately yields `(none)`; anything else is a
      // bug in the engine or a corrupted search. Distinguish them for the caller.
      const err = new Error(
        `${this.name}: engine returned no move (bestmove=${result.bestmove || 'missing'})`
      );
      err.bestmove = result.bestmove;
      err.terminal = result.bestmove === '(none)';
      throw err;
    }
    return result;
  }

  quit() {
    // Always reap the child: leaving engine processes alive leaks hundreds of MB
    // (Stockfish loads a ~109 MB NNUE network) and starves later matches.
    try { this.send('quit'); } catch {}
    try { this.proc.stdin.end(); } catch {}
    const child = this.proc;
    setTimeout(() => { try { child.kill('SIGKILL'); } catch {} }, 300);
  }
}

function parseSearch(lines) {
  const out = { bestmove: null, depth: 0, seldepth: 0, score: null, nodes: 0, nps: 0, time: 0, pv: [] };
  for (const line of lines) {
    if (line.startsWith('bestmove')) {
      out.bestmove = line.split(/\s+/)[1];
      const ponder = line.match(/\bponder\s+(\S+)/);
      if (ponder) out.ponder = ponder[1];
      continue;
    }
    if (!line.startsWith('info ')) continue;
    const t = line.split(/\s+/);
    for (let i = 1; i < t.length; i++) {
      switch (t[i]) {
        case 'depth': out.depth = +t[++i]; break;
        case 'seldepth': out.seldepth = +t[++i]; break;
        case 'nodes': out.nodes = +t[++i]; break;
        case 'nps': out.nps = +t[++i]; break;
        case 'time': out.time = +t[++i]; break;
        case 'score':
          if (t[i + 1] === 'cp') out.score = { cp: +t[i + 2] };
          else if (t[i + 1] === 'mate') out.score = { mate: +t[i + 2] };
          i += 2;
          break;
        case 'pv': out.pv = t.slice(i + 1); i = t.length; break;
      }
    }
  }
  return out;
}

module.exports = { Engine, parseSearch };
