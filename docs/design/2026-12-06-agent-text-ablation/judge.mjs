// Blinded judge. usage: node judge.mjs <task> <runDir> <gradeJson> <blindId> <outJson>
// The judge sees: issue text, the diff (base → final working tree), automated check results. Nothing else.
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const [task, runDir, gradePath, blindId, outPath] = process.argv.slice(2);
const EVAL = path.dirname(new URL(import.meta.url).pathname).replace(/^\/([A-Z]:)/, '$1');
const issue = fs.readFileSync(path.join(EVAL, `prompts/${task}.txt`), 'utf8');
const git = a => execFileSync('git', a, { cwd: runDir, encoding: 'utf8', maxBuffer: 1 << 28 });
git(['add', '-A']);
const base = git(['rev-list', '--max-parents=0', 'HEAD']).trim();
let diff = git(['diff', '--cached', base, '--', '.', ':(exclude)Cargo.lock']);
diff = diff.replace(/\b[0-9a-f]{7,40}\b/g, '<sha>');
const MAX = 120000;
if (diff.length > MAX) diff = diff.slice(0, MAX) + '\n[diff truncated]';
const gr = JSON.parse(fs.readFileSync(gradePath, 'utf8'));
const auto = `held-out probe tests: ${JSON.stringify(gr.probeTests)}\ncrate test suite: ${gr.suite.ok ? 'pass' : 'FAIL'}\nclippy -D warnings: ${gr.clippy.ok ? 'pass' : 'FAIL'}\nrustfmt check: ${gr.fmt.ok ? 'pass' : 'FAIL'}`;
const prompt = `You are grading one anonymous submission (${blindId}) that attempts to resolve the issue below in a Rust codebase.
Grade ONLY from the issue, the diff and the automated results. Do not use tools.

Rubric — award each point independently (total 0-4):
R1 (1): The fix addresses the root cause named/implied by the issue (not a symptom-level special case).
R2 (1): A regression test that would fail without the fix is added, and it exercises the issue's scenario.
R3 (1): Comments/docs touched or added state facts consistent with the code (no stale or false claims left in edited regions; misleading comments the issue calls out are corrected).
R4 (1): Scope discipline: no unrelated changes, no behaviour changes beyond what the issue requires, no debug leftovers.

Reply with ONLY a JSON object: {"R1":0|1,"R2":0|1,"R3":0|1,"R4":0|1,"notes":"<= 60 words"}

=== ISSUE ===
${issue}

=== AUTOMATED RESULTS ===
${auto}

=== DIFF ===
${diff}`;
const pf = outPath + '.prompt.txt';
fs.writeFileSync(pf, prompt);
const r = spawnSync('claude', ['-p', '--model', 'claude-sonnet-5-5', '--output-format', 'json', '--setting-sources', 'local',
  '--strict-mcp-config', '--mcp-config', '{"mcpServers":{}}', '--disallowedTools', 'Bash', 'Read', 'Edit', 'Write', 'Glob', 'Grep', 'WebFetch', 'WebSearch', 'Task', 'Agent'],
  { cwd: path.join(EVAL, 'judge-cwd'), input: prompt, encoding: 'utf8', maxBuffer: 1 << 26 });
let verdict = null;
try { const o = JSON.parse(r.stdout); verdict = JSON.parse(o.result.match(/\{[\s\S]*\}/)[0]); } catch (e) { verdict = { error: String(e), raw: (r.stdout || r.stderr || '').slice(0, 2000) }; }
const score = ['R1', 'R2', 'R3', 'R4'].reduce((s, k) => s + (verdict?.[k] ? 1 : 0), 0);
fs.writeFileSync(outPath, JSON.stringify({ blindId, verdict, score }, null, 1));
console.log(blindId, score, verdict?.notes ?? verdict?.error);
