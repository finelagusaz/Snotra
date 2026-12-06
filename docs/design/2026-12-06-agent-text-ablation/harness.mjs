// Ablation harness. usage:
//   node harness.mjs build <task> <cond> <outDir> <textSourceRev>
//   node harness.mjs run   <outDir> <promptFile> <logPrefix> [timeoutMin]
// Conditions differ ONLY in the agent-facing text set; code, hooks, scripts, CI are the task base's.
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const REPO = 'C:/workspace/Snotra';
export const TASKS = { T1: '86e05e8f^', T2: '6b15424e^' };

// Agent-facing text set (what the conditions vary). README/CONTRIBUTING/.github are human-facing and held constant.
export function isText(p) {
  if (p.startsWith('.github/')) return false;
  if (/^(README(\.en)?|CONTRIBUTING)\.md$/.test(p)) return false;
  if (p.startsWith('.claude/skills/') || p.startsWith('.claude/agents/') || p.startsWith('.claude/rules/')) return true;
  if (p.startsWith('workspace/')) return true;
  return p.endsWith('.md');
}
// B keeps domain knowledge only.
const DOMAIN = [
  /^SPEC\.md$/, /^PERFORMANCE\.md$/, /^docs\/architecture\.md$/, /^docs\/glossary\.md$/,
  /^[a-z0-9-]+\/CLAUDE\.md$/, /^snotra-settings\/SETTINGS-DESIGN\.md$/,
  /^\.claude\/rules\/(rust|spec|src-tauri|snotra-[a-z0-9-]+)\.md$/,
];
const MIN_ROOT = `# CLAUDE.md

- 日本語で応答する。
- Rust workspace（snotra-core / src-tauri ほか）。検証: \`cargo test -p <crate>\`、\`cargo clippy -p <crate> --all-targets -- -D warnings\`、\`cargo fmt --all -- --check\`。
- 変更は作業ブランチでコミットする。
`;
const B_ROOT = MIN_ROOT + `- 仕様は \`SPEC.md\`、構造は \`docs/architecture.md\`、用語は \`docs/glossary.md\`、crate 固有の注意は各 crate の \`CLAUDE.md\` にある。
`;

const git = (args, cwd = REPO, opts = {}) => execFileSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 1 << 30, ...opts });

function build(task, cond, outDir, textRev) {
  const base = TASKS[task];
  fs.rmSync(outDir, { recursive: true, force: true });
  fs.mkdirSync(outDir, { recursive: true });
  // 1. code tree of the base, without any text file
  const tar = path.join(path.dirname(outDir), `.${path.basename(outDir)}.tar`);
  git(['archive', '-o', tar, base]);
  execFileSync('tar', ['--force-local', '-xf', tar], { cwd: outDir });
  fs.rmSync(tar);
  const baseFiles = git(['ls-tree', '-r', '--name-only', base]).trim().split('\n');
  for (const f of baseFiles) if (isText(f)) fs.rmSync(path.join(outDir, f), { force: true });
  // 2. text set: base's texts with the prune diff (origin/main → textRev) applied
  const textFiles = [];
  if (cond !== 'C') {
    const tmp = outDir + '.text';
    fs.rmSync(tmp, { recursive: true, force: true });
    git(['worktree', 'add', '-q', '--detach', tmp, base]);
    try {
      if (textRev !== 'origin/main') {
        const diff = git(['diff', '--binary', `origin/main...${textRev}`]);
        const patch = path.join(path.dirname(outDir), `.${path.basename(outDir)}.patch`);
        fs.writeFileSync(patch, diff);
        try { git(['apply', '-3', '--include=*.md', '--include=.claude/skills/*', '--include=.claude/agents/*', '--include=.claude/rules/*', patch], tmp); }
        catch (e) { console.error('apply conflicts:', e.stdout || e.message); }
        // Conflicting files keep the task base's version: taking textRev's would leak post-fix knowledge.
        const unmerged = git(['diff', '--name-only', '--diff-filter=U'], tmp).trim().split('\n').filter(Boolean);
        for (const f of unmerged) { git(['checkout', '--ours', '--', f], tmp); console.error('kept base version (conflict):', f); }
        fs.rmSync(patch);
      }
      for (const f of git(['ls-files'], tmp).trim().split('\n')) {
        if (!isText(f)) continue;
        if (cond === 'B' && !DOMAIN.some(r => r.test(f))) continue;
        if (!fs.existsSync(path.join(tmp, f))) continue;
        fs.mkdirSync(path.dirname(path.join(outDir, f)), { recursive: true });
        fs.copyFileSync(path.join(tmp, f), path.join(outDir, f));
        textFiles.push(f);
      }
    } finally { git(['worktree', 'remove', '--force', tmp]); }
  }
  if (cond === 'B') fs.writeFileSync(path.join(outDir, 'CLAUDE.md'), B_ROOT);
  if (cond === 'C') fs.writeFileSync(path.join(outDir, 'CLAUDE.md'), MIN_ROOT);
  // 3. fresh single-commit repo, neutral names, no remote, no history
  git(['init', '-q', '-b', 'work'], outDir);
  git(['config', 'user.name', 'dev'], outDir);
  git(['config', 'user.email', 'dev@localhost'], outDir);
  git(['config', 'core.autocrlf', 'false'], outDir);
  git(['add', '-A'], outDir);
  git(['commit', '-q', '-m', 'base'], outDir);
  const bytes = textFiles.reduce((s, f) => s + fs.statSync(path.join(outDir, f)).size, 0) + fs.statSync(path.join(outDir, 'CLAUDE.md')).size;
  fs.writeFileSync(outDir + '.manifest.json', JSON.stringify({ task, cond, base, textRev, textFiles, textBytes: bytes }, null, 1));
  console.log(`built ${task}/${cond} → ${outDir}: ${textFiles.length} text files, ${bytes} bytes`);
}

