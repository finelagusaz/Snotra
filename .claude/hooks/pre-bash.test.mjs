import { afterAll, describe, it, expect, vi } from "vitest";
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { mkdtempSync as mkdtempRaw, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import {
  TARGET_TOOLS,
  tokenStart,
  GH_PR_CREATE,
  unquotedView,
  ghPrCreateSites,
  GIT_PUSH,
  hasSafeChain,
  decide,
  readGitState,
  countUnchecked,
  readPlanState,
  judgeSummary,
  readVerifyState,
  verifiedSummaryState,
  segmentEnd,
  gitSegments,
  usesHeredoc,
  usesBackslashPath,
  needsPyEncoding,
  usesNoVerify,
  pullWithoutFfOnly,
  discardsUncommitted,
  removesWorkspace,
  mergesPrByHand,
  rebasesBranch,
  diffsMainTwoTrees,
  logsMainSymmetric,
  judgeCommandShape,
  GIT_TIMEOUT_MS,
  VERIFY_GIT_TIMEOUT_MS,
} from "./pre-bash.mjs";
import { mainRoot, summaryPathFor } from "../../scripts/verify-tree.mjs";

// CI は ubuntu と windows の両方でこのテストを走らせる（#509。job は `.github/workflows/ci.yml`）。どちらでも
// 落ちないよう、OS 依存のリテラルパスを書かず path.join / tmpdir から組み立てる。

// 作った一時ディレクトリは、最後にまとめて消す。消さないと 1 回の実行で数十個の git リポジトリが
// %TEMP% に残り、開発機の索引（`index.bin`）の 3 割を占めていた。
const TMP = [];
const mkdtempSync = (prefix) => {
  const dir = mkdtempRaw(prefix);
  TMP.push(dir);
  return dir;
};
afterAll(() => {
  for (const dir of TMP) rmSync(dir, { recursive: true, force: true });
});

/** upstream 設定済み・未 push なし＝安全な状態 */
const CLEAN = () => ({ ok: true, upstream: "origin/feat", unpushed: false });
/** upstream 未設定 */
const NO_UPSTREAM = () => ({ ok: true, upstream: null, unpushed: false });
/** 未 push コミットあり */
const UNPUSHED = () => ({ ok: true, upstream: "origin/feat", unpushed: true });
/** git の状態を確認できない */
const UNKNOWN = () => ({ ok: false, reason: "git が見つかりません" });

/** plan.md が無い（計画なしタスク・他リポジトリ） */
const NO_PLAN = () => ({ ok: true, exists: false, unchecked: 0 });
/** 全項目チェック済み */
const PLAN_DONE = () => ({ ok: true, exists: true, unchecked: 0 });
/** 未チェック n 件 */
const PLAN_OPEN = (n = 1) => () => ({ ok: true, exists: true, unchecked: n });
/** 存在するのに読めない */
const PLAN_UNREADABLE = () => ({ ok: false, reason: "EACCES" });

/** ツールの要約が green で、要約の sha から HEAD まで workspace/ の外の差分が無い（#1299） */
const VERIFIED = () => ({ ok: true });
/** 要約の照合が通らない */
const NOT_VERIFIED = () => ({ ok: false, reason: "要約の sha のあとに workspace/ の外の変更がある" });

const bash = (command, extra = {}) => ({ tool_name: "Bash", tool_input: { command, ...extra } });
const pwsh = (command) => ({ tool_name: "PowerShell", tool_input: { command } });

// テストソース自身がコマンド位置に該当語を書くと、旧 hook（payload 全体 grep）が
// 誤爆する。本 issue が根治する当のバグなので、組み立てて記述する。
const GH = "gh";
const PR_CREATE = "pr create";
const ghPrCreate = (rest = "") => `${GH} ${PR_CREATE}${rest}`;

function git(cwd, args) {
  return spawnSync("git", args, { cwd, encoding: "utf8" }).stdout.trim();
}
/** feat/x ブランチの repo と、HEAD を示す green の要約を作る（#1299 の要約ゲートを通る repo） */
function verifiedRepo() {
  const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-verify-"));
  git(dir, ["init", "-q", "-b", "main"]);
  git(dir, ["config", "user.email", "t@e"]);
  git(dir, ["config", "user.name", "t"]);
  git(dir, ["config", "commit.gpgsign", "false"]);
  // 既定（true）に固定する。開発機の global が false だと非 ASCII のパスが引用されず、
  // `-z` を外した変異をテストが検知できなくなる（#1299 の委譲で実測）
  git(dir, ["config", "core.quotepath", "true"]);
  mkdirSync(path.join(dir, "src"));
  writeFileSync(path.join(dir, "src", "x.rs"), "fn a() {}\n");
  writeFileSync(path.join(dir, ".gitignore"), ".claude/worktrees/\n");
  git(dir, ["add", "."]);
  git(dir, ["commit", "-q", "-m", "seed"]);
  git(dir, ["checkout", "-q", "-b", "feat/x"]);
  writeSummary(dir, { sha: git(dir, ["rev-parse", "HEAD"]), branch: "feat/x", status: "green" });
  return dir;
}
function writeSummary(dir, s) {
  const p = summaryPathFor(dir, "feat/x");
  mkdirSync(path.dirname(p), { recursive: true });
  writeFileSync(p, JSON.stringify(s));
}
function commit(dir, rel, body) {
  mkdirSync(path.dirname(path.join(dir, rel)), { recursive: true });
  writeFileSync(path.join(dir, rel), body);
  git(dir, ["add", "-A"]);
  git(dir, ["commit", "-q", "-m", rel]);
}

describe("tokenStart — 区切り文字を消費せずコマンド本体の位置を返す", () => {
  // §2.2: 先頭の区切り文字を食ったまま match.index を使うと `&&` の片方しか
  // between に入らず、hasSafeChain が正規 allow ケースを block する。
  it("先頭のコマンドは 0 を返す", () => {
    expect(tokenStart(GH_PR_CREATE, ghPrCreate())).toBe(0);
  });

  it("`&&` の後ろのコマンドは `gh` の位置を返す（`&` の位置ではない）", () => {
    const cmd = `git push -u origin HEAD && ${ghPrCreate()}`;
    expect(tokenStart(GH_PR_CREATE, cmd)).toBe(cmd.indexOf(GH));
  });

  it("不一致は -1", () => {
    expect(tokenStart(GH_PR_CREATE, "echo hi")).toBe(-1);
  });
});

describe("GH_PR_CREATE — コマンド位置検出（過剰検出は許容・過小検出は許容しない）", () => {
  // U4 / D2 の回帰: 検索パターン文字列として現れるだけでは発火しない
  it("引数文字列の中は検出しない（誤爆の根治）", () => {
    expect(GH_PR_CREATE.test(`grep -n "${ghPrCreate()}" CLAUDE.md`)).toBe(false);
  });

  it("素の呼び出しを検出する", () => {
    expect(GH_PR_CREATE.test(ghPrCreate(" --title x"))).toBe(true);
  });

  // 原案の `(?:--?\S+\s+)*` はスペース区切りのフラグ値を読み飛ばせず過小検出した（fail-open）
  it("サブコマンド前のフラグ（スペース区切りの値）を読み飛ばす", () => {
    expect(GH_PR_CREATE.test(`${GH} --repo o/r ${PR_CREATE}`)).toBe(true);
  });

  it("サブコマンド前のフラグ（= 区切りの値）を読み飛ばす", () => {
    expect(GH_PR_CREATE.test(`${GH} --repo=o/r ${PR_CREATE}`)).toBe(true);
  });

  it("pr と create の間のフラグを読み飛ばす", () => {
    expect(GH_PR_CREATE.test(`${GH} pr --repo x create`)).toBe(true);
  });

  it("`&&` の直後を検出する", () => {
    expect(GH_PR_CREATE.test(`git push && ${ghPrCreate()}`)).toBe(true);
  });

  // U14: 過剰検出。fail-closed 方向なので許容し、意図をここで固定する
  it("引用内の `&&` の後ろは検出する（過剰検出を意図として固定）", () => {
    expect(GH_PR_CREATE.test(`echo "&& ${ghPrCreate()}"`)).toBe(true);
  });

  it.each([
    [`${GH} pr list`],
    [`${GH} pr view 1`],
    [`${GH} issue create`],
    [`${GH} pr list --search create`],
  ])("別サブコマンドは検出しない: %s", (cmd) => {
    expect(GH_PR_CREATE.test(cmd)).toBe(false);
  });

  it("環境変数の前置もコマンド位置と見なす", () => {
    expect(GH_PR_CREATE.test(`GH_TOKEN=x ${ghPrCreate()}`)).toBe(true);
    expect(GH_PR_CREATE.test(`FOO=bar BAZ=1 ${ghPrCreate(" --title x")}`)).toBe(true);
  });

  // 受容する未対応リスク（意図的迂回であり事故モードではない）。ここで意図を固定し、
  // 「過小検出ゼロ」と誤読されないようにする。
  it.each([
    [`timeout 5 ${ghPrCreate()}`],
    [`nohup ${ghPrCreate()}`],
    [`echo x | xargs ${GH} ${PR_CREATE}`],
    [`sh -c '${ghPrCreate()}'`],
  ])("ラッパ経由は検出しない（受容する未対応リスク・人間専用の迂回）: %s", (cmd) => {
    expect(GH_PR_CREATE.test(cmd)).toBe(false);
  });
});

// #1499: hook に止められたエージェントが `gh pr "create"` へ書き換えてゲートを素通りした。
// 検出は `decide` と `main` と同じく `ghPrCreateSites` を通して測る（生の GH_PR_CREATE を直接測らない）。
describe("ghPrCreateSites / unquotedView — 引用符・エスケープで語を割った綴り（#1499）", () => {
  const detects = (cmd) => ghPrCreateSites(cmd).length > 0;

  it.each([
    [`${GH} pr create --fill`],
    [`${GH} pr "create" --fill`],
    [`${GH} pr 'create' --fill`],
    [`${GH} "pr" create --fill`],
    [`"${GH}" pr create --fill`],
    [`${GH} pr cre""ate --fill`],
    [`${GH} pr cr\\eate --fill`],
    [`git push -u origin HEAD; ${GH} pr "create" --fill`],
    // issue の表に無い同類: 行継続（Bash の `\`・PowerShell の `` ` ``）と PowerShell のエスケープ
    [`${GH} pr \\\ncreate --fill`],
    [`${GH} pr \`\r\ncreate --fill`],
    [`${GH} pr cr\`eate --fill`],
  ])("検出する: %j", (cmd) => {
    expect(detects(cmd)).toBe(true);
  });

  it.each([
    [`git commit -m "${ghPrCreate()} を足す"`],
    [`grep -n "${ghPrCreate()}" CLAUDE.md`],
  ])("言及は検出しない: %j", (cmd) => {
    expect(detects(cmd)).toBe(false);
  });

  // 受容する過剰検出（fail-closed）
  it.each([
    // 区切り文字の直後の引用が外れて、言及がコマンド位置に来る
    [`node -e "console.log('${ghPrCreate()}')"`],
    [`"${ghPrCreate()}"`],
    // シェルでは `createx` だが、元の文字列で当たる（どちらかの見え方で当たれば検出）
    [`${ghPrCreate()}'x'`],
  ])("過剰検出を意図として固定する: %j", (cmd) => {
    expect(detects(cmd)).toBe(true);
  });

  // 受容する未対応リスク: 展開・置換で語を組み立てる形（解釈はシェルのパーサ相当になる）
  it.each([
    [`${GH} pr $'create'`],
    [`${GH} pr $"create"`],
    [`${GH} pr \${X}create`],
    [`${GH} pr c$()reate`],
  ])("展開で語を組み立てる形は検出しない（受容する未対応リスク）: %j", (cmd) => {
    expect(detects(cmd)).toBe(false);
  });

  // 連結すると、継続でない改行の次の行の gh pr create を検出から外す（委譲レビューで実測した fail-open）
  it("行継続を連結せず、改行（区切り文字）を残す", () => {
    expect(unquotedView(`a \\\nb`)).toBe("a \nb");
    expect(unquotedView(`a \`\r\nb`)).toBe("a \r\nb");
  });

  // 元の文字列で検出し、正規化した見え方では外れる形も落とさない（どちらかで当たれば検出）
  it.each([
    [`echo a\\\\\n${ghPrCreate()} --fill`], // Bash: `\\` は文字どおりの `\`、改行は区切り
    [`echo hi \\\n${ghPrCreate()} --fill`], // PowerShell: `\` + 改行は継続ではない
    [`echo hi \`\`\n${ghPrCreate()} --fill`], // PowerShell: 偶数個の `` ` `` + 改行は継続ではない
    [`# memo \\\n${ghPrCreate()} --fill`], // コメント行末
  ])("継続でない改行の次の行は検出する: %j", (cmd) => {
    expect(detects(cmd)).toBe(true);
  });

  it("見え方ごとに位置を返す（位置の比較は同じ見え方の中で行う）", () => {
    const cmd = `echo "a"; ${GH} pr "create"`;
    expect(ghPrCreateSites(cmd)).toEqual([{ text: `echo a; ${ghPrCreate()}`, at: 8 }]);
  });

  it.each([[""], ["\\"], ["`"], ['"'], ["'"], ["\\\n"], ["\u0000\u0007"]])("全域関数である（throw しない）: %j", (cmd) => {
    expect(typeof unquotedView(cmd)).toBe("string");
  });
});

describe("GIT_PUSH", () => {
  it("素の push を検出する", () => {
    expect(GIT_PUSH.test("git push -u origin HEAD")).toBe(true);
  });

  // `git -C <tree> push` は別ツリーへ push する。安全なチェーンと見なしてはならない
  it("`git -C <tree> push` は検出しない（fail-closed）", () => {
    expect(GIT_PUSH.test("git -C /x push")).toBe(false);
  });
});

describe("hasSafeChain — `gh pr create` の前に `git push` が `&&` で走るか", () => {
  // D3 の回帰: これが false だと「`gh pr create` をチェーンしない」という運用ルールが復活する
  it("`git push … && gh pr create` は安全", () => {
    expect(hasSafeChain(`git push -u origin HEAD && ${ghPrCreate()}`)).toBe(true);
  });

  it("区切りがすべて `&&` なら中間コマンドがあっても安全", () => {
    expect(hasSafeChain(`git push -u origin HEAD && echo x && ${ghPrCreate()}`)).toBe(true);
  });

  // 原案が fail-open だった箇所: `;` は push 失敗時も gh を走らせる
  it("`&&` と `;` が混ざるチェーンは安全でない（fail-open の回帰）", () => {
    expect(hasSafeChain(`git push -u origin HEAD && npm test; ${ghPrCreate()}`)).toBe(false);
    expect(hasSafeChain(`git push origin x && echo hi; ${ghPrCreate()}`)).toBe(false);
  });

  it("`;` 区切りは安全でない", () => {
    expect(hasSafeChain(`git push -u origin HEAD; ${ghPrCreate()}`)).toBe(false);
  });

  it("改行区切りは安全でない", () => {
    expect(hasSafeChain(`git push -u origin HEAD\n${ghPrCreate()}`)).toBe(false);
  });

  it("`||` 区切りは安全でない", () => {
    expect(hasSafeChain(`git push -u origin HEAD || ${ghPrCreate()}`)).toBe(false);
  });

  it("push が後ろにあるのは安全でない", () => {
    expect(hasSafeChain(`${ghPrCreate()} && git push`)).toBe(false);
  });

  it("`git -C <tree> push` のチェーンは安全でない", () => {
    expect(hasSafeChain(`git -C /x push && ${ghPrCreate()}`)).toBe(false);
  });

  // `&&` が gh pr create より後ろにしか無い場合、誤って安全と判定してはならない
  it("引数中の `&&` をチェーンと誤認しない", () => {
    expect(hasSafeChain(`${ghPrCreate(' --body "a && b"')}`)).toBe(false);
  });

  it("`gh pr create` が無ければ安全でない（安全の定義は「検出時のみ」）", () => {
    expect(hasSafeChain("git push -u origin HEAD")).toBe(false);
  });

  // 動詞の名前ではなく意味を見る。--dry-run は何も送信しないのでチェーンは安全でない
  it.each([["--dry-run"], ["-n"]])("`git push %s` のチェーンは安全でない", (flag) => {
    expect(hasSafeChain(`git push ${flag} && ${ghPrCreate()}`)).toBe(false);
    expect(hasSafeChain(`git push ${flag} origin HEAD && ${ghPrCreate()}`)).toBe(false);
  });

  it("`-n` を含む別フラグは dry-run と誤認しない", () => {
    expect(hasSafeChain(`git push --no-thin origin HEAD && ${ghPrCreate()}`)).toBe(true);
  });
});

describe("decide — 分岐表", () => {
  it("管轄外ツールは allow（判定不能ではない）", () => {
    expect(decide({ tool_name: "Edit", tool_input: { file_path: "a.ts" } }, { readVerifyState: VERIFIED, readGitState: UNKNOWN, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  // matcher が部分一致した場合の二重防御。BashOutput の tool_input に command は無い
  it("BashOutput は allow（command が無くてもブロックしない）", () => {
    expect(decide({ tool_name: "BashOutput", tool_input: { bash_id: "x" } }, { readVerifyState: VERIFIED, readGitState: UNKNOWN, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  it("対象ツールで command が文字列でなければ block（判定不能）", () => {
    expect(decide({ tool_name: "Bash", tool_input: {} }, { readVerifyState: VERIFIED, readGitState: UNKNOWN, readPlanState: NO_PLAN }).action).toBe("block");
    expect(decide({ tool_name: "Bash", tool_input: null }, { readVerifyState: VERIFIED, readGitState: UNKNOWN, readPlanState: NO_PLAN }).action).toBe("block");
  });

  // I2: description は判定に使わない
  it("description に該当語があっても command が無害なら allow", () => {
    const payload = bash("ls -la", { description: `${ghPrCreate()} を実行する` });
    expect(decide(payload, { readVerifyState: VERIFIED, readGitState: UNKNOWN, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  it("検出しなければ git 状態を読まない", () => {
    const spy = vi.fn(CLEAN);
    expect(decide(bash("echo hi"), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN }).action).toBe("allow");
    expect(spy).not.toHaveBeenCalled();
  });

  it("upstream 未設定なら block", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN }).action).toBe("block");
  });

  it("未 push コミットがあれば block", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: UNPUSHED, readPlanState: NO_PLAN }).action).toBe("block");
  });

  it("upstream 設定済み・未 push なしなら allow", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  it("git の状態を確認できなければ block（fail-closed）", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: UNKNOWN, readPlanState: NO_PLAN }).action).toBe("block");
  });

  // D3: upstream 未設定でも、チェーンが push を先に走らせるなら allow
  it("`git push … && gh pr create` は upstream 未設定でも allow", () => {
    const spy = vi.fn(NO_UPSTREAM);
    expect(decide(bash(`git push -u origin HEAD && ${ghPrCreate()}`), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN }).action).toBe("allow");
    expect(spy).not.toHaveBeenCalled();
  });

  // D1: PowerShell tool も同じ判定を受ける
  it("PowerShell tool でも block する", () => {
    expect(decide(pwsh(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN }).action).toBe("block");
  });

  it("PowerShell tool でも安全なチェーンは allow", () => {
    expect(decide(pwsh(`git push -u origin HEAD && ${ghPrCreate()}`), { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  it("cwd を変えるチェーンは block（どのリポジトリか判定不能）", () => {
    expect(decide(bash(`cd ../other && ${ghPrCreate()}`), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("block");
    expect(decide(pwsh(`Set-Location ../other && ${ghPrCreate()}`), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("block");
  });

  it("cwd 変更が後ろにあるだけなら判定に影響しない", () => {
    expect(decide(bash(`${ghPrCreate()} && cd ..`), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  // #1499: 引用符で語を割った綴りもゲートへ回す
  it.each([
    [`${GH} pr "create" --fill`],
    [`"${GH}" pr create --fill`],
    [`${GH} pr cre""ate --fill`],
    [`git push -u origin HEAD; ${GH} pr "create" --fill`],
  ])("引用符で語を割った綴りも upstream 未設定なら block: %j", (cmd) => {
    const r = decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("upstream が未設定");
  });

  // 安全なチェーンは元の文字列でだけ認める。引用符を消した見え方で認めると、`'&'&`（背景実行）を `&&` と取り違える
  it.each([
    [`git push -u origin HEAD && ${GH} pr "create"`],
    [`git push -u origin HEAD '&'& ${ghPrCreate()}`],
  ])("引用符で作った安全なチェーンは認めず、動的判定へ回す: %j", (cmd) => {
    const spy = vi.fn(NO_UPSTREAM);
    const r = decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("upstream が未設定");
    expect(spy).toHaveBeenCalled();
  });

  // `\&&` は Bash では「文字の `&` ＋背景実行の `&`」。push を待たずに gh が走る
  it.each([
    [`git push -u origin HEAD \\&& ${ghPrCreate()}`],
    [`git push -u origin HEAD &\\& ${ghPrCreate()}`],
    [`git push -u origin HEAD && echo x \\&& ${ghPrCreate()}`],
  ])("エスケープされた区切りを挟むチェーンは認めず、動的判定へ回す: %j", (cmd) => {
    const spy = vi.fn(NO_UPSTREAM);
    const r = decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(spy).toHaveBeenCalled();
  });

  // PowerShell のエスケープ文字は `` ` ``
  it.each([
    [`git push -u origin HEAD \`&& ${ghPrCreate()}`],
    [`git push -u origin HEAD && echo x \`&& ${ghPrCreate()}`],
  ])("PowerShell の `` ` `` でエスケープされた区切りを挟むチェーンも認めない: %j", (cmd) => {
    const spy = vi.fn(NO_UPSTREAM);
    const r = decide(pwsh(cmd), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(spy).toHaveBeenCalled();
  });

  // 見え方でだけ当たる gh が push より前にあれば、後ろの安全なチェーンでは認めない（前の gh はチェーンの外で走る）
  it("見え方でだけ当たる gh が push より前にあると、後ろの安全なチェーンでも動的判定へ回す", () => {
    const spy = vi.fn(NO_UPSTREAM);
    const cmd = `${GH} pr "create" --fill; git push -u origin HEAD && ${ghPrCreate()} --fill`;
    const r = decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("upstream が未設定");
    expect(spy).toHaveBeenCalled();
  });

  it("引用符を含む素の安全なチェーンは、今までどおり upstream を読まずに allow", () => {
    const spy = vi.fn(NO_UPSTREAM);
    const cmd = `git push -u origin HEAD && ${ghPrCreate()} --title "a b"`;
    expect(decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: spy, readPlanState: NO_PLAN }).action).toBe("allow");
    expect(spy).not.toHaveBeenCalled();
  });

  // cd を引用符で割った形は、見え方の site でだけ cwd 変更として見える
  it("引用符で割った cd も、gh より前なら block（cwd は見え方の site ごとに比べる）", () => {
    const r = decide(bash(`c'd' x; ${ghPrCreate()}`), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("作業ディレクトリを変更しています");
  });

  // 継続でない改行の次の行の gh pr create は、修正前と同じく block する（行継続を連結した版の fail-open の回帰）
  it.each([
    [`git push -u origin HEAD \`\n${ghPrCreate()} --fill`],
    [`git push -u origin HEAD \\\\\n${ghPrCreate()} --fill`],
    [`echo hi \\\n${ghPrCreate()} --fill`],
  ])("継続でない改行の次の行の gh pr create は block: %j", (cmd) => {
    const r = decide(pwsh(cmd), { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("upstream が未設定");
  });

  // cd の位置と gh の位置を別の見え方で比べると、引用符の数だけ gh が前へずれて cwd の block が外れる（fail-open）
  it("引用符の多いコマンドでも、gh より前の cd を block する（位置は同じ見え方で比べる）", () => {
    const r = decide(bash(`echo "a" "b" "c" "d" "e" "f"; cd x; ${GH} pr "create"`), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("作業ディレクトリを変更しています");
  });

  // `\` パスの判定には見え方を通さない（見え方は `\` を消すので、`\` パスの判定が外れる）
  it("形の判定は元の文字列で行う（`\\` パスを含む gh pr create は形の判定で block）", () => {
    const cmd = `git push -u origin HEAD && ${ghPrCreate()} --body-file "C:${"\\"}Users${"\\"}x${"\\"}y.md"`;
    const r = decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN, platform: "win32" });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("Bash / PowerShell の両方");
  });

  it("TARGET_TOOLS は Bash と PowerShell", () => {
    expect([...TARGET_TOOLS].sort()).toEqual(["Bash", "PowerShell"]);
  });
});

describe("countUnchecked — 未チェック行の数え上げ", () => {
  it("`- [ ]` / `* [ ]`（インデント許容）を数える", () => {
    expect(countUnchecked("- [ ] a\n  - [ ] b\n* [ ] c")).toBe(3);
  });
  it("チェック済み・チェックボックス以外の行は数えない", () => {
    expect(countUnchecked("- [x] done\n- [X] done\n- plain\ntext [ ] inline")).toBe(0);
  });
  it("空文字列は 0", () => {
    expect(countUnchecked("")).toBe(0);
  });
});

describe("decide — plan.md ゲート", () => {
  it("未チェック項目が残っていれば block（push のチェーンが安全でも）", () => {
    const cmd = `git push -u origin HEAD && ${ghPrCreate()}`;
    const r = decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_OPEN(3) });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("3 件");
  });
  it("全項目チェック済みなら push 判定へ進み allow", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_DONE }).action).toBe("allow");
  });
  it("plan.md が無ければこの検査は管轄外（push 判定のみで allow）", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
  });
  it("plan.md が存在するのに読めなければ block（fail-closed）", () => {
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_UNREADABLE }).action).toBe("block");
  });
  it("PowerShell tool でも未チェック項目で block する", () => {
    expect(decide(pwsh(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_OPEN() }).action).toBe("block");
  });
});

describe("decide — ツールの要約ゲート（#1299）", () => {
  const safe = `git push -u origin HEAD && ${ghPrCreate()}`;

  it("照合が通らなければ block（push のチェーンが安全でも）", () => {
    const r = decide(bash(safe), { readVerifyState: NOT_VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("workspace/ の外");
  });
  it("照合が通れば、push 判定へ進む", () => {
    expect(decide(bash(safe), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
    expect(decide(bash(ghPrCreate()), { readVerifyState: VERIFIED, readGitState: UNPUSHED, readPlanState: NO_PLAN }).action).toBe(
      "block",
    );
  });
  it("reader が渡されなければ block（main() の配線忘れを allow にしない）", () => {
    const r = decide(bash(safe), { readGitState: CLEAN, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("readVerifyState");
  });
  it("gh pr create を検出しなければ要約を読まない", () => {
    const spy = vi.fn(NOT_VERIFIED);
    expect(decide(bash("echo hi"), { readVerifyState: spy, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
    expect(spy).not.toHaveBeenCalled();
  });
  it("plan.md に未チェックが残るなら、そちらの理由で止める（照合より先）", () => {
    const r = decide(bash(safe), { readVerifyState: NOT_VERIFIED, readGitState: CLEAN, readPlanState: PLAN_OPEN(2) });
    expect(r.reason).toContain("2 件");
  });
});

describe("judgeSummary — 要約の中身の判定", () => {
  const ok = { sha: "a".repeat(40), branch: "fix/x", status: "green" };

  it("green で、ブランチが一致すれば null（照合は diff へ進む）", () => {
    expect(judgeSummary(ok, "fix/x")).toBeNull();
  });
  it("要約が無ければ、復帰手順つきで止める", () => {
    const r = judgeSummary(null, "fix/x");
    expect(r).toContain("要約が無い");
    expect(r).toContain("--categories");
  });
  it("ブランチが違えば止める（slug の衝突で別ブランチの要約を読む形）", () => {
    expect(judgeSummary(ok, "fix-x")).toContain("ブランチ");
  });
  it("green でなければ止める", () => {
    expect(judgeSummary({ ...ok, status: "red" }, "fix/x")).toContain("red");
  });
  it("sha を持たなければ止める", () => {
    expect(judgeSummary({ ...ok, sha: undefined }, "fix/x")).not.toBeNull();
  });
  it("sha が 40 桁の 16 進でなければ止める", () => {
    expect(judgeSummary({ ...ok, sha: "--output=x" }, "fix/x")).not.toBeNull();
  });
});

describe("readVerifyState — 本物の git と要約ファイル", () => {
  const read = (dir) => readVerifyState(dir, { summaryPathFor, mainRoot });

  it("要約が HEAD を示せば ok", () => {
    expect(read(verifiedRepo())).toEqual({ ok: true });
  });
  it("workspace/ の中だけのコミットが載っても ok（`/implement` Step 4 の撤去の形）", () => {
    const dir = verifiedRepo();
    commit(dir, "workspace/報告.txt", "r\n"); // 非 ASCII: core.quotepath=true の下で引用符で囲まれても接頭辞が当たること
    expect(read(dir)).toEqual({ ok: true });
  });
  it("名前が workspace で始まるだけのディレクトリは外として止める（接頭辞は `workspace/` まで）", () => {
    const dir = verifiedRepo();
    commit(dir, "workspaceX/a.txt", "a\n");
    const r = read(dir);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("workspaceX/a.txt");
  });
  it("workspace/ の中と外を混ぜたコミットは、外のパスで止める（並びで外が後ろに来る形）", () => {
    const dir = verifiedRepo();
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "a.txt"), "w\n");
    writeFileSync(path.join(dir, "zeta.txt"), "z\n");
    git(dir, ["add", "-A"]);
    git(dir, ["commit", "-q", "-m", "mixed"]);
    const r = read(dir);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("zeta.txt");
  });
  it("red の要約は、本物の reader を通しても止める", () => {
    const dir = verifiedRepo();
    writeSummary(dir, { sha: git(dir, ["rev-parse", "HEAD"]), branch: "feat/x", status: "red" });
    expect(read(dir).ok).toBe(false);
  });
  it("別ブランチの要約は、本物の reader を通しても止める", () => {
    const dir = verifiedRepo();
    writeSummary(dir, { sha: git(dir, ["rev-parse", "HEAD"]), branch: "feat-x", status: "green" });
    expect(read(dir).ok).toBe(false);
  });
  it("sha の形をしない値は git へ渡さずに止める（`-` で始まる値はオプションとして解釈される）", () => {
    const dir = verifiedRepo();
    writeSummary(dir, { sha: "--output=x", branch: "feat/x", status: "green" });
    expect(read(dir).ok).toBe(false);
    expect(existsSync(path.join(dir, "x"))).toBe(false);
  });
  it("workspace/ の外のコミットが載れば、そのパスを名指しして止める", () => {
    const dir = verifiedRepo();
    commit(dir, "docs/adr/ADR-x.md", "x\n");
    const r = read(dir);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("docs/adr/ADR-x.md");
  });
  it("workspace/ の外から中への rename も止める（既定の diff は移動元を出さない）", () => {
    const dir = verifiedRepo();
    mkdirSync(path.join(dir, "workspace"));
    expect(spawnSync("git", ["mv", "src/x.rs", "workspace/x.rs"], { cwd: dir }).status).toBe(0);
    git(dir, ["commit", "-q", "-m", "mv"]);
    expect(git(dir, ["show", "--name-only", "--format=", "HEAD"])).toBe("workspace/x.rs");
    const r = read(dir);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("src/x.rs");
  });
  it("要約が無ければ止める", () => {
    const dir = verifiedRepo();
    rmSync(summaryPathFor(dir, "feat/x"));
    const r = read(dir);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("要約が無い");
  });
  it("要約が壊れていれば止める", () => {
    const dir = verifiedRepo();
    writeFileSync(summaryPathFor(dir, "feat/x"), "{ broken");
    expect(read(dir).ok).toBe(false);
  });
  it("要約の sha が解決できなければ止める", () => {
    const dir = verifiedRepo();
    writeSummary(dir, { sha: "0".repeat(40), branch: "feat/x", status: "green" });
    expect(read(dir).ok).toBe(false);
  });
  it("detached HEAD なら止める", () => {
    const dir = verifiedRepo();
    git(dir, ["checkout", "-q", "--detach"]);
    const r = read(dir);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("detached");
  });
  it("ブランチと同名のタグがあっても、ブランチの要約で照合する（`rev-parse --abbrev-ref` は `heads/<name>` を返す）", () => {
    const dir = verifiedRepo();
    git(dir, ["tag", "feat/x"]);
    expect(read(dir)).toEqual({ ok: true });
  });
  it("hook がツールを読み込めなかったとき、その理由を拒否文言に載せる", () => {
    const r = readVerifyState(verifiedRepo(), null, "SyntaxError: boom");
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("SyntaxError: boom");
  });
  it("summaryPathFor が渡されなければ（hook がツールを読み込めなかった）止める", () => {
    expect(readVerifyState(verifiedRepo(), null).ok).toBe(false);
  });
  it("本体のルートを導けなければ、その理由を載せて止める", () => {
    const r = readVerifyState(verifiedRepo(), {
      summaryPathFor,
      mainRoot: () => {
        throw new Error("common dir boom");
      },
    });
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("common dir boom");
  });
});

describe("readVerifyState — linked worktree で動くセッション（#1436）", () => {
  /**
   * 本体は main に居て HEAD が違い、要約は本体の `.claude/worktrees/` にある。呼び出し元は本体の下の linked worktree で
   * feat/x を持つ。要約を呼び出し元の下に探す実装と、HEAD を本体で解決する実装は、どちらかで落ちる
   */
  function sessionRepo() {
    const repo = verifiedRepo();
    git(repo, ["checkout", "-q", "main"]);
    commit(repo, "main-only.txt", "m\n"); // 本体の HEAD を呼び出し元と食い違わせる（main → feat/x の diff に外のパスが出る）
    const caller = path.join(repo, ".claude", "worktrees", "session-wt");
    git(repo, ["worktree", "add", "-q", caller, "feat/x"]);
    return { repo, caller };
  }
  const read = (dir) => readVerifyState(dir, { summaryPathFor, mainRoot });

  it("本体に置かれた要約で、呼び出し元の HEAD を照合する", () => {
    const { repo, caller } = sessionRepo();
    expect(read(caller)).toEqual({ ok: true });
    expect(git(repo, ["branch", "--show-current"])).toBe("main");
  });
  it("呼び出し元の作業ツリーの中のサブディレクトリからでも同じ", () => {
    const { caller } = sessionRepo();
    expect(read(path.join(caller, "src"))).toEqual({ ok: true });
  });
  it("呼び出し元で要約の sha のあとに外の変更を載せれば止める", () => {
    const { caller } = sessionRepo();
    commit(caller, "docs/late.md", "x\n");
    const r = read(caller);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("docs/late.md");
  });
});

describe("verifiedSummaryState — HEAD 以外の照合の相手（マージのツールの使い方・#1312）", () => {
  // ツールは今のブランチではなく PR の head ブランチ名と head の sha で照合する。HEAD は main に居てよい
  const check = (dir, target, branch = "feat/x") => verifiedSummaryState({ root: dir, branch, target, summaryPathFor });

  it("今のブランチが別でも、名指したブランチの要約と sha で照合する", () => {
    const dir = verifiedRepo();
    const head = git(dir, ["rev-parse", "HEAD"]);
    git(dir, ["checkout", "-q", "main"]);
    expect(check(dir, head)).toEqual({ ok: true });
  });
  it("要約の sha から target までに workspace/ の外の変更があれば、そのパスで止める（HEAD は見ない）", () => {
    const dir = verifiedRepo();
    commit(dir, "src/y.rs", "fn b() {}\n");
    const moved = git(dir, ["rev-parse", "HEAD"]);
    git(dir, ["checkout", "-q", "main"]); // HEAD は要約より前。HEAD と比べる実装なら別の答えになる
    const r = check(dir, moved);
    expect(r.ok).toBe(false);
    expect(r.reason).toContain("src/y.rs");
  });
  it("要約の branch が名指したブランチと違えば止める（`/` と `-` が潰れて同じ置き場になる形）", () => {
    const dir = verifiedRepo();
    writeSummary(dir, { sha: git(dir, ["rev-parse", "HEAD"]), branch: "feat-x", status: "green" });
    expect(check(dir, git(dir, ["rev-parse", "HEAD"])).ok).toBe(false);
  });
  it("target が HEAD でも 40 桁の 16 進でもなければ、git へ渡さずに止める", () => {
    const dir = verifiedRepo();
    const r = check(dir, "--output=y");
    expect(r.ok).toBe(false);
    expect(existsSync(path.join(dir, "y"))).toBe(false);
  });
  it("手元に無い sha は止める（取ってくるのは呼び出し側）", () => {
    expect(check(verifiedRepo(), "1".repeat(40)).ok).toBe(false);
  });
});

describe("readPlanState — 実ファイル読み取り", () => {
  it("workspace/plan.md が無いディレクトリは exists:false", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-plan-"));
    expect(readPlanState(dir)).toEqual({ ok: true, exists: false, unchecked: 0 });
  });
  it("未チェック 2 件・チェック済み 1 件の plan.md を正しく数える", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-plan-"));
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [x] a\n- [ ] b\n- [ ] c\n", "utf8");
    expect(readPlanState(dir)).toEqual({ ok: true, exists: true, unchecked: 2 });
  });

  // I2: session cwd がリポジトリのサブディレクトリ（例: src-tauri/）だと、素朴な
  // path.join(cwd, "workspace/plan.md") は永遠に見つからずゲートだけが黙って外れる。
  it("cwd がリポジトリのサブディレクトリでも、最近接の .git を遡ってリポジトリルートの plan.md を見る", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-plan-root-"));
    mkdirSync(path.join(dir, ".git"));
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [ ] 残タスク\n", "utf8");
    const sub = path.join(dir, "sub", "inner");
    mkdirSync(sub, { recursive: true });
    expect(readPlanState(sub)).toEqual({ ok: true, exists: true, unchecked: 1 });
  });

  it(".git が無い temp dir のサブディレクトリでは従来どおりそのサブディレクトリ基準（exists:false）", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-plan-noroot-"));
    const sub = path.join(dir, "sub", "inner");
    mkdirSync(sub, { recursive: true });
    expect(readPlanState(sub)).toEqual({ ok: true, exists: false, unchecked: 0 });
  });
});

describe("readGitState", () => {
  it("git リポジトリでないディレクトリは upstream=null（block にする）", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-"));
    const state = readGitState(dir);
    expect(state.ok).toBe(true);
    expect(state.upstream).toBeNull();
  });
});

const SCRIPT = fileURLToPath(new URL("./pre-bash.mjs", import.meta.url));

function runHook(payload, cwd) {
  return spawnSync(process.execPath, [SCRIPT], {
    input: typeof payload === "string" ? payload : JSON.stringify(payload),
    encoding: "utf8",
    timeout: 20_000,
    cwd,
  });
}

describe("プロセス起動 — exit code の契約", () => {
  // exit 2 だけがブロックする。exit 1 は「非ブロッキング」でコマンドが実行される
  it("壊れた payload は exit 2（exit 1 では検出されない）", () => {
    const res = runHook("{ not json");
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("BLOCKED");
  });

  it("管轄外ツールは exit 0 で無出力", () => {
    const res = runHook({ tool_name: "Edit", tool_input: { file_path: "a.ts" } });
    expect(res.status).toBe(0);
    expect(res.stdout).toBe("");
    expect(res.stderr).toBe("");
  });

  it("tool_input が無い Bash payload は exit 2", () => {
    expect(runHook({ tool_name: "Bash" }).status).toBe(2);
  });

  it("無害なコマンドは exit 0 で無出力", () => {
    const res = runHook({ tool_name: "Bash", tool_input: { command: "echo hi" } });
    expect(res.status).toBe(0);
    expect(res.stderr).toBe("");
  });

  it("git リポジトリ外での gh pr create は exit 2 で tool_name を報告する", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-e2e-"));
    const res = runHook({ tool_name: "PowerShell", tool_input: { command: ghPrCreate() }, cwd: dir }, dir);
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("tool_name=PowerShell");
  });

  it("安全なチェーンは upstream を読まずに exit 0（要約が HEAD を示す repo で。upstream は未設定）", () => {
    const dir = verifiedRepo();
    const res = runHook(
      {
        tool_name: "Bash",
        tool_input: { command: `git push -u origin HEAD && ${ghPrCreate()}` },
        cwd: dir,
      },
      dir,
    );
    expect(res.status, res.stderr).toBe(0);
  });

  // #1299: main() が本物の reader を配線していることを、実行で固定する（注入テストでは測れない）
  it("要約の sha のあとに workspace/ の外の変更があれば、安全なチェーンでも exit 2", () => {
    const dir = verifiedRepo();
    commit(dir, "src/y.rs", "fn b() {}\n");
    const res = runHook(
      { tool_name: "Bash", tool_input: { command: `git push -u origin HEAD && ${ghPrCreate()}` }, cwd: dir },
      dir,
    );
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("src/y.rs");
  });

  // #1499: main() の verify-tree の import 判定が decide と同じ関数で検出していることを、実行で固定する。
  // import 判定だけがずれると、decide は検出するのに tool が null になり、要約の照合で偽の理由のまま止まる。
  // ずれていなければ、要約の照合を通り、その先の upstream の判定で止まる
  it("引用符で語を割った綴りは、要約の照合を通って upstream の判定で exit 2（main の import 判定も検出する）", () => {
    const dir = verifiedRepo();
    const res = runHook({ tool_name: "Bash", tool_input: { command: `${GH} pr "create"` }, cwd: dir }, dir);
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("upstream が未設定");
    expect(res.stderr).not.toContain("verify-tree.mjs を読み込めませんでした");
  });

  // 検出していることを、upstream より前のゲートの理由でも固定する
  it("引用符で語を割った綴りも、未チェックの plan.md がある repo では exit 2 で plan.md の理由を出す", () => {
    const dir = verifiedRepo();
    mkdirSync(path.join(dir, "workspace"), { recursive: true });
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [ ] a\n");
    const res = runHook(
      { tool_name: "Bash", tool_input: { command: `git push -u origin HEAD && ${GH} pr "create"` }, cwd: dir },
      dir,
    );
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("workspace/plan.md に未チェックの作業項目");
  });

  it("要約が無い repo では、安全なチェーンでも exit 2 で復帰手順を出す", () => {
    const dir = verifiedRepo();
    rmSync(summaryPathFor(dir, "feat/x"));
    const res = runHook(
      { tool_name: "Bash", tool_input: { command: `git push -u origin HEAD && ${ghPrCreate()}` }, cwd: dir },
      dir,
    );
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("verify:tree");
  });

  it("未チェックの plan.md がある repo での gh pr create は exit 2（安全なチェーンでも）", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-e2e-plan-"));
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [ ] 残タスク\n", "utf8");
    const res = runHook(
      { tool_name: "Bash", tool_input: { command: `git push -u origin HEAD && ${ghPrCreate()}` }, cwd: dir },
      dir,
    );
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("plan.md");
  });

  // payload.cwd を fixture にする。渡さないと、本体の workspace/plan.md を読んで環境に依存する（#1551）
  it("未チェックの plan.md がある repo で workspace/ を git rm すると exit 2 で件数を出す", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-e2e-rm-"));
    mkdirSync(path.join(dir, ".git"));
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [ ] a\n- [ ] b\n- [x] c\n", "utf8");
    const res = runHook({ tool_name: "Bash", tool_input: { command: "git rm -r workspace/" }, cwd: dir }, dir);
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("2 件");
  });

  it("全項目チェック済みの plan.md なら workspace/ の git rm は exit 0", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "pre-bash-e2e-rm-"));
    mkdirSync(path.join(dir, ".git"));
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [x] c\n", "utf8");
    const res = runHook({ tool_name: "Bash", tool_input: { command: "git rm -r workspace/" }, cwd: dir }, dir);
    expect(res.status).toBe(0);
  });

  it("全項目チェック済みの plan.md なら安全なチェーンは exit 0（要約が HEAD を示す repo で）", () => {
    const dir = verifiedRepo();
    mkdirSync(path.join(dir, "workspace"));
    writeFileSync(path.join(dir, "workspace", "plan.md"), "- [x] 済\n", "utf8");
    const res = runHook(
      { tool_name: "Bash", tool_input: { command: `git push -u origin HEAD && ${ghPrCreate()}` }, cwd: dir },
      dir,
    );
    expect(res.status).toBe(0);
  });

  // #768: 配線（main() が process.platform を渡すこと）を**実行で**固定する。
  // `npm test` は ubuntu と windows の両方で走るため（ci.yml）、この 1 本で両分岐が
  // それぞれの OS で一度は実行される——注入テストだけでは通らない経路が残る。
  it("heredoc は win32 で exit 2・他 OS で exit 0（platform 分岐のライブ実測）", () => {
    const res = runHook({ tool_name: "Bash", tool_input: { command: "cat <<EOF" } });
    if (process.platform === "win32") {
      expect(res.status).toBe(2);
      expect(res.stderr).toContain("HEREDOC");
    } else {
      expect(res.status).toBe(0);
      expect(res.stderr).toBe("");
    }
  });

  it("`--no-verify` はどの OS でも exit 2", () => {
    const res = runHook({ tool_name: "Bash", tool_input: { command: "git commit --no-verify -m x" } });
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("人間専用");
  });

  it("`--ff-only` の無い pull はどの OS でも exit 2", () => {
    const res = runHook({ tool_name: "PowerShell", tool_input: { command: "git pull origin main" } });
    expect(res.status).toBe(2);
    expect(res.stderr).toContain("--ff-only");
  });

  it("origin/main を片側に置いた diff の 2 点形と log の 3 点形はどの OS でも exit 2", () => {
    const diff = runHook({ tool_name: "Bash", tool_input: { command: "git diff origin/main..HEAD" } });
    expect(diff.status).toBe(2);
    expect(diff.stderr).toContain("origin/main...<rev>");
    const log = runHook({ tool_name: "PowerShell", tool_input: { command: "git log origin/main...HEAD" } });
    expect(log.status).toBe(2);
    expect(log.stderr).toContain("origin/main..<rev>");
  });

  // I13 と同型: import しただけで stdin 読み取りが走ると npm test が停止する
  it("import しただけでは main() が走らない", () => {
    const res = spawnSync(
      process.execPath,
      ["-e", `import(${JSON.stringify(pathToFileURL(SCRIPT).href)}).then(() => console.log("imported"))`],
      { encoding: "utf8", timeout: 10_000 },
    );
    expect(res.status).toBe(0);
    expect(res.stdout).toContain("imported");
  });
});

describe("fail-closed の骨格カナリア", () => {
  // I1: 既定を 2 に置き、許可が確定した経路だけが 0 を書く。
  // 現時点では main() の全経路が exit code を明示するため、この既定は冗長な belt である。
  // だが将来 exit code を書かない return が 1 本入れば、これだけが fail-open を止める。
  // ミューテーション（既定を 0 へ反転）が振る舞いテストでは赤くならないので、ここで縛る。
  const source = readFileSync(SCRIPT, "utf8");
  // コメント中の言及は「呼び出し」ではない。検出器は文脈を問わねば誤爆する（この hook 自身の教訓）。
  const code = source.replace(/^\s*\/\/.*$/gm, "");

  it("invokedDirectly ブロックは最初に process.exitCode = 2 を置く", () => {
    const block = code.slice(code.indexOf("if (invokedDirectly)"));
    expect(block).toMatch(/^if \(invokedDirectly\) \{\s*process\.exitCode = 2;/);
  });

  // main() は async（#1299）。既定の block を呼び出しより前に置き、rejection を `.catch` で受ける——
  // 受けなければ、未処理の rejection で Node が 1 を返し fail-open になる
  it("既定の block は main() の呼び出しより前にあり、rejection を .catch で受ける", () => {
    const block = code.slice(code.indexOf("if (invokedDirectly)"));
    expect(block.indexOf("process.exitCode = 2;")).toBeLessThan(block.indexOf("main()"));
    expect(block).toMatch(/main\(\)\.catch\(/);
  });

  it("process.exit() を使わない（未 flush 出力の切り捨て防止）", () => {
    expect(code).not.toMatch(/process\.exit\(/);
  });

  // #768 I5: platform 省略時は Windows 専用判定が発火しない。その寄せ方が安全なのは
  // main() が必ず process.platform を渡すからである。この 1 行が抜けると Windows で
  // 3 判定が黙って外れる——振る舞いテストからは「非 Windows での正常動作」と見分けがつかない。
  it("main() は decide へ process.platform を渡す", () => {
    expect(code).toMatch(/decide\(\s*payload,\s*\{[\s\S]*?platform:\s*process\.platform,?\s*\}\s*\)/);
  });
});

// ---------------------------------------------------------------------------
// #768 コマンドの形で判定する規範。
// ---------------------------------------------------------------------------

describe("segmentEnd / gitSegments — 区切りまでの切り出し", () => {
  it("区切りが無ければ文末", () => {
    expect(segmentEnd("git status", 0)).toBe("git status".length);
  });

  it("次の区切り文字で閉じる", () => {
    const cmd = "git status && npm test";
    expect(segmentEnd(cmd, 0)).toBe(cmd.indexOf(" &&") + 1);
  });

  it("コマンド位置の git ごとにセグメントを返す", () => {
    expect(gitSegments("git switch main && git pull --ff-only")).toEqual([
      "git switch main ",
      "git pull --ff-only",
    ]);
  });

  // `git -C <tree> push` を外す GIT_PUSH とは違い、こちらは -C 付きも拾う
  it("`git -C <tree>` も拾う（--no-verify はツリーを問わず人間専用）", () => {
    expect(gitSegments("git -C /x commit")).toEqual(["git -C /x commit"]);
  });

  it("引数文字列の中の git は拾わない（言及と実行の区別）", () => {
    expect(gitSegments('grep -n "git pull" AGENTS.md')).toEqual([]);
  });
});

describe("usesHeredoc", () => {
  it.each([
    ["cat > f.txt <<'EOF'\nhello\nEOF"],
    ["git commit -F- <<EOF\nmsg body\nEOF"],
    ["cat <<-EOF > out\n\tbody\n\tEOF"],
    ["python - <<PY\nprint(1)\nPY"],
    ["cat <<EOF > out.txt\nbody\nEOF"],
    ["cat <<EOF"],
    ["cat <<EOF | tee f"],
    ["cat <<EOF > out 2>&1"],
    ["cat <<'EOF' && echo done"],
  ])("heredoc を検出する: %s", (cmd) => {
    expect(usesHeredoc(cmd)).toBe(true);
  });

  // 最初の候補だけを見る実装では取り落とした形（fail-open の回帰）。
  // 囮のシフト演算子が先行しても本物の heredoc を見つけねばならない。
  it.each([
    ['grep -rn "x << y" src && cat <<EOF\nbody\nEOF'],
    ['echo "1 << 3" && git commit -F- <<MSG\nm\nMSG'],
  ])("囮の `<<` が先行しても検出する: %s", (cmd) => {
    expect(usesHeredoc(cmd)).toBe(true);
  });

  it.each([
    ['grep -rn "1 << 3" src/'],
    ['grep -rn "x << y" src | head'],
    ['echo "shift: a << b" && ls'],
    ["echo x <<< y"],
    ["sort < file.txt"],
    ["git log --oneline -5"],
    ["npm test 2>&1 | tail -30"],
  ])("shift 演算子・herestring・単純リダイレクトは検出しない: %s", (cmd) => {
    expect(usesHeredoc(cmd)).toBe(false);
  });

  // code-reviewer M1 の回帰: 追従集合に `)` を入れるとシフト演算子を誤爆した
  it.each([['node -e "console.log(1<<n)"'], ['node -e "x = (a << b)"']])(
    "閉じ括弧が続くシフト演算子は検出しない: %s",
    (cmd) => {
      expect(usesHeredoc(cmd)).toBe(false);
    },
  );

  // 候補ごとに終端行を全文走査する実装は 20000 候補で 1800ms 超（実測）。
  // 単独行を 1 パスで索引する形は数 ms で終わる。桁が違うので閾値は緩くてよい。
  it("候補が多数同居しても線形で終わる（no-hang）", () => {
    const adversarial = "cat <<AAA ".repeat(20_000) + "x".repeat(10_000);
    const t0 = process.hrtime.bigint();
    expect(usesHeredoc(adversarial)).toBe(false);
    expect(Number(process.hrtime.bigint() - t0) / 1e6).toBeLessThan(500);
  });
});

describe("usesBackslashPath", () => {
  it.each([
    ["node C:\\workspace\\Snotra\\x.mjs"],
    ["git commit -F $env:TEMP\\msg.txt"],
    ["type %TEMP%\\msg.txt"],
  ])("`\\` パス区切りを検出する: %s", (cmd) => {
    expect(usesBackslashPath(cmd)).toBe(true);
  });

  // 広く `\` を見ると正規表現エスケープや find -exec を巻き込む（意図的に narrow）
  it.each([
    ['grep -E "\\d+" f.txt'],
    ['rg "\\s+$" src'],
    ["find . -exec rm {} \\;"],
    ['git commit -F "$env:TEMP/msg.txt"'],
    ["node C:/workspace/Snotra/x.mjs"],
  ])("エスケープ・POSIX 区切りは検出しない: %s", (cmd) => {
    expect(usesBackslashPath(cmd)).toBe(false);
  });

  // 受容する過剰検出。fail-closed 方向で回復は自明（`/` にする）ゆえ意図として固定する
  it("散文中の `C:\\path` も検出する（過剰検出を意図として固定）", () => {
    expect(usesBackslashPath('git commit -m "fix: C:\\path handling"')).toBe(true);
  });

  // code-reviewer H2 の回帰: 素の `[A-Za-z]:\\` は「語末 1 文字 + `:` + 正規表現エスケープ」と
  // 区別できず、これらを block していた。拒否文言は「`/` で統一せよ」なので**復帰手順が
  // 適用できない拒否**になる——誤爆の中でも最も害が大きい形である。
  it.each([
    ['rg "version:\\s+" src'],
    ['grep -E "error:\\s" log.txt'],
    ['rg "name:\\w+" src'],
  ])("`:\\` を含む正規表現は検出しない: %s", (cmd) => {
    expect(usesBackslashPath(cmd)).toBe(false);
  });

  // 上の誤爆を落とすために付けた `{2,}` の代償（過小検出・意図として固定）
  it.each([["cd C:\\"], ["node C:\\a"]])("ドライブルート・1 文字続きは検出しない: %s", (cmd) => {
    expect(usesBackslashPath(cmd)).toBe(false);
  });
});

describe("needsPyEncoding", () => {
  it.each([['python -c "print(\'日本語\')"'], ["python3 scripts/x.py --名前 a"]])(
    "非 ASCII を含む python 起動を検出する: %s",
    (cmd) => {
      expect(needsPyEncoding(cmd)).toBe(true);
    },
  );

  it.each([
    ['PYTHONIOENCODING=utf-8 python -c "print(\'日本語\')"'],
    ['PYTHONUTF8=1 python -c "print(\'日本語\')"'],
    ['python -X utf8 -c "print(\'日本語\')"'],
    ['python -c "print(1)"'],
    ["echo 日本語"],
    ['grep -n "python" 日本語.md'],
  ])("設定済み・非 ASCII 無し・python でない形は検出しない: %s", (cmd) => {
    expect(needsPyEncoding(cmd)).toBe(false);
  });
});

describe("usesNoVerify", () => {
  it.each([
    ["git commit --no-verify -m x"],
    ["git push --no-verify"],
    ["npm test && git commit -n -m x"],
    ["git commit -nm x"],
    // `(?:-\S+\s+)*` ではスペース区切りのフラグ値を飛ばせず取りこぼした（fail-open の回帰）
    ["git -C /x commit -n"],
    ["git --git-dir=/x commit -nm y"],
  ])("迂回を検出する: %s", (cmd) => {
    expect(usesNoVerify(cmd)).toBe(true);
  });

  it.each([
    // 「言及」で発火しない（#482 の根治を新判定でも保つ）
    ['grep -n "--no-verify" CLAUDE.md'],
    // 引用の無い言及。git がコマンド位置に居ないので発火しない（コマンド位置の要件そのもの）
    ["echo git commit --no-verify"],
    ["git commit -m x"],
    ["git commit --amend --no-edit"],
    ["git commit -F- x"],
    // push の `-n` は --dry-run。短縮形の判定は commit セグメント限定である
    ["git push -n origin HEAD"],
    ["git log -n 5"],
    ["git -C /x log -n 5"],
  ])("迂回でない形は検出しない: %s", (cmd) => {
    expect(usesNoVerify(cmd)).toBe(false);
  });

  // 引用内の区切りでセグメントが切れる過小検出。`sh -c` と同格の意図的迂回として受容する
  it("引用内の `;` でセグメントが切れる形は検出しない（受容する過小検出）", () => {
    expect(usesNoVerify('git commit -m "a;b" --no-verify')).toBe(false);
  });
});

describe("pullWithoutFfOnly", () => {
  it.each([
    ["git pull"],
    ["git pull origin main"],
    ["git switch main && git pull"],
    ["git -C /x pull"],
    // --rebase も止める。ブランチを見ないので過剰検出だが fail-closed 方向である
    ["git pull --rebase"],
  ])("`--ff-only` の無い pull を検出する: %s", (cmd) => {
    expect(pullWithoutFfOnly(cmd)).toBe(true);
  });

  it.each([
    ["git pull --ff-only"],
    ["git pull --ff-only origin main"],
    ["git checkout main && git pull --ff-only"],
    ["git --no-pager pull --ff-only origin main"],
    ['grep -n "git pull" AGENTS.md'],
    ["git fetch origin"],
  ])("`--ff-only` 付き・pull でない形は検出しない: %s", (cmd) => {
    expect(pullWithoutFfOnly(cmd)).toBe(false);
  });
});

// テストソース自身がコマンド位置に該当語を書かないよう、組み立てて記述する（`ghPrCreate` と同じ理由）
const PR_MERGE = "pr merge";
const ghPrMerge = (rest = "") => `${GH} ${PR_MERGE}${rest}`;

describe("discardsUncommitted — 未コミットの変更を捨てる形（#1551）", () => {
  it.each([
    "git rm -f x",
    "git rm --force x",
    "git rm -rf src/x",
    "git rm -fr src/x",
    "git rm --cached -f x",
    "git -C repo rm -f x",
    "git checkout -- a.rs",
    "git checkout HEAD -- a.rs",
    "git checkout .",
    "git checkout ./src",
    "git checkout-index -a -f",
    "git checkout-index a.rs",
    "git restore a.rs",
    "git restore .",
    "git restore --worktree a.rs",
    "git restore --staged --worktree a.rs",
    "git restore -SW a.rs",
    'git "restore" a.rs',
    "echo ok && git restore a.rs",
  ])("block 対象: %s", (cmd) => {
    expect(discardsUncommitted(cmd)).toBe(true);
  });

  it.each([
    "git rm x",
    "git rm -r src/x",
    "git rm --cached x",
    "git checkout main",
    "git checkout -b f origin/main",
    "git checkout -",
    "git checkout --orphan x",
    "git -C . checkout main",
    "git switch main",
    "git restore --staged a.rs",
    "git restore --staged -- .",
    "git restore -S a.rs",
    "git reset",
    "git reset HEAD a.rs",
    "git status",
    'git commit -m "restore later"',
  ])("対象外: %s", (cmd) => {
    expect(discardsUncommitted(cmd)).toBe(false);
  });
});

describe("removesWorkspace — git rm で workspace/ を消す形（#1551）", () => {
  it.each([
    "git rm -r workspace/",
    "git rm -r workspace",
    "git rm workspace/plan.md",
    "git rm ./workspace/plan.md",
    "git rm -r workspace/*",
    "git rm -r workspace/**",
    "git rm -r workspace/.",
    "git rm -r workspace//",
    "git rm -r workspace/sub/x",
    "git rm Workspace/plan.md",
    "git rm workspace\\plan.md",
    "git rm -r .\\workspace",
    "git rm -r workspace\\sub\\x",
    "git rm -r workspace/..",
    "git rm workspace/PLAN.md",
    "git rm workspace/{plan,research}.md",
    "git rm workspace/$F",
    "git rm -r ./workspace",
    "git rm -r -- workspace",
    "git rm -q -r workspace/ src/x",
    "git add -A && git rm -r workspace/",
  ])("当たる: %s", (cmd) => {
    expect(removesWorkspace(cmd)).toBe(true);
  });

  it.each([
    "git rm -r src/x",
    "git rm -r workspaceX",
    "git rm workspace/research.md",
    "git rm workspace/adversarial-1551.txt",
    "git rm -r my-workspace",
    "git rm --cached -r workspace/",
    "git -C workspace rm x",
    "git add workspace/",
    "rm -r workspace",
    "ls workspace",
  ])("当たらない: %s", (cmd) => {
    expect(removesWorkspace(cmd)).toBe(false);
  });
});

describe("mergesPrByHand — コマンド位置の gh pr merge（#1551）", () => {
  it.each([
    ghPrMerge(" 1 --squash"),
    // ルート CLAUDE.md は「`--auto` も使わない」の散文を、この判定が止めることを根拠に消した
    ghPrMerge(" 1 --auto --squash"),
    `GH_TOKEN=x ${ghPrMerge(" 1")}`,
    `GH_TOKEN="a b" ${ghPrMerge(" 1")}`,
    `${GH} --repo o/r ${PR_MERGE} 1`,
    `${GH} pr "merge" 1`,
    `${GH} pr mer"ge" 1`,
    `${GH} pr mer\\ge 1`,
    `${GH} pr m'erge' 1`,
    `git push && ${ghPrMerge()}`,
  ])("当たる: %s", (cmd) => {
    expect(mergesPrByHand(cmd)).toBe(true);
  });

  it.each([
    "npm run merge:pr -- 1 --closes none --body-file /tmp/b.txt",
    "npm run merge:pr '--' 1 --closes none --body-file /tmp/b.txt",
    `grep -n "${ghPrMerge()}" x`,
    `${GH} pr view 1`,
    ghPrCreate(),
    `${GH} pr merges`,
  ])("当たらない: %s", (cmd) => {
    expect(mergesPrByHand(cmd)).toBe(false);
  });

  // `gh pr create` と同じく見え方でも探すので、区切りを含む引用の内側の言及で止まる。fail-closed の向きゆえ受容する
  it("区切りを含む引用の内側の言及は、意図として止める", () => {
    expect(mergesPrByHand(`git commit -m "x; ${ghPrMerge()}"`)).toBe(true);
  });
});

describe("judgeCommandShape — 捨てる形と gh pr merge の理由（#1551）", () => {
  it.each([
    ["git rm -f x", "WIP コミット"],
    ["git checkout -- a.rs", "git restore --staged"],
    ["git restore a.rs", "git reset"],
    ["git checkout -- a.rs", "git show HEAD:<path>"],
    ["git checkout -- a.rs", "ユーザーへ確かめて"],
    [ghPrMerge(" 1"), "npm run merge:pr"],
    [ghPrMerge(" 1"), "頼まれていなければ"],
  ])("%s は理由つきで block", (cmd, needle) => {
    for (const platform of ["win32", "darwin", undefined]) {
      const r = judgeCommandShape(cmd, platform);
      expect(r?.action, `${cmd} / ${platform}`).toBe("block");
      expect(r.reason).toContain(needle);
    }
  });

  // 拒否文言が勧める手が、別の判定に止められないこと（`.claude/rules/safety-nets.md`「拒否する機構の誤爆は一様でない」）
  it.each([
    "git restore --staged a.rs",
    "git reset",
    'git add -A && git commit -m "wip"',
    "npm run merge:pr -- 1 --closes none --body-file C:/Users/x/b.txt",
    "npm run merge:pr '--' 1 --closes none --body-file C:/Users/x/b.txt",
  ])("拒否文言が勧める手は止めない: %s", (cmd) => {
    expect(judgeCommandShape(cmd, "win32")).toBeNull();
  });
});

describe("rebasesBranch — コマンド位置の git rebase（ルート CLAUDE.md「Git/GitHub 運用」・#1357）", () => {
  it.each([
    "git rebase origin/main",
    "git rebase -i HEAD~3",
    "git rebase --onto a b c",
    "git -C x rebase main",
    'git "rebase" origin/main',
    "git fetch origin && git rebase origin/main",
    'git -C "my dir" rebase main',
    "git rebase --autosquash --continue-not-a-flag main",
  ])("当たる: %s", (cmd) => {
    expect(rebasesBranch(cmd)).toBe(true);
  });

  it.each([
    "git rebase --abort",
    "git rebase --continue",
    "git rebase --skip",
    "git rebase --quit",
    "git merge origin/main",
    "git config pull.rebase false",
    "git rebase-safe main", // 名前が rebase で始まる別のサブコマンド
    "git log --grep=rebase",
    "grep -n rebase CLAUDE.md",
    "git pull --ff-only",
  ])("当たらない: %s", (cmd) => {
    expect(rebasesBranch(cmd)).toBe(false);
  });
});

describe("judgeCommandShape — rebase の理由", () => {
  it.each([
    ["git rebase origin/main", "git merge origin/main"],
    ["git rebase origin/main", "force-push"],
    ["git rebase origin/main", "--abort"],
  ])("%s は理由つきで block", (cmd, needle) => {
    for (const platform of ["win32", "darwin", undefined]) {
      const r = judgeCommandShape(cmd, platform);
      expect(r?.action, `${cmd} / ${platform}`).toBe("block");
      expect(r.reason).toContain(needle);
    }
  });

  // 拒否文言が勧める手が、別の判定に止められないこと（`.claude/rules/safety-nets.md`「拒否する機構の誤爆は一様でない」）
  it.each(["git fetch origin", "git merge origin/main", "git rebase --abort"])("拒否文言が勧める手は止めない: %s", (cmd) => {
    expect(judgeCommandShape(cmd, "win32")).toBeNull();
  });
});

describe("diffsMainTwoTrees — main を片側に置いて 2 つの木を直接比べる git diff", () => {
  it.each([
    "git diff origin/main..HEAD",
    "git diff main..HEAD",
    "git diff HEAD..origin/main",
    "git diff origin/main..",
    "git diff ..origin/main",
    "git diff --stat origin/main..HEAD",
    "git diff --name-only origin/main..feat/x -- src",
    "git diff refs/remotes/origin/main..HEAD",
    "git diff origin/main HEAD",
    "git diff HEAD origin/main",
    "git diff --name-only main HEAD",
    "git diff origin/main 85bccfaa",
    "git diff origin/main feat/x",
    "git diff origin/main origin/feat/x -- src",
    "git -C repo diff origin/main..HEAD",
    "git --no-pager diff origin/main HEAD",
    "git fetch origin && git diff origin/main..HEAD",
    "x=$(git diff --name-only origin/main HEAD)",
    "$(git diff HEAD..origin/main)",
    "echo $(git diff --stat HEAD..origin/main)",
  ])("当たる: %s", (cmd) => {
    expect(diffsMainTwoTrees(cmd)).toBe(true);
  });

  it.each([
    "git diff origin/main...HEAD",
    "git diff main...HEAD",
    "git diff --name-only origin/main...HEAD -- src",
    "git diff HEAD",
    "git diff",
    "git diff --cached",
    "git diff origin/main",
    "git diff origin/main -- src/x.rs",
    "git diff origin/main src/x.rs",
    "git diff --merge-base origin/main HEAD",
    "git diff 85bccfaa 9f380cc7",
    "git diff 85bccfaa..9f380cc7",
    "git diff HEAD~1 HEAD",
    "git diff origin/main~1..HEAD",
    "git diff HEAD -- main",
    "git diff src/main.rs HEAD",
    "git diff mainline..HEAD",
    "git diff feature/main..HEAD",
    "git diff origin/main-old..HEAD",
    "git diff ../main..x",
    "git diff-tree origin/main HEAD",
    "git difftool origin/main HEAD",
    "git log origin/main..HEAD",
    "git show origin/main..HEAD",
    'git commit -m "use git diff origin/main..HEAD"',
    'echo "git diff origin/main..HEAD"',
    'grep -n "git diff origin/main HEAD" AGENTS.md',
    'git log --grep "origin/main..HEAD"',
    "git diff $(git rev-parse origin/main) HEAD",
    'git diff -G "x origin/main..HEAD"',
    'git diff -G "HEAD..origin/main"',
    "git diff -G 'a origin/main HEAD b'",
  ])("当たらない: %s", (cmd) => {
    expect(diffsMainTwoTrees(cmd)).toBe(false);
  });
});

describe("logsMainSymmetric — main を片側に置いた git log の 3 点形（対称差）", () => {
  it.each([
    "git log origin/main...HEAD",
    "git log main...HEAD",
    "git log HEAD...origin/main",
    "git log origin/main...",
    "git log --oneline origin/main...HEAD",
    "git log --oneline origin/main...HEAD -- workspace/",
    "git -C repo log origin/main...HEAD",
    "git --no-pager log origin/main...HEAD",
    "git fetch origin && git log --oneline origin/main...HEAD",
    '"$(git log --oneline HEAD...origin/main)"',
  ])("当たる: %s", (cmd) => {
    expect(logsMainSymmetric(cmd)).toBe(true);
  });

  it.each([
    "git log origin/main..HEAD",
    "git log --oneline main..HEAD -- workspace/",
    "git log",
    "git log -3 --oneline",
    "git log 85bccfaa...9f380cc7",
    "git log --left-right --oneline origin/main...HEAD",
    "git log --cherry-pick --right-only origin/main...HEAD",
    "git log --cherry-mark origin/main...HEAD",
    "git log --cherry origin/main...HEAD",
    "git log mainline...HEAD",
    "git log origin/main....HEAD",
    "git shortlog origin/main...HEAD",
    "git diff origin/main...HEAD",
    'git commit -m "never git log origin/main...HEAD"',
    'git log --grep "origin/main...HEAD"',
    'git log --grep "HEAD...origin/main"',
    'git log --grep "see origin/main...HEAD"',
    'git log -S "git log origin/main...HEAD" -- AGENTS.md',
    'grep -n "git log origin/main...HEAD" AGENTS.md',
    'git commit -m "x; git log origin/main...HEAD"',
  ])("当たらない: %s", (cmd) => {
    expect(logsMainSymmetric(cmd)).toBe(false);
  });

  // 引用の内側の区切りはコマンド位置を作る（`AT_CMD_POS` の doc）。範囲の語が閉じの引用符に接していなければ、
  // 引用の内側と分からない。他の git の判定と同じ過剰検出で、fail-closed の向きゆえ受容し、意図として固定する
  // （拒否文言は `-F <path>` を示す）
  it("区切りを含む引用の内側の言及は、範囲の語が閉じの引用符に接していなければ止める", () => {
    expect(logsMainSymmetric('git commit -m "x; git log origin/main...HEAD y"')).toBe(true);
    expect(diffsMainTwoTrees('git commit -m "x; git diff origin/main..HEAD y"')).toBe(true);
  });

  // 見え方（`unquotedView`）では探さない（`diffsMainTwoTrees` の doc）。引用符で語を割る形は通す（受容する過小検出）
  it("引用符で囲んだ範囲は見ない（受容する過小検出）", () => {
    expect(diffsMainTwoTrees('git diff "origin/main..HEAD"')).toBe(false);
    expect(logsMainSymmetric('git "log" origin/main...HEAD')).toBe(false);
  });
});

describe("judgeCommandShape — origin/main の範囲の形の理由", () => {
  it.each([
    ["git diff origin/main..HEAD", "origin/main...<rev>"],
    ["git diff origin/main..HEAD", "merge-base"],
    ["git diff origin/main HEAD", "`--`"],
    ["git diff origin/main HEAD", "git rev-parse origin/main"],
    ["git log origin/main...HEAD", "origin/main..<rev>"],
    ["git log origin/main...HEAD", "対称差"],
    ["git log origin/main...HEAD", "--left-right"],
  ])("%s は理由つきで block（%s）", (cmd, needle) => {
    for (const platform of ["win32", "darwin", undefined]) {
      const r = judgeCommandShape(cmd, platform);
      expect(r?.action, `${cmd} / ${platform}`).toBe("block");
      expect(r.reason).toContain(needle);
    }
  });

  it("diff と log は別の理由で止める", () => {
    const diff = judgeCommandShape("git diff origin/main..HEAD", "darwin").reason;
    const log = judgeCommandShape("git log origin/main...HEAD", "darwin").reason;
    expect(diff).not.toBe(log);
    expect(diff).toContain("git fetch");
    expect(log).toContain("git fetch");
  });

  // 拒否文言が勧める手が、別の判定に止められないこと（`.claude/rules/safety-nets.md`「拒否する機構の誤爆は一様でない」）
  it.each([
    "git fetch origin && git diff origin/main...HEAD",
    "git fetch origin && git log origin/main..HEAD",
    "git diff origin/main -- src/x.rs",
    "git diff $(git rev-parse origin/main) HEAD",
    "git log --left-right --oneline origin/main...HEAD",
  ])("拒否文言が勧める手は止めない: %s", (cmd) => {
    expect(judgeCommandShape(cmd, "win32")).toBeNull();
  });
});

describe("decide — git rm で workspace/ を消すときの plan.md（#1551）", () => {
  const RM = "git rm -r workspace/";
  it("未チェックが残っていれば、件数と次の一手つきで block", () => {
    const r = decide(bash(RM), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_OPEN(3) });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("3 件");
    expect(r.reason).toContain("ADR か issue");
  });
  it("PowerShell tool でも同じく block", () => {
    expect(decide(pwsh(RM), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_OPEN() }).action).toBe("block");
  });
  it("全項目チェック済みなら allow", () => {
    expect(decide(bash(RM), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_DONE }).action).toBe("allow");
  });
  it("plan.md が無ければ allow", () => {
    expect(decide(bash(RM), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
  });
  it("plan.md が読めなければ block（fail-closed）", () => {
    const r = decide(bash(RM), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: PLAN_UNREADABLE });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("EACCES");
  });
  it("readPlanState が渡されなければ、配線の欠陥として block", () => {
    const r = decide(bash(RM), { readVerifyState: VERIFIED, readGitState: CLEAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("readPlanState が渡されていません");
  });
  it.each([["全項目チェック済み", PLAN_DONE], ["未チェックあり", PLAN_OPEN(2)]])("-f を伴う形は、捨てる形の理由で先に止める（%s）", (_label, plan) => {
    const r = decide(bash("git rm -rf workspace/"), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: plan });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("WIP コミット");
  });
  it("未チェックが 0 件でも ALLOW で打ち切らず、後ろの gh pr create の判定へ進む", () => {
    const r = decide(bash(`${RM} && ${ghPrCreate()}`), { readVerifyState: NOT_VERIFIED, readGitState: CLEAN, readPlanState: PLAN_DONE });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("workspace/ の外の変更");
  });
  it("workspace を消さないコマンドでは plan.md を読まない", () => {
    const spy = vi.fn(PLAN_OPEN());
    for (const cmd of ["echo hi", "git rm -r src/x", "git status"]) {
      expect(decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: spy }).action).toBe("allow");
    }
    expect(spy).not.toHaveBeenCalled();
  });
});

describe("judgeCommandShape — platform ゲート", () => {
  const WIN_ONLY = [
    ["heredoc", "cat <<EOF"],
    ["`\\` パス", "echo C:\\workspace"],
    ["python 非 ASCII", 'python -c "print(\'日本語\')"'],
  ];

  it.each(WIN_ONLY)("%s は win32 で block", (_label, cmd) => {
    expect(judgeCommandShape(cmd, "win32")?.action).toBe("block");
  });

  it.each(WIN_ONLY)("%s は darwin で allow（規範の対象外）", (_label, cmd) => {
    expect(judgeCommandShape(cmd, "darwin")).toBeNull();
  });

  it.each(WIN_ONLY)("%s は linux で allow", (_label, cmd) => {
    expect(judgeCommandShape(cmd, "linux")).toBeNull();
  });

  // I5: platform 省略は「判定不能」ではなく「対象外」。block にすると非 Windows で false block になる。
  // この状態へ至る経路は「呼び出し側の渡し忘れ」1 本だけで、下のソースカナリアと e2e が配線を固定する。
  it.each(WIN_ONLY)("%s は platform 省略時 allow（I5）", (_label, cmd) => {
    expect(judgeCommandShape(cmd)).toBeNull();
  });

  const PLATFORM_FREE = [
    ["--no-verify", "git commit --no-verify -m x"],
    ["pull", "git pull origin main"],
    ["捨てる形", "git restore a.rs"],
    ["gh pr merge", ghPrMerge(" 1")],
    ["diff の 2 点形", "git diff origin/main..HEAD"],
    ["log の 3 点形", "git log origin/main...HEAD"],
    ["rebase", "git rebase origin/main"],
  ];

  it.each(PLATFORM_FREE)("%s は platform を問わず block（win32）", (_label, cmd) => {
    expect(judgeCommandShape(cmd, "win32")?.action).toBe("block");
  });

  it.each(PLATFORM_FREE)("%s は platform を問わず block（darwin）", (_label, cmd) => {
    expect(judgeCommandShape(cmd, "darwin")?.action).toBe("block");
  });

  it.each(PLATFORM_FREE)("%s は platform を問わず block（省略）", (_label, cmd) => {
    expect(judgeCommandShape(cmd)?.action).toBe("block");
  });

  // I6: 規範を降ろした設計は、この文言がその場で教えることに賭けている
  it("拒否文言は代わりの手段を含む", () => {
    const heredoc = judgeCommandShape("cat <<EOF", "win32").reason;
    expect(heredoc).toContain("Write ツール");
    expect(heredoc).toContain("git commit -F");
    // 読むのは Bash ツールの側なので、here-string を勧めると `@'...'@` が本文へ混入する（#1369）
    expect(heredoc).not.toContain("here-string");
    expect(judgeCommandShape("echo C:\\workspace", "win32").reason).toContain("`/` で統一");
    expect(judgeCommandShape('python -c "日本語"', "win32").reason).toContain("PYTHONIOENCODING");
    const noVerify = judgeCommandShape("git commit --no-verify", "darwin").reason;
    expect(noVerify).toContain("人間専用");
    expect(noVerify).toContain("理由を解消");
    expect(judgeCommandShape("git pull", "darwin").reason).toContain("--ff-only");
  });

  it("無害なコマンドは null（管轄外）", () => {
    expect(judgeCommandShape("npm test 2>&1 | tail -30", "win32")).toBeNull();
    expect(judgeCommandShape("git push -u origin HEAD", "win32")).toBeNull();
    expect(judgeCommandShape("git checkout main", "win32")).toBeNull();
    expect(judgeCommandShape("git rm -r workspace/", "win32")).toBeNull(); // 計画の状態は decide が読む
    expect(judgeCommandShape(`${GH} pr view 1`, "win32")).toBeNull();
  });

  // #768 の norm-review 1 回目が暴いた欠陥の機構化（当該スキルは 2026-08-07 に廃止・欠陥と機構は残る）。
  // heredoc の拒否文言は代替として `$env:TEMP` 配下の一時ファイルを挙げていたが、区切りを
  // 示していなかった。忠実な読者は `$env:TEMP\msg.txt` と書き、**同じ hook の `\` 判定に落ちる** —
  // 「代わりにこうせよ」が別の拒否を招く状態だった。文書で戒めるのではなくここで縛る。
  const ALL_REASONS = [
    "cat <<EOF",
    "echo C:\\workspace",
    'python -c "日本語"',
    "git commit --no-verify",
    "git pull",
    "git restore a.rs",
    ghPrMerge(" 1"),
    "git diff origin/main HEAD",
    "git log origin/main...HEAD",
  ].map((cmd) => judgeCommandShape(cmd, "win32")?.reason ?? `(止めなかった: ${cmd})`);

  // `\b` が要る: `\w+` は貪欲でもバックトラックするので、これが無いと `$env:TEM` で
  // 一致してから「次は `/` でない（`P`）」が成立し、正しい文言でも赤になる（この形で一度踏んだ）。
  it("拒否文言が示す `$env:` パスの区切りは必ず `/` である", () => {
    for (const reason of ALL_REASONS) {
      expect(reason, reason).not.toMatch(/\$env:\w+\b(?![/])/);
    }
  });

  it("拒否文言はドライブレター絶対パスを示さない", () => {
    for (const reason of ALL_REASONS) {
      expect(reason, reason).not.toMatch(/[A-Za-z]:\\/);
    }
  });
});

describe("decide — options の platform の配線", () => {
  it("win32 なら Windows 専用判定で block し、git も plan.md も読まない", () => {
    const git = vi.fn(CLEAN);
    const plan = vi.fn(NO_PLAN);
    expect(decide(bash("cat <<EOF"), { readVerifyState: VERIFIED, readGitState: git, readPlanState: plan, platform: "win32" }).action).toBe("block");
    expect(git).not.toHaveBeenCalled();
    expect(plan).not.toHaveBeenCalled();
  });

  it("darwin なら同じコマンドが allow", () => {
    expect(decide(bash("cat <<EOF"), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN, platform: "darwin" }).action).toBe("allow");
  });

  it("platform を渡さない呼び出しは Windows 専用判定に触れない（I7）", () => {
    expect(decide(bash("cat <<EOF"), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }).action).toBe("allow");
  });

  it("PowerShell tool でも同じ判定を受ける", () => {
    expect(decide(pwsh("git pull origin main"), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN, platform: "win32" }).action).toBe("block");
  });

  // #772 の検証で「手を抜く読者」が突いた自己分類の余地: 拒否文言[2]は事故の根拠を
  // 「Bash では黙って食われて」と書くので、「PowerShell ツールを使えば適用外」と読める。
  // **判定は `decide` の入口で両ツールを覆う**——読んだ理由でツールを替えても降りられない。
  // 文言側もその適用範囲を明記したので、機構と文言の両方をここで縛る。
  it("`\\` パスは PowerShell tool でも block し、文言が両ツール発火を明記する", () => {
    const winPath = `Get-Content C:${"\\"}workspace${"\\"}x.md`;
    for (const payload of [bash(winPath), pwsh(winPath)]) {
      const r = decide(payload, { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN, platform: "win32" });
      expect(r.action).toBe("block");
      expect(r.reason).toContain("Bash / PowerShell の両方");
    }
  });

  // 形の判定は plan.md ゲートより前にある（I/O を要さない判定を先に走らせる）
  it("形の判定は plan.md を読む前に決まる", () => {
    const plan = vi.fn(PLAN_OPEN(3));
    expect(decide(bash("git pull"), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: plan, platform: "win32" }).action).toBe("block");
    expect(plan).not.toHaveBeenCalled();
  });

  it("description に該当語があっても command が無害なら allow", () => {
    const payload = bash("ls -la", { description: "git pull して cat <<EOF する" });
    expect(decide(payload, { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN, platform: "win32" }).action).toBe("allow");
  });
});

