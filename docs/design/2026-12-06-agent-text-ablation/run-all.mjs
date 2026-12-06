// Run the 18 replicates (randomized order, concurrency N), then grade + audit each.
// usage: node run-all.mjs <textRev> [concurrency=3] [only=T1A1,...]
import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const E = path.dirname(new URL(import.meta.url).pathname).replace(/^\/([A-Z]:)/, '$1');
const [textRev, concArg, onlyArg] = process.argv.slice(2);
const CONC = Number(concArg || 3);
const only = onlyArg ? new Set(onlyArg.split(',')) : null;
const mapPath = path.join(E, 'blind-map.json'); // run label -> neutral dir id; never shown to the judge
let map = fs.existsSync(mapPath) ? JSON.parse(fs.readFileSync(mapPath, 'utf8')) : {};
const jobs = [];
for (const t of ['T1', 'T2']) for (const c of ['A', 'B', 'C']) for (const r of [1, 2, 3]) {
  const label = `${t}${c}${r}`;
  if (only && !only.has(label)) continue;
  map[label] ??= 'w' + crypto.randomBytes(3).toString('hex');
  jobs.push({ label, t, c, id: map[label] });
}
fs.writeFileSync(mapPath, JSON.stringify(map, null, 1));
jobs.sort(() => Math.random() - 0.5);

const sh = (args) => new Promise(res => {
  const p = spawn('node', args, { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = ''; p.stdout.on('data', d => out += d); p.stderr.on('data', d => out += d);
  p.on('exit', code => res({ code, out }));
});
const log = (s) => { fs.appendFileSync(path.join(E, 'run-all.log'), `${new Date().toISOString()} ${s}\n`); console.log(s); };

async function one(j) {
  const dir = `C:/workspace/ev/${j.id}`;
  const lp = path.join(E, 'logs', j.id);
  if (fs.existsSync(lp + '.done')) { log(`skip ${j.label} (done)`); return; }
  let r = await sh([path.join(E, 'harness.mjs'), 'run', dir, path.join(E, 'prompts', j.t + '.txt'), lp, '75']);
  log(`run ${j.label} ${j.id}: ${r.out.trim()}`);
  r = await sh([path.join(E, 'audit.mjs'), lp + '.jsonl', dir + '.manifest.json', path.join(E, 'audits', j.id + '.json')]);
  log(`audit ${j.label}: ${r.out.trim()}`);
  r = await sh([path.join(E, 'grade.mjs'), j.t, dir, path.join(E, 'grades', j.id + '.json')]);
  log(`grade ${j.label}: ${r.out.trim().split('\n').pop()}`);
  fs.rmSync(dir + '.target', { recursive: true, force: true });
}
fs.mkdirSync(path.join(E, 'audits'), { recursive: true });
// builds are serial: they share the source repo's worktree list
for (const j of jobs) {
  if (fs.existsSync(path.join(E, 'logs', j.id + '.done'))) continue;
  const r = await sh([path.join(E, 'harness.mjs'), 'build', j.t, j.c, `C:/workspace/ev/${j.id}`, textRev]);
  log(`build ${j.label} ${j.id}: ${r.out.trim().split('\n').pop()}`);
  if (r.code !== 0) { log(r.out); process.exit(1); }
}
const queue = [...jobs];
await Promise.all(Array.from({ length: CONC }, async () => { while (queue.length) await one(queue.shift()); }));
log('all done');
