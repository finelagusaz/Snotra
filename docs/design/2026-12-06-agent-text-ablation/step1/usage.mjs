// Count how often each agent-facing file was actually opened in past transcripts.
// usage: node usage.mjs <transcriptRoot> <inventory.tsv> <out.tsv>
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';

const [root, invPath, outPath] = process.argv.slice(2);
const inv = fs.readFileSync(invPath, 'utf8').trim().split('\n').map(l => l.split('\t')[1]);
const files = [];
(function walk(d) {
  for (const e of fs.readdirSync(d, { withFileTypes: true })) {
    const p = path.join(d, e.name);
    if (e.isDirectory()) walk(p);
    else if (e.name.endsWith('.jsonl')) files.push(p);
  }
})(root);

const norm = s => s.replace(/\\\\/g, '/').replace(/\\/g, '/').toLowerCase();
const counts = Object.fromEntries(inv.map(f => [f, { read: 0, bash: 0, edit: 0, sessions: new Set() }]));
const skillCounts = {};
let minTs = null, maxTs = null;

for (const f of files) {
  const sess = path.basename(f);
  const rl = readline.createInterface({ input: fs.createReadStream(f), crlfDelay: Infinity });
  for await (const line of rl) {
    if (!line.includes('"tool_use"')) continue;
    let j; try { j = JSON.parse(line); } catch { continue; }
    if (j.timestamp) { if (!minTs || j.timestamp < minTs) minTs = j.timestamp; if (!maxTs || j.timestamp > maxTs) maxTs = j.timestamp; }
    const content = j.message?.content;
    if (!Array.isArray(content)) continue;
    for (const c of content) {
      if (c.type !== 'tool_use') continue;
      const inp = c.input || {};
      if (c.name === 'Skill') { const k = inp.skill; skillCounts[k] = (skillCounts[k] || 0) + 1; continue; }
      let kind = null, text = '';
      if (c.name === 'Read') { kind = 'read'; text = inp.file_path || ''; }
      else if (c.name === 'Edit' || c.name === 'Write' || c.name === 'MultiEdit') { kind = 'edit'; text = inp.file_path || ''; }
      else if (c.name === 'Bash' || c.name === 'PowerShell') { kind = 'bash'; text = inp.command || ''; }
      else if (c.name === 'Grep') { kind = 'bash'; text = inp.path || ''; }
      else continue;
      const t = norm(text);
      for (const rel of inv) {
        const r = rel.toLowerCase();
        if (t.endsWith('/' + r) || t.includes('/' + r + ' ') || (kind === 'bash' && t.includes(r))) {
          // avoid root CLAUDE.md matching snotra-core/CLAUDE.md
          if ((r === 'claude.md' || r === 'agents.md' || r === 'spec.md') && !new RegExp(`(^|[\\s"'/])(snotra/)?${r.replace('.', '\\.')}`).test(t.replace(/\/[a-z0-9-]+\/claude\.md/g, ''))) continue;
          counts[rel][kind]++; counts[rel].sessions.add(sess);
        }
      }
    }
  }
}
const rows = inv.map(f => [f, counts[f].read, counts[f].bash, counts[f].edit, counts[f].sessions.size].join('\t'));
fs.writeFileSync(outPath, 'file\tread\tbash\tedit\tsessions\n' + rows.join('\n') + '\n\n# skills\n' +
  Object.entries(skillCounts).sort((a, b) => b[1] - a[1]).map(([k, v]) => `${k}\t${v}`).join('\n') +
  `\n\n# transcripts=${files.length} range=${minTs}..${maxTs}\n`);
console.log('done', files.length, minTs, maxTs);