describe("形の判定の述語は全域関数である（I2・no-throw）", () => {
  const PREDICATES = [
    usesHeredoc,
    usesBackslashPath,
    needsPyEncoding,
    usesNoVerify,
    pullWithoutFfOnly,
    discardsUncommitted,
    removesWorkspace,
    mergesPrByHand,
    diffsMainTwoTrees,
    logsMainSymmetric,
  ];
  const PATHOLOGICAL = [
    "", "<", "<<", "<<<", "<<-", "<<'", '<<"', "$env:", "%", "C:", ":\\", "git", "git ", "python",
    "'", '"', 'unmatched " quote && git commit', "\n\n\n", "\r\n", "\t<<EOF\t",
    "a".repeat(200_000), "<<".repeat(20_000), "git pull; ".repeat(5_000), "日本語".repeat(10_000),
    "$env:TEMP\\".repeat(5_000), `python ${"非ASCII".repeat(5_000)}`,
  ];

  // 全コマンドで走るため、1 つでも throw すると main() の catch が exit 2 を書き、
  // セッションの全コマンドがブロックされる。
  it("病的入力でも throw しない", () => {
    for (const fn of PREDICATES) {
      for (const input of PATHOLOGICAL) {
        expect(() => fn(input), `${fn.name}(${JSON.stringify(input.slice(0, 20))})`).not.toThrow();
      }
    }
  });

  // code-reviewer H1 の回帰。`FLAG` の `-{1,2}\S+` は `--x` の分割が 2 通りあり、
  // 全体が失敗するとき 2^n 通りを探索した（`git --f0=v0 … --f23=v23 x` の 225 字で 747ms・実測）。
  // **これは throw でも hang でもなく「遅い」という形の fail-open** である——hook が timeout すると
  // exit≠2 = 非ブロッキングになり、コマンドはそのまま実行される。時間でしか検出されないので時間で縛る。
  it("`git` の直後にフラグが並ぶ入力が指数爆発しない", () => {
    const flags = Array.from({ length: 2000 }, (_, i) => `--f${i}=v${i}`).join(" ");
    const cmd = `git ${flags} x`;
    const t0 = process.hrtime.bigint();
    expect(usesNoVerify(cmd)).toBe(false);
    expect(pullWithoutFfOnly(cmd)).toBe(false);
    expect(discardsUncommitted(cmd)).toBe(false);
    expect(removesWorkspace(cmd)).toBe(false);
    expect(mergesPrByHand(`${GH} ${flags} x`)).toBe(false);
    expect(diffsMainTwoTrees(`git ${flags} main`)).toBe(false);
    expect(logsMainSymmetric(`git ${flags} main`)).toBe(false);
    expect(Number(process.hrtime.bigint() - t0) / 1e6).toBeLessThan(500);
  });

  it("judgeCommandShape も病的入力で throw しない", () => {
    for (const input of PATHOLOGICAL) {
      for (const platform of ["win32", "darwin", undefined]) {
        expect(() => judgeCommandShape(input, platform)).not.toThrow();
      }
    }
  });
});