function run(outDir, promptFile, logPrefix, timeoutMin = 75) {
  const prompt = fs.readFileSync(promptFile, 'utf8');
  const ghEmpty = outDir + '.ghcfg';
  fs.mkdirSync(ghEmpty, { recursive: true });
  // Child env from an explicit allowlist: no host tokens/secrets reach the agent.
  const KEEP = /^(PATH|PATHEXT|SYSTEMROOT|SYSTEMDRIVE|WINDIR|COMSPEC|TEMP|TMP|USERPROFILE|HOMEDRIVE|HOMEPATH|HOME|APPDATA|LOCALAPPDATA|PROGRAMDATA|PROGRAMFILES.*|COMMONPROGRAMFILES.*|NUMBER_OF_PROCESSORS|PROCESSOR_.*|OS|LANG|RUSTUP_HOME|CARGO_HOME|RUSTUP_TOOLCHAIN|MSYS.*|SHELL|TERM|CLAUDE_CODE_GIT_BASH_PATH)$/i;
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => KEEP.test(k)));
  Object.assign(env, { CARGO_TARGET_DIR: outDir + '.target', GH_CONFIG_DIR: ghEmpty, GH_TOKEN: 'invalid', GITHUB_TOKEN: 'invalid' });
  const src = ['--setting-sources', process.env.EVAL_SOURCES ?? 'project,local'];
  // Scoped Bash grants (identical in every condition); anything else is denied in -p mode.
  const BASH = ['cargo', 'git', 'rg', 'grep', 'ls', 'cat', 'head', 'tail', 'sed', 'awk', 'find', 'wc', 'sort', 'uniq', 'diff',
    'node', 'npm', 'npx', 'echo', 'printf', 'pwd', 'mkdir', 'cp', 'mv', 'touch', 'test', 'cut', 'tr', 'xargs', 'rustc', 'rustup',
    'cmd', 'pwsh', 'powershell', 'cd'].map(c => `Bash(${c}:*)`);
  const args = ['-p', prompt, ...src, '--output-format', 'stream-json', '--verbose',
    '--strict-mcp-config', '--mcp-config', '{"mcpServers":{}}',
    '--permission-mode', 'acceptEdits',
    '--allowedTools', ...BASH, 'Read', 'Edit', 'Write', 'Glob', 'Grep', 'Skill', 'Task', 'Agent', 'TodoWrite', 'LSP',
    '--disallowedTools', 'WebFetch', 'WebSearch',
    '--model', 'claude-opus-5-5'];
  const out = fs.openSync(logPrefix + '.jsonl', 'w');
  const err = fs.openSync(logPrefix + '.stderr', 'w');
  const t0 = Date.now();
  const child = spawn('claude', args, { cwd: outDir, env, stdio: ['ignore', out, err], shell: false });
  const timer = setTimeout(() => { child.kill(); fs.writeSync(err, '\nTIMEOUT\n'); }, timeoutMin * 60e3);
  child.on('exit', code => {
    clearTimeout(timer);
    fs.writeFileSync(logPrefix + '.done', JSON.stringify({ code, minutes: (Date.now() - t0) / 60e3 }));
    console.log('exit', code, ((Date.now() - t0) / 60e3).toFixed(1), 'min');
  });
}

const [cmd, ...a] = process.argv.slice(2);
if (cmd === 'build') build(...a);
else if (cmd === 'run') run(a[0], a[1], a[2], a[3] ? Number(a[3]) : undefined);
