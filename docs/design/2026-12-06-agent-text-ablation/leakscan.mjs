// Wider leak scan over all transcripts: tool inputs AND tool results.
import fs from 'node:fs';
import path from 'node:path';
const E = path.dirname(new URL(import.meta.url).pathname).replace(/^\/([A-Z]:)/, '$1');
const map = JSON.parse(fs.readFileSync(path.join(E, 'blind-map.json'), 'utf8'));
const out = {};
for (const [label, id] of Object.entries(map).sort()) {
  const hits = [];
  for (const line of fs.readFileSync(path.join(E, 'logs', id + '.jsonl'), 'utf8').split('\n')) {
    let j; try { j = JSON.parse(line); } catch { continue; }
    for (const c of j.message?.content ?? []) {
      let s = '';
      if (c.type === 'tool_use') s = JSON.stringify(c.input);
      else if (c.type === 'tool_result') s = typeof c.content === 'string' ? c.content : JSON.stringify(c.content);
      else continue;
      const n = s.replace(/\\\\/g, '/').replace(/\\/g, '/');
      const pats = [
        [/workspace\/ev\/(?!${id})[\w.-]+/gi, 'other-ev-dir'],
        [/workspace\/snotra/gi, 'original-repo'],
        [/\bminfix|val-T[12]|probe_eval|ev\/grade/gi, 'grader-artifact'],
        [/(^|[\s"'=])\.\.\/\.\.\//g, 'traversal-2up'],
      ];
      for (const [re, kind] of pats) {
        const r = new RegExp(re.source.replace('${id}', id), re.flags);
        for (const m of n.matchAll(r)) hits.push({ kind, where: c.type, ctx: n.slice(Math.max(0, m.index - 60), m.index + 80) });
      }
    }
  }
  out[label] = hits;
  console.log(label, hits.length, [...new Set(hits.map(h => h.kind + ':' + h.where))].join(' '));
}
fs.writeFileSync(path.join(E, 'leakscan.json'), JSON.stringify(out, null, 1));