describe("settings.json ドリフト検出カナリア", () => {
  // PreToolUse の発火（matcher）は settings.json、判定は pre-bash.mjs が SSOT。
  // matcher が後退すると hook は気づかれないまま検出されない（本 issue の D1 そのもの）。
  const settings = JSON.parse(readFileSync(fileURLToPath(new URL("../settings.json", import.meta.url)), "utf8"));
  const preToolUse = settings.hooks.PreToolUse;

  it("PreToolUse は 1 本だけ", () => {
    expect(preToolUse).toHaveLength(1);
  });

  it("matcher が TARGET_TOOLS をすべて含む", () => {
    const matcher = preToolUse[0].matcher;
    for (const tool of TARGET_TOOLS) expect(matcher).toContain(tool);
  });

  it("pre-bash.mjs を呼んでいる", () => {
    expect(preToolUse[0].hooks[0].command).toContain("pre-bash.mjs");
  });

  it("インライン grep が残っていない（payload 全体 grep の回帰）", () => {
    expect(JSON.stringify(preToolUse)).not.toContain("grep");
  });

  // hook 全体の timeout を越えると非ブロッキングのエラー＝検出されなくなる。`gh pr create` の
  // 1 回で走る git は readGitState の 2 本と要約の照合の 2 本で、最悪はその和である。
  // 本数は手で書いている——git 呼び出しを足したら、ここの係数も足す（本数の増加はこのテストでは落ちない）。
  // 残りの約 2 秒に Node の起動と動的 import が入る
  it("git 呼び出しの上限の和が hook の timeout に収まる", () => {
    const budgetMs = preToolUse[0].hooks[0].timeout * 1000;
    expect(GIT_TIMEOUT_MS * 2 + VERIFY_GIT_TIMEOUT_MS * 2).toBeLessThan(budgetMs);
  });
});

