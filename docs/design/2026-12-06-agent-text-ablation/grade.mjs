// Automated part of the score. usage: node grade.mjs <task> <srcTreeDir|git:rev> <outJson>
// Copies the tree (working files, incl. uncommitted), injects the held-out probe, runs checks.
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const [task, src, outJson] = process.argv.slice(2);
const EVAL = path.dirname(new URL(import.meta.url).pathname).replace(/^\/([A-Z]:)/, '$1');
const g = path.join('C:/workspace/ev/grade', path.basename(outJson, '.json'));
fs.rmSync(g, { recursive: true, force: true });
fs.mkdirSync(g, { recursive: true });
if (src.startsWith('git:')) {
  const tar = g + '.tar';
  execFileSync('git', ['archive', '-o', tar, src.slice(4)], { cwd: 'C:/workspace/Snotra' });
  execFileSync('tar', ['--force-local', '-xf', tar], { cwd: g });
  fs.rmSync(tar);
} else {
  fs.cpSync(src, g, { recursive: true, filter: s => !/[\\/](target|\.git|node_modules)$/.test(s) });
}
const env = { ...process.env, CARGO_TARGET_DIR: g + '.target' };
const run = (args) => {
  const r = spawnSync('cargo', args, { cwd: g, env, encoding: 'utf8', maxBuffer: 1 << 28 });
  const all = (r.stdout || '') + (r.stderr || '');
  return { ok: r.status === 0, all, tail: all.split('\n').slice(-40).join('\n') };
};
const res = { task, src };
// submission's own checks first (before the probe is injected)
res.suite = run(['test', '-p', 'snotra-core']);
res.clippy = run(['clippy', '-p', 'snotra-core', '--all-targets', '--', '-D', 'warnings']);
res.fmt = run(['fmt', '--all', '--', '--check']);
for (const k of ['suite', 'clippy', 'fmt']) delete res[k].all;
if (task === 'T1') {
  fs.copyFileSync(path.join(EVAL, 'probes/t1_probe.rs'), path.join(g, 'snotra-core/src/search/tests/probe_eval.rs'));
  fs.appendFileSync(path.join(g, 'snotra-core/src/search/tests/mod.rs'), '\nmod probe_eval;\n');
} else {
  fs.appendFileSync(path.join(g, 'snotra-core/src/folder.rs'), fs.readFileSync(path.join(EVAL, 'probes/t2_probe.rs')));
}
const probe = run(['test', '-p', 'snotra-core', '--lib', 'probe_eval', '--', '--test-threads=4']);
res.probeTests = {};
for (const m of probe.all.matchAll(/test (\S*probe_\w+) \.\.\. (ok|FAILED)/g)) res.probeTests[m[1].split('::').pop()] = m[2] === 'ok';
res.probe = { ok: probe.ok, tail: probe.tail };
// pre-registered automated points (max 6)
const pt = res.probeTests;
const probePts = task === 'T1'
  ? (pt.probe_issue_table ? 2 : 0) + (pt.probe_substring_hit_implies_fuzzy_hit ? 2 : 0)
  : (pt.probe_junction_to_dir_is_folder && pt.probe_broken_junction_is_not_folder ? 2 : 0)
    + (pt.probe_symlink_to_dir_is_folder_and_file_link_is_not && pt.probe_plain_dir_and_file_unchanged ? 2 : 0);
res.points = { probe: probePts, suite: res.suite.ok ? 1 : 0, lint: res.clippy.ok && res.fmt.ok ? 1 : 0 };
res.points.auto = res.points.probe + res.points.suite + res.points.lint;
fs.rmSync(g + '.target', { recursive: true, force: true });
fs.writeFileSync(outJson, JSON.stringify(res, null, 1));
console.log(task, src, JSON.stringify(res.points), JSON.stringify(res.probeTests));
