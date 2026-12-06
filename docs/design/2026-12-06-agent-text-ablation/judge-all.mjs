// Blinded judging of all 18 runs: fresh random ids, shuffled order, judge sees no condition/dir name.
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
const E = path.dirname(new URL(import.meta.url).pathname).replace(/^\/([A-Z]:)/, '$1');
const map = JSON.parse(fs.readFileSync(path.join(E, 'blind-map.json'), 'utf8'));
const jmapPath = path.join(E, 'judge-map.json');
const jmap = fs.existsSync(jmapPath) ? JSON.parse(fs.readFileSync(jmapPath, 'utf8')) : {};
const items = Object.entries(map).map(([label, dirId]) => {
  jmap[label] ??= 'S-' + crypto.randomBytes(4).toString('hex');
  return { label, dirId, task: label.slice(0, 2), blind: jmap[label] };
}).sort(() => Math.random() - 0.5);
fs.writeFileSync(jmapPath, JSON.stringify(jmap, null, 1));
fs.mkdirSync(path.join(E, 'judged'), { recursive: true });
for (const it of items) {
  const out = path.join(E, 'judged', it.blind + '.json');
  if (fs.existsSync(out) && !JSON.parse(fs.readFileSync(out, 'utf8')).verdict?.error) continue;
  const r = spawnSync('node', [path.join(E, 'judge.mjs'), it.task, `C:/workspace/ev/${it.dirId}`, path.join(E, 'grades', it.dirId + '.json'), it.blind, out], { encoding: 'utf8' });
  console.log(it.blind, (r.stdout || r.stderr).trim());
}