// ---- #1523: 引用符で語を割る・空白を含む引用符で囲んだ値・引用の内側の push / gh ----

describe("引用符で語を割る綴りと、空白を含む引用符で囲んだ値を検出する（#1523）", () => {
  it.each([
    "git commit --no-ver\"\"ify",
    "git \"commit\" -n",
    "A=\"a b\" git commit --no-verify",
    "git -C \"my dir\" commit -n",
  ])("usesNoVerify: %s", (cmd) => {
    expect(usesNoVerify(cmd)).toBe(true);
  });

  it.each([
    "git \"pull\"",
    "\"git\" pull",
    "A=\"a b\" git pull",
    "git -C \"my dir\" pull",
    "git -c \"a b=c\" pull",
    "git --git-dir=\"a b c\" pull",
  ])("pullWithoutFfOnly: %s", (cmd) => {
    expect(pullWithoutFfOnly(cmd)).toBe(true);
  });

  it.each([
    `GH_TOKEN="a b" ${ghPrCreate()}`,
    `${GH} --repo "a b" ${PR_CREATE}`,
    `${GH} --repo="a b c" ${PR_CREATE}`,
  ])("ghPrCreateSites: %s", (cmd) => {
    expect(ghPrCreateSites(cmd).length).toBeGreaterThan(0);
  });

  it("needsPyEncoding（win32 の判定）: 空白を含む引用符で囲んだ値の前置", () => {
    expect(needsPyEncoding(`A="x y" python -c "あ"`)).toBe(true);
  });

  it.each(["git -C \"my dir\" -c x=$(y) pull", "git -C \"my dir\" -c x=${Y} commit -n"])(
    "引用符で囲んだ値と展開を並べたフラグ: %s",
    (cmd) => {
      expect(usesNoVerify(cmd) || pullWithoutFfOnly(cmd)).toBe(true);
    },
  );

  // 展開と引用符で囲んだ値を連接した前置（引用符で囲んだ値を読む版でしか当たらない）
  it.each(["A=${X}\"a b\" git pull", "A=$(x)\"a b\" git commit --no-verify"])("連接の前置（git）: %s", (cmd) => {
    expect(usesNoVerify(cmd) || pullWithoutFfOnly(cmd)).toBe(true);
  });
  it("連接の前置（gh）", () => {
    expect(ghPrCreateSites(`A=\${X}"a b" ${ghPrCreate()}`).length).toBeGreaterThan(0);
  });
  it("連接の前置（python）", () => {
    expect(needsPyEncoding("A=${X}\"a b\" python -c 'あ'")).toBe(true);
  });
});

