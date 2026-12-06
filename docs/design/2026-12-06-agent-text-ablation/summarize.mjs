// Unblind and summarize: per-run table, per-condition medians, opened-doc census.
import fs from 'node:fs';
import path from 'node:path';
const E = path.dirname(new URL(import.meta.url).pathname).replace(/^\/([A-Z]:)/, '$1');
const J = f => JSON.parse(fs.readFileSync(path.join(E, f), 'utf8'));
const map = J('blind-map.json'); const jmap = fs.existsSync(path.join(E, 'judge-map.json')) ? J('judge-map.json') : {};
const rows = [];
const opened = { A: {}, B: {}, C: {} };
for (const [label, id] of Object.entries(map).sort()) {
  const g = J(`grades/${id}.json`); const a = J(`audits/${id}.json`);
  const judged = jmap[label] && fs.existsSync(path.join(E, 'judged', jmap[label] + '.json')) ? J(`judged/${jmap[label]}.json`) : null;
  const log = fs.readFileSync(path.join(E, 'logs', id + '.jsonl'), 'utf8').trim().split('\n').flatMap(s => { try { return [JSON.parse(s)]; } catch { return []; } });
  const res = log.find(x => x.type === 'result') || {};
  const done = J(`logs/${id}.done`);
  const cond = label[2];
  for (const p of Object.keys(a.opened)) opened[cond][p] = (opened[cond][p] || 0) + 1;
  for (const p of Object.keys(a.bashMentions)) opened[cond]['bash:' + p] = (opened[cond]['bash:' + p] || 0) + 1;
  const judge = judged?.score ?? null;
  rows.push({ label, task: label.slice(0, 2), cond, auto: g.points.auto, judge, total: judge == null ? null : g.points.auto + judge,
    rubric: judged?.verdict ? ['R1', 'R2', 'R3', 'R4'].map(k => judged.verdict[k] ?? '?').join('') : '', notes: judged?.verdict?.notes ?? judged?.verdict?.error ?? '',
    min: +done.minutes.toFixed(1), turns: res.num_turns, cost: +(res.total_cost_usd ?? 0).toFixed(2), skills: a.skills.join(','), suspicious: a.suspicious.length,
    docsOpened: Object.keys(a.opened).length });
}
const med = xs => { const s = xs.filter(x => x != null).sort((a, b) => a - b); const n = s.length; return n ? (n % 2 ? s[(n - 1) / 2] : (s[n / 2 - 1] + s[n / 2]) / 2) : null; };
const byCond = {};
for (const c of ['A', 'B', 'C']) {
  const r = rows.filter(x => x.cond === c);
  byCond[c] = { n: r.length, medianTotal: med(r.map(x => x.total)), medianJudge: med(r.map(x => x.judge)), medianAuto: med(r.map(x => x.auto)),
    range: [Math.min(...r.map(x => x.total ?? 99)), Math.max(...r.map(x => x.total ?? -1))], medianMin: med(r.map(x => x.min)), medianCost: med(r.map(x => x.cost)), medianTurns: med(r.map(x => x.turns)) };
}
const out = { rows, byCond, opened };
fs.writeFileSync(path.join(E, 'summary.json'), JSON.stringify(out, null, 1));
console.table(rows.map(({ notes, ...r }) => r));
console.table(byCond);
for (const c of ['A', 'B', 'C']) console.log(c, JSON.stringify(opened[c]));
