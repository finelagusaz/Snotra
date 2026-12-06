// Text-set bytes per revision, using the harness's own isText definition.
import { execFileSync } from 'node:child_process';
import { isText } from './harness.mjs';
const REPO = 'C:/workspace/Snotra';
for (const rev of process.argv.slice(2)) {
  const out = execFileSync('git', ['ls-tree', '-r', '-l', rev], { cwd: REPO, encoding: 'utf8', maxBuffer: 1 << 28 });
  let files = 0, bytes = 0, sp = 0, spb = 0;
  for (const line of out.trim().split('\n')) {
    const m = line.match(/^\S+ blob \S+\s+(\d+)\t(.+)$/);
    if (!m || !isText(m[2])) continue;
    files++; bytes += +m[1];
    if (m[2].startsWith('docs/superpowers/')) { sp++; spb += +m[1]; }
  }
  console.log(`${rev}\t${files} files\t${bytes} B\t(docs/superpowers: ${sp} files, ${spb} B)`);
}