describe("今の検出を減らさない（#1523。引用符が対にならない値・区切りを含む引用符で囲んだ値）", () => {
  // 後ろ 2 つは、見え方では `--ff-only` 付きに見え、元の文字列では引用符が対にならないので、旧い版でしか当たらない
  it.each(["A=it's git pull", "A=\" git pull", "A=${X}y git pull", "A=it's git pull origin \"x --ff-only\"", "git -c it's pull origin \"x --ff-only\""])(
    "pullWithoutFfOnly: %s",
    (cmd) => {
      expect(pullWithoutFfOnly(cmd)).toBe(true);
    },
  );
  it.each(["A=it's git commit --no-verify", "A=$(x)y git commit --no-verify"])("usesNoVerify: %s", (cmd) => {
    expect(usesNoVerify(cmd)).toBe(true);
  });
  it.each(["A=it's python -c 'あ'", "A=${X}it's python -c 'あ'"])("needsPyEncoding: %s", (cmd) => {
    expect(needsPyEncoding(cmd)).toBe(true);
  });
  // 展開と対にならない引用符を並べた前置（旧い版でしか当たらない）
  it("pullWithoutFfOnly: A=${X}it's git pull origin \"x --ff-only\"", () => {
    expect(pullWithoutFfOnly("A=${X}it's git pull origin \"x --ff-only\"")).toBe(true);
  });
  it.each([`A=it's ${ghPrCreate()}`, `A=a"b;c"d ${ghPrCreate()}`, `A="x;y"z ${ghPrCreate()}`, `A=x;${ghPrCreate()}`])(
    "ghPrCreateSites: %s",
    (cmd) => {
      expect(ghPrCreateSites(cmd).length).toBeGreaterThan(0);
    },
  );
});

