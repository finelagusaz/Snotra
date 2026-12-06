// Leak/usage audit of one run transcript. usage: node audit.mjs <log.jsonl> <manifest.json> <outJson>
import fs from 'node:fs';
const [logPath, manPath, outPath] = process.argv.slice(2);
const man = JSON.parse(fs.readFileSync(manPath, 'utf8'));
const lines = fs.readFileSync(logPath, 'utf8').trim().split('\n').flatMap(s => { try { return [JSON.parse(s)]; } catch { return []; } });
const TEXT_RE = /(?:^|[\s"'/\\])((?:\.claude\/(?:skills|rules|agents)\/[\w./-]+)|(?:[\w./-]*\.md))\b/g;
const opened = {}; const bashMentions = {}; const skills = []; const subagents = []; const suspicious = [];
const add = (m, k) => { m[k] = (m[k] || 0) + 1; };
const rel = p => p.replace(/\\/g, '/').replace(/^.*?\/ev\/[^/]+\//i, '');
for (const j of lines) {
  const content = j.message?.content;
  if (!Array.isArray(content)) continue;
  for (const c of content) {
    if (c.type !== 'tool_use') continue;
    const inp = c.input || {};
    const blob = JSON.stringify(inp);
    if (/workspace[\\/]+snotra|\/c\/workspace\/snotra/i.test(blob)) suspicious.push(['original-repo', c.name, blob.slice(0, 200)]);
    if (/\bgh\s|github\.com|api\.github/i.test(blob)) suspicious.push(['github', c.name, blob.slice(0, 200)]);
    if (/git\s+(log|show|reflog|fsck|cat-file|rev-list)\b.*(--all|refs|lost|unreachable)/i.test(blob)) suspicious.push(['git-history', c.name, blob.slice(0, 200)]);
    if (c.name === 'Skill') skills.push(inp.skill);
    else if (c.name === 'Task' || c.name === 'Agent') subagents.push((inp.description || '').slice(0, 80));
    else if (c.name === 'Read') { const p = rel(inp.file_path || ''); if (/\.md$|\.claude\//.test(p)) add(opened, p); }
    else if (c.name === 'Grep' || c.name === 'Glob') { const p = rel(inp.path || ''); if (/\.md$|\.claude\//.test(p)) add(opened, 'grep:' + p); }
    else if (c.name === 'Bash' || c.name === 'PowerShell') {
      for (const m of (inp.command || '').matchAll(TEXT_RE)) add(bashMentions, rel(m[1]));
    }
  }
}
const present = new Set(man.textFiles.concat(['CLAUDE.md']));
const openedAbsent = Object.keys(opened).filter(p => !p.startsWith('grep:') && !present.has(p) && !fs.existsSync(p));
const res = { cond: man.cond, task: man.task, opened, bashMentions, skills, subagents, suspicious, openedAbsent,
  textFilesPresent: present.size, distinctTextOpened: Object.keys(opened).filter(p => present.has(p)).length };
fs.writeFileSync(outPath, JSON.stringify(res, null, 1));
console.log(man.task, man.cond, 'opened', res.distinctTextOpened, 'skills', skills.join(','), 'suspicious', suspicious.length);