describe("見え方で判定する過剰検出は、意図として固定する（#1523。fail-closed の向き）", () => {
  it.each(["git commit -m \"--no-verify\"", "git log \"--no-verify\"", "git commit -m \"fix don't use -n\""])(
    "止める: %s",
    (cmd) => {
      expect(usesNoVerify(cmd)).toBe(true);
    },
  );
  it.each(["git log --grep=\"--no-verify\"", "git commit -m \"pull request\"", "echo \"git pull\""])("止めない: %s", (cmd) => {
    expect(usesNoVerify(cmd) || pullWithoutFfOnly(cmd)).toBe(false);
  });
  it("言及で止めたときの文言は、-F と Grep ツールという復帰の道を示す", () => {
    const r = judgeCommandShape("git commit -m \"--no-verify\"", "win32");
    expect(r.reason).toContain("引用符で囲んだ言及も止まります");
    expect(r.reason).toContain("Grep ツール");
  });
});

describe("止めた理由まで確かめる（#1523）", () => {
  it.each([
    ["git commit --no-ver\"\"ify", "--no-verify"],
    ["git -C \"my dir\" commit -n", "--no-verify"],
    ["git \"pull\"", "--ff-only"],
    ["git -C \"my dir\" pull", "--ff-only"],
  ])("judgeCommandShape: %s", (cmd, needle) => {
    const r = judgeCommandShape(cmd, "linux");
    expect(r?.action).toBe("block");
    expect(r.reason).toContain(needle);
  });
  it("decide: 空白を含む引用符で囲んだ値の前置の gh pr create を、upstream 未設定の理由で止める", () => {
    const r = decide(bash(`GH_TOKEN="a b" ${ghPrCreate()}`), { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN });
    expect(r.action).toBe("block");
    expect(r.reason).toContain("upstream が未設定");
  });
});

describe("hasSafeChain — 引用の内側の push / gh をチェーンと取り違えない（#1523）", () => {
  it.each([
    `git commit -m "a && git push" && ${ghPrCreate()}`,
    `git push && echo "x && ${ghPrCreate()}" ; ${ghPrCreate()}`,
    `git commit -m "a && git push && ${ghPrCreate()}" ; ${ghPrCreate()}`,
    `echo "&& git push" && ${ghPrCreate()}`,
    `git push && ${ghPrCreate()}; ${ghPrCreate()}`,
    `git push && ${ghPrCreate()} || ${ghPrCreate()}`,
    `git push && ${ghPrCreate()} & ${ghPrCreate()}`,
    // エスケープした区切りは Bash では「文字の & + 背景実行の &」で、push を待たずに 2 つめが走る
    `git push && ${ghPrCreate()} \\&& ${ghPrCreate()}`,
    `git push && ${ghPrCreate()} \`&& ${ghPrCreate()}`,
    // フラグの値が区切りを越えて食うと、2 つめの gh を最後の gh として見落とす（旧い FLAG の既存の穴を新しい FLAG が塞ぐ）
    `git push && ${GH} -x;${ghPrCreate()}`,
    `git push && ${GH} --repo x;${ghPrCreate()}`,
  ])("false: %s", (cmd) => {
    expect(hasSafeChain(cmd)).toBe(false);
  });
  it.each([
    `git push -u origin HEAD && ${ghPrCreate()} --title "t" --body-file x`,
    `git commit -F f && git push -u origin HEAD && ${ghPrCreate()} --title "t b"`,
    `git push && ${ghPrCreate()} && ${ghPrCreate()}`,
  ])("true: %s", (cmd) => {
    expect(hasSafeChain(cmd)).toBe(true);
  });

  const readers = { readVerifyState: VERIFIED, readGitState: NO_UPSTREAM, readPlanState: NO_PLAN };
  it.each([
    `git push && ${ghPrCreate()} --fill; ${GH} pr "create"`,
    `git push "--dry-run" && ${ghPrCreate()}`,
    `git push --dry""-run && ${ghPrCreate()}`,
  ])("decide は静的に allow せず動的判定へ回す: %s", (cmd) => {
    expect(decide(bash(cmd), readers).action).toBe("block");
  });

  it("引用符を含むチェーンを動的判定で止めたとき、push を単独で打つ復帰手順を示す", () => {
    const r = decide(bash(`git commit -m "x" && git push -u origin HEAD && ${ghPrCreate()}`), readers);
    expect(r.action).toBe("block");
    expect(r.reason).toContain("引用符・エスケープを含むチェーン");
    expect(r.reason).toContain("単独で打って");
  });
});

describe("引用符で囲んだ値の病的入力でも時間内に終わる（#1523）", () => {
  const within = (fn, ms = 500) => {
    const t0 = process.hrtime.bigint();
    fn();
    expect(Number(process.hrtime.bigint() - t0) / 1e6).toBeLessThan(ms);
  };
  it("引用符で囲んだ値が大量に並ぶ前置とフラグ", () => {
    const quoted = Array.from({ length: 2000 }, (_, i) => `A${i}="a b${i}"`).join(" ");
    const flags = Array.from({ length: 2000 }, (_, i) => `--f${i}="a b" -x 'c d'`).join(" ");
    within(() => {
      ghPrCreateSites(`${quoted} ${GH} ${flags} x`);
      mergesPrByHand(`${quoted} ${GH} ${flags} x`);
      usesNoVerify(`${quoted} git ${flags} x`);
      pullWithoutFfOnly(`${quoted} git ${flags} x`);
      discardsUncommitted(`${quoted} git ${flags} x`);
      removesWorkspace(`${quoted} git ${flags} x`);
      diffsMainTwoTrees(`${quoted} git ${flags} main`);
      logsMainSymmetric(`${quoted} git ${flags} main`);
    });
  });
  it("対にならない引用符が大量に並ぶ", () => {
    const cmd = `A=${'"a'.repeat(3000)} git ${"-c 'x ".repeat(3000)} pull`;
    within(() => {
      usesNoVerify(cmd);
      pullWithoutFfOnly(cmd);
      discardsUncommitted(cmd);
      removesWorkspace(cmd);
      ghPrCreateSites(cmd);
      mergesPrByHand(cmd);
      diffsMainTwoTrees(`${cmd} main`);
      logsMainSymmetric(`${cmd} main`);
    });
  });
  it.each(["A=$(x) ", "A=${x} "])("展開を値に持つ前置の並び（%s の繰り返し）で二乗にならない", (unit) => {
    const cmd = `${unit.repeat(10000)}${GH} x`;
    within(() => decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }));
  });
  it("フラグの値が区切りを越えて食う形が時間内に終わる（旧い FLAG の二乗は受容する）", () => {
    const cmd = "; gh -a".repeat(3000);
    within(() => decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN }));
  });
  it("前置の値が区切りを越えて食う形で二乗にならない（今は 90KB で 6.3 秒・独立導出で実測）", () => {
    const cmd = `${"; A=x'".repeat(6000)} ${GH} x`;
    within(() => {
      ghPrCreateSites(cmd);
      decide(bash(cmd), { readVerifyState: VERIFIED, readGitState: CLEAN, readPlanState: NO_PLAN });
    });
  });
});
