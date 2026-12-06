// PreToolUse (Bash|PowerShell) ガード。`gh pr create` が (1) 空 PR を作るのを防ぎ、
// (2) workspace/plan.md に未チェックの作業項目を残したまま PR になるのを防ぎ（#749）、
// (4) ツール（`npm run verify:tree`）が最後に green を返した sha のあとに `workspace/` の外の変更が
// 載ったまま PR になるのを防ぐ（#1299。`readVerifyState`）。
// さらに (3) コマンドの形だけで判定できる規範を判定する（#768・#1551。`judgeCommandShape`)。
// (3) の多くは常時ロード規範から降ろしたもので、**全コマンドで走る**（(1)(2)(4) は `gh pr create` 検出後のみ）。
// (5) `git rm` が `workspace/` を消すとき、workspace/plan.md に未チェックの項目が残っていれば止める（#1551。
// `removesWorkspace`）。`/implement` は `workspace/` を消してから PR を作るので、(2) は正しい手順では plan.md を
// 見られない。消す瞬間に見る。(5) が plan.md を読むのは、この形を検出したときだけである。
//
// 設計: payload 全体を grep するのではなく tool_input.command **だけ**を読み、
// 「コマンド位置」に現れる `gh pr create` を検出して、それが走る瞬間にコミットが
// remote に存在するかを判定する。真になる経路は 2 つある:
//   1. 静的 — チェーンの中で `git push` が `&&` で先行する（`&&` が前段の成功を保証する）
//   2. 動的 — upstream が設定済みで、未 push コミットが無い
//
// 判定単位は 2 種類ある。
//   - コマンド位置: `gh` と `git` の各判定。`git` 系はさらに次の区切りまでのセグメントに閉じる
//     （`gitSegments`）。`python` を見る判定もコマンド位置の `python` を起点にする。`gh` と `git` の判定は、
//     元の文字列に加えて、引用符とエスケープ文字を取り除いた見え方（`unquotedView`）の上でもコマンド位置を探す
//     （#1499・#1523。例外は origin/main の範囲の形の判定で、元の文字列だけを見る。理由は `diffsMainTwoTrees` の doc）。
//     前置の値とフラグは、旧い正規表現と
//     引用符で囲んだ値を読む正規表現の両方で読む（`ENV_PREFIX_QUOTED` の doc）
//   - コマンド全体: heredoc 演算子と `\` パス、および `python` の判定のうち非 ASCII を探す部分。
//     この失敗様態（シェルが `\` を食う・cp932 が非 ASCII で落ちる）には、言及と実行を分ける構文的位置が無い
// 後者は、`docs/development-principles.md`「規則を守らせる強さ」の原則 6（判定は構文の位置で決める）から、
// 意図して外れている。引用の内側の言及でも発火する。
// この過剰検出は fail-closed 方向ゆえ受容し、テストで意図として固定する。
// 例外を一般則の側へ書き戻さずここに置くのは、狭い例外を広い原則文書へ書くと、原則そのものが弱まるからである。
//
// 契約: **exit 2 だけがツール呼び出しをブロックする。** exit 0 は許可であり、
// それ以外の非ゼロ（Node が未捕捉例外で返す 1 を含む）は「非ブロッキングエラー」で
// コマンドはそのまま実行される。ゆえに fail-closed とは
// 「既定の exitCode を 2 に置き、許可が確定した経路だけが 0 を書く」ことである。
//
// この領域は hook にしか見えない。`gh pr create` はリポジトリを触らないため git hook は
// 鳴らず、push もしないので pre-push も鳴らない。GitHub ruleset も空 PR を防げない。
//
// 引用符とエスケープ文字で語を割る形（`gh pr "create"` / `cr\eate` / `gh pr \` + 改行 + `create`・`git "pull"` /
// `--no-ver""ify`）と、空白を含む引用符で囲んだ値の前置・フラグ（`GH_TOKEN="a b"`・`git -C "my dir"`）は検出する
// （#1499・#1523）。hook に止められた委譲先が自然にたどり着いた事故モードである。引用符・エスケープを含むチェーンは
// 安全なチェーンと認めず、動的判定（upstream と未 push）へ回す（`hasSafeChain` の doc）。
//
// 受容する未対応リスク（いずれも「gh pr create がコマンド位置に現れない」形。意図的迂回であり事故モードではない。
// `--no-verify` と同格に人間専用として扱う。`gh pr merge` の判定にも同じ形が当たる）:
//   - `sh -c 'gh pr create'` / `eval` / バッククォートの内側（`unquotedView` がバッククォートを消すので、
//     バッククォートそのものがコマンド位置にあれば検出する。`$(...)` は `(` が区切り文字なので検出する）
//   - ラッパ経由（`timeout 5 gh pr create` / `nohup` / `xargs gh pr create`）
//   - 実行ファイルの名前やパスで呼ぶ形（`gh.exe pr create` / `& '<path>/gh.exe' pr create`）と、
//     `gh api …/pulls` で PR を作る形（検出は `gh` の直後の空白を要求する・#1299 の敵対的調査で実測）
//   - 展開・置換で語を組み立てる形（`$'create'` / `$"create"` / `${X}create` / `c$()reate`）
// コマンド位置には現れるが、受容する未対応リスク（#1523 の独立導出で実測）:
//   - エスケープした空白の値（`GH_TOKEN=a\ b`・`git -C a\ b pull`）と、引用の内側でエスケープした引用符（`"a\" b"`）。
//     読めば引用符で囲んだ値の読み方を shell の規則へ近づけることになる
//   - cwd の判定が最初の gh としか比べないこと（`gh pr create --help; cd ../o; gh pr create`）
//   - 旧い FLAG の値（`\S*`）が区切りを越えて食うこと。`; gh -a` の繰り返しで二乗になる（5000 回で約 0.2 秒）。
//     FLAG を変えると今の検出の形も動くので、ここでは変えない（引用符で囲んだ値を読む FLAG_WORD は区切りを越えない）
//   - 17 個以上の前置を並べた形（前置の繰り返しに上限を置く。`ENV_PREFIX` の doc）
// 検出を shell パーサ相当まで広げると、payload 全体 grep の誤爆（#482 の D2）を作り直すことになる。
//
// 詳細と実測の根拠は issue #482。
//
// この hook は settings の `CLAUDE_PROJECT_DIR` が指す本体の版で走る（harness の worktree のセッションでも同じ・
// #1436 で観察）。ゲートの修正が効くのは本体の作業ツリーがその変更を持ってからで、hook を変える PR は
// worktree のセッションから自分の版のゲートで確かめられない。

// 実測（#482 Phase 2 のフォールトインジェクション V2）: Windows の PowerShell tool の tool_name は
// 文字列 "PowerShell" である。matcher が取りこぼすと hook は気づかれないまま検出されないため
// （それがこの issue の D1 そのもの）、ここは推測ではなく実測値で固定している。

import { readFileSync, existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import path from "node:path";

/** この hook が管轄するツール。matcher が部分一致しても、ここが最終的な境界になる。 */
export const TARGET_TOOLS = Object.freeze(["Bash", "PowerShell"]);

/** git 1 コマンドあたりの上限。hook 全体の timeout に丸投げすると kill された見逃しが
 *  exit≠2 になり fail-open になる。自分で打ち切って block する。 */
export const GIT_TIMEOUT_MS = 10_000;

// コマンド位置 = 文字列先頭、または区切り文字の直後。`&&` の 2 文字目も区切り文字なので
// `&& gh pr create` は一致する。引用の内側の区切り文字も区切りと見なす（過剰検出は許容、過小検出は不可）。
const AT_CMD_POS = String.raw`(?:^|[;&|\n\r(){}])\s*`;

// フラグはサブコマンドの前後どちらにも来うる。値がスペース区切り（`--repo o/r`）でも読み飛ばす。
//
// **ダッシュの終わりは一意でなければならない。** 素朴な `-{1,2}\S+` は `--x` を「`-` + `-x`」とも
// 「`--` + `x`」とも解釈でき、どちらも同じ位置で終わる。この曖昧さが `*` の下に入ると、
// 全体が失敗するときに 2^n 通りを探索する——`git --f0=v0 … --f23=v23 x` の 225 字で **747ms**
// かかった（実測）。#768 でこの FLAG が `git` セグメント判定経由で**全コマンド**に乗ったため、
// hook の timeout（exit≠2 = 非ブロッキング）で fail-open する経路になっていた。
// `--?[^-\s]` はダッシュの直後に非ダッシュを要求するので分割は 1 通りに決まる（`--` 単独は別分岐）。
const FLAG = String.raw`(?:(?:--?[^-\s]\S*|--)(?:\s+[^-\s]\S*)?\s+)*`;

// `GH_TOKEN=x gh pr create` のような環境変数の前置もコマンド位置と見なす。値は区切り文字を越えて食わない——
// `\S*` だと区切りを越えて食い、`; A=x'` の繰り返しで二乗になった（#1523 の時点で 90KB 6.3 秒。hook の timeout は
// 非ブロッキングなので fail-open になる）。ただし `${…}` と `$(…)` は、中に区切りの文字を含んでも 1 つの展開として
// 読む（区切りで切ると `A=${X}y git pull` の検出が消えた。#1523 の委譲レビューで実測）。展開でない `(){}` で語が
// 切れる形（`A=x{y}z git …`）は検出しない（受容する）。
// 前置の繰り返しには上限（16 個）を置く。AT_CMD_POS は展開の閉じ `)`・`}` の直後からも探し直すので、上限が無いと
// `A=$(x) ` の並びを探し直すたびに末尾まで読み、二乗になる（137KB で 32.6 秒・#1523 の委譲レビューで実測）
const ENV_CHAR = String.raw`[^\s;&|(){}$]|\$(?:\{[^\s;&|(){}]*\}|\([^\s;&|(){}]*\))?`;
const ENV_PREFIX = String.raw`(?:[A-Za-z_]\w*=(?:${ENV_CHAR})*\s+){0,16}`;

// 引用符で囲んだ値を読む版（#1523）。前置の値とフラグを「部品の連接」として読み、`GH_TOKEN="a b"`・`git -C "my dir"`・
// `--repo="a b c"` を 1 つの語にする。部品（`"…"` / `'…'` / 1 字）は先頭の文字で互いに排他なので、分割は 1 通りに
// 決まる（上の FLAG と同じ理由で、排他でない選択肢は指数爆発する）。
// 旧い版と**どちらかで当たれば検出**として使う。片方へ寄せない——こちらは引用符が対にならない値（`A=it's`）で外れ、
// 旧い版は空白を含む引用符で囲んだ値で外れる。
const QUOTED_PART = String.raw`"[^"]*"|'[^']*'`;
// `(?!["'])` を外さない——ENV_CHAR の 1 字は引用符も読むので、外すと `"…"` を引用としても 1 字ずつとしても読めて
// 指数爆発する（`""` を 24 個並べて 25 秒・#1523 の委譲レビューの変異で実測。同期の正規表現なのでテストは赤ではなく
// 終わらなくなる）
const ENV_PREFIX_QUOTED = String.raw`(?:[A-Za-z_]\w*=(?:${QUOTED_PART}|(?!["'])(?:${ENV_CHAR}))*\s+){0,16}`;
// 先頭は先読みで確かめる。`[^-\s]` で 1 字消費すると、開きの引用符を食って `-C "a b"` を読めない。
// 引用の外の 1 字は ENV_CHAR で読む。区切りの文字を越えない（越えると旧い FLAG と同じ二乗をもう 1 本足し、
// `git push && gh -x;gh pr create` の 2 つめの gh を最後の gh として見落とす）が、`$(…)`・`${…}` は 1 つの展開として読む
const FLAG_WORD = String.raw`(?![-\s])(?:${QUOTED_PART}|(?!["'])(?:${ENV_CHAR}))+`;
const FLAG_QUOTED = String.raw`(?:(?:--?${FLAG_WORD}|--)(?:\s+${FLAG_WORD})?\s+)*`;

// AT_CMD_POS は先頭の区切り文字を**消費する**。ゆえにコマンド本体をキャプチャし、
// tokenStart() で位置を復元する。match.index をそのまま使うと `&&` の片方の `&` しか
// 「push と gh の間」に入らず、`git push … && gh pr create` を誤って block する。
// `gh pr <sub>` の 2 形（旧い前置・FLAG と、引用符で囲んだ値を読む前置・FLAG）。`create` と `merge` が共有する
const ghPrForms = (sub) => [
  new RegExp(`${AT_CMD_POS}${ENV_PREFIX}(gh\\s+${FLAG}pr\\s+${FLAG}${sub}\\b)`),
  new RegExp(`${AT_CMD_POS}${ENV_PREFIX_QUOTED}(gh\\s+${FLAG_QUOTED}pr\\s+${FLAG_QUOTED}${sub}\\b)`),
];
const GH_PR_CREATE_FORMS = ghPrForms("create");
export const GH_PR_CREATE = GH_PR_CREATE_FORMS[0];
const GH_PR_MERGE_FORMS = ghPrForms("merge");

const QUOTE_OR_ESCAPE = /["'\\`]/g;

/**
 * 引用符とエスケープ文字（`"` `'` `\` `` ` ``）を取り除いた見え方。`gh pr "create"` と `cr\eate` は、シェルでは
 * 素の `gh pr create` として走る（#1499。hook に止められた委譲先がこの形へ書き換えて素通りした）。
 *
 * **区切り文字を消さない。** 消すのは区切り文字でない 4 字だけなので、元の文字列にある区切りはすべてこの見え方にも残る。
 * 行継続（`\` / `` ` `` + 改行）も連結せず、改行を残す。連結すると、継続でない改行（Bash の `\\` + 改行・
 * PowerShell の `\` + 改行・コメント行末）の次の行の `gh pr create` を検出から外す（#1499 の委譲レビューで実測した
 * fail-open）。`gh pr \` + 改行 + `create` は `\s+` が改行を読むので、連結しなくても検出する。
 *
 * 区切り文字の直後の引用が外れると、言及がコマンド位置に来る（`node -e "console.log('gh pr create')"`）。
 * この過剰検出は fail-closed 方向ゆえ受容し、テストで意図として固定する。
 */
export function unquotedView(command) {
  return command.replace(QUOTE_OR_ESCAPE, "");
}

/**
 * `gh pr create` を検出した見え方と、その中の位置。元の文字列と `unquotedView` の見え方の**どちらか**で当たれば
 * 検出とする（どちらの見え方にしか現れない検出も落とさない。片方だけでは、もう片方が当てる形を通す）。
 * 位置は見え方ごとに測る。引用符を消すと位置がずれるので、位置の比較は同じ見え方の中でしか行わない。
 * `decide` と `main` の import 判定がこの関数を共有する（ずれると、decide は検出するのに verify-tree を読み込まず、
 * 偽の理由で止まる）。
 */
export function ghPrCreateSites(command) {
  return commandSites(GH_PR_CREATE_FORMS, command);
}

/** 正規表現の組が、元の文字列と `unquotedView` の見え方のどちらかで当たった見え方と位置（`ghPrCreateSites` の doc） */
function commandSites(forms, command) {
  const sites = [];
  for (const text of new Set([command, unquotedView(command)])) {
    const at = firstCommandAt(forms, text);
    if (at >= 0) sites.push({ text, at });
  }
  return sites;
}

/** 正規表現の組のうち、最も早く当たったコマンド本体の位置。どれも当たらなければ -1 */
export function firstCommandAt(res, text) {
  const ats = res.map((re) => tokenStart(re, text)).filter((at) => at >= 0);
  return ats.length > 0 ? Math.min(...ats) : -1;
}

/** 正規表現の組の全一致のうち、最も後ろのコマンド本体の位置。どれも当たらなければ -1 */
function lastCommandAt(res, text) {
  let last = -1;
  for (const re of res) {
    for (const m of text.matchAll(new RegExp(re.source, "g"))) last = Math.max(last, m.index + m[0].length - m[1].length);
  }
  return last;
}

// `git -C <tree> push` は意図的に一致させない。別ツリーへ push しても
// このツリーのコミットは remote に載らないため、安全なチェーンではない。
export const GIT_PUSH = new RegExp(`${AT_CMD_POS}(git\\s+(?:-\\S+\\s+)*push\\b)`);

// `git push --dry-run` は何も送信しない。動詞の名前ではなく意味を見る。
const DRY_RUN = /(?:^|\s)(?:--dry-run|-n)(?:\s|$)/;

// チェーンの途中で cwd が変わると、どのリポジトリに PR が作られるか判定できない。
export const CWD_CHANGE = new RegExp(`${AT_CMD_POS}((?:cd|pushd|popd|chdir|Set-Location)\\b)`, "i");

const REMEDY =
  "`git push -u origin HEAD` してから PR を作るか、`git push … && gh pr create` と `&&` で繋いでください。" +
  "引用符・エスケープを含むチェーンは静的に安全と判定しないので、その場合は `git push -u origin HEAD` を単独で打ってから PR を作ってください。";

// コマンドの区切り文字。終端探索（segmentEnd）と区切り列の列挙（hasSafeChain）で共有する。
// 同じ文字クラスのリテラルを 3 か所目に作らないため定数へ寄せた（#768 の /dry-check）。
// 共有しているので、区切りの扱い（行継続の解釈など）を変えると `gh pr create` の安全なチェーンの判定も動く。
const SEPARATOR_CLASS = String.raw`[;&|\n\r]`;
const SEPARATOR = new RegExp(SEPARATOR_CLASS);
const SEPARATOR_RUN = new RegExp(`${SEPARATOR_CLASS}+`, "g");

/** at（コマンド位置）から次の区切り文字までの終端 index。区切りが無ければ文末。 */
export function segmentEnd(command, at) {
  const rel = command.slice(at).search(SEPARATOR);
  return rel < 0 ? command.length : at + rel;
}

/** マッチしたコマンド本体（キャプチャ 1）の開始位置。区切り文字を含まない。不一致は -1。 */
export function tokenStart(re, command) {
  const m = re.exec(command);
  return m ? m.index + m[0].length - m[1].length : -1;
}

/**
 * `gh pr create` より前で `git push` が走り、両者の間の区切りが**すべて `&&`**か。
 *
 * 区切りが 1 つでも `;` / `||` / `|` / 改行なら、push が失敗しても `gh pr create` が
 * 走りうる。そのときコミットは remote に無く、空 PR になる。判定不能として block する。
 *
 * 引用符を消した見え方だけで判定してはならない。`'&'&` が `&&` に見え、背景実行の `&` を安全なチェーンと取り違える
 * （#1499 の自動セキュリティレビュー）。`decide` は、元の文字列で検出し、かつ検出したすべての見え方でこの関数が真の
 * ときだけ認める。引用符で語を割った `gh pr create` は元の文字列で検出されないので、動的判定へ回る。
 *
 * 区切りは、push の終端から**最後の** `gh pr create` まで見る。最初の gh までしか見ないと、`git push && gh pr create; gh pr create`
 * の 2 つめが push と無関係に走る（#1523）。さらに、最後の gh より前に引用符・エスケープ文字が 1 つでもあれば認めない。
 * `AT_CMD_POS` は引用の内側の区切りも区切りとみなすので、`git commit -m "a && git push" && gh pr create` の引用の内側の
 * `git push` を、チェーンの push と取り違える（#1523）。引用の解釈はせず、保守的に静的 allow を外して動的判定へ回す。
 * 代償として、push や前置に引用を書いた正当なチェーン（`git push origin "feat/x" && gh pr create`）も動的判定へ回る。
 */
export function hasSafeChain(command) {
  const ghAt = firstCommandAt(GH_PR_CREATE_FORMS, command);
  if (ghAt < 0) return false;
  const lastGhAt = lastCommandAt(GH_PR_CREATE_FORMS, command);
  if (HAS_QUOTE_OR_ESCAPE.test(command.slice(0, lastGhAt))) return false;

  const pushAt = tokenStart(GIT_PUSH, command);
  if (pushAt < 0) return false;

  // push セグメントの終端 = 次の区切り文字。フラグは区切りを跨がないのでここで閉じる。
  const pushEnd = segmentEnd(command, pushAt);
  if (pushEnd > ghAt) return false; // push が後ろにある

  // `git push --dry-run` は送信しない。安全なチェーンではない。
  if (DRY_RUN.test(command.slice(pushAt, pushEnd))) return false;

  // `\&&` は Bash では「文字の `&` ＋背景実行の `&`」で、push を待たずに gh が走る。PowerShell のエスケープ文字
  // `` ` `` も同じ。エスケープされた区切りが 1 つでもあれば認めない（push の終端の区切り自身もエスケープでありうるので、
  // その直前の 1 字から見る）
  if (ESCAPED_SEPARATOR.test(command.slice(Math.max(pushEnd - 1, 0), ghAt))) return false;

  const separators = command.slice(pushEnd, lastGhAt).match(SEPARATOR_RUN) ?? [];
  return separators.length >= 1 && separators.every((s) => s === "&&");
}

const ESCAPED_SEPARATOR = new RegExp(String.raw`[\\\x60]${SEPARATOR_CLASS}`);
const HAS_QUOTE_OR_ESCAPE = /["'\\`]/;

const ALLOW = Object.freeze({ action: "allow" });
const block = (reason) => ({ action: "block", reason });

// ---------------------------------------------------------------------------
// コマンドの形だけで判定できる規範（#768）。ルート CLAUDE.md の常時ロード面から降ろした。
//
// **これらは全 Bash/PowerShell コマンドで走る**（従来の判定は `gh pr create` 検出の後ろにしか
// 無かった）。ゆえに全域関数でなければならない — throw すれば main() の catch が exit 2 を書いて
// セッションの全コマンドが止まり、hang すれば hook の timeout まで全コマンドが待つ。
// すべて正規表現とハッシュ参照だけで書き、入力長と候補数に対して線形に保つ。
// ---------------------------------------------------------------------------

// heredoc 演算子。`<<<`（herestring）と C++/Rust のシフト演算子を巻き込まないよう、
// 前後の `<` を lookaround で落とし、区切り語は識別子の形に限る。
const HEREDOC_OP = /(?<![<>])<<(?!<)-?[ \t]*(['"]?)([A-Za-z_]\w*)\1/g;
// 演算子と区切り語の直後に来てよいもの: 区切り・リダイレクト・改行・文末。
// **引用の閉じ（`"` / `'`）は入っていない** — これが `grep "x << y" f | head` を誤検出から守る。
// **`)` も入れない** — `node -e "console.log(1<<n)"` のようなシフト演算子を誤爆する（実測）。
// 代償として `(cat <<EOF)` のようなサブシェル内の heredoc はこの分岐で拾えないが、終端行の
// 索引が拾うので取りこぼしにはならない。
const HEREDOC_FOLLOW = /^[ \t]*(?:[<>|&;]|\r?\n|$)/;
// 語だけの行 = heredoc 終端行の候補。
const LONE_WORD_LINE = /^[\t ]*([A-Za-z_]\w*)[\t ]*$/gm;

/**
 * bash の heredoc を使っているか。
 *
 * **全候補を回す。** 最初の候補だけを見ると `grep -rn "x << y" src && cat <<EOF…` のように
 * 囮のシフト演算子が先行したときに本物を取り落とす（fail-open。実測で確認した）。
 *
 * 終端行の索引は**最初に必要になったときだけ 1 パスで作る**。候補ごとに全文を走査すると
 * O(候補数 × 長さ) になり、候補 2 万件・21 万字で 1812ms かかった（実測。この形は 4.5ms）。
 * 索引は語ごとに**最後の**出現位置を持つ — 同じ語が演算子の前後どちらにも現れる場合、
 * 後ろの出現が終端行なので、最初の出現を保持すると取り落とす。
 */
export function usesHeredoc(command) {
  let loneWords = null;
  for (const m of command.matchAll(HEREDOC_OP)) {
    const after = m.index + m[0].length;
    if (HEREDOC_FOLLOW.test(command.slice(after))) return true;
    if (loneWords === null) {
      loneWords = new Map();
      for (const line of command.matchAll(LONE_WORD_LINE)) loneWords.set(line[1], line.index);
    }
    const at = loneWords.get(m[2]);
    if (at !== undefined && at >= after) return true;
  }
  return false;
}

// `\` をパス区切りに使った形。**広く `\` を見ない** — 正規表現エスケープ（`grep -E "\d+"`）や
// `find . -exec rm {} \;` を巻き込むためである。ドライブレター絶対パスと、環境変数展開に
// 続く区切りの 3 形に絞る。散文中の `C:\path` も止まるが fail-closed 方向ゆえ受容する。
//
// ドライブレターの形には**前後の条件が要る**。素の `[A-Za-z]:\\` は「語の末尾 1 文字 + `:` +
// 正規表現エスケープ」と区別できず、`rg "version:\s+" src` を止めた（実測）——拒否文言は
// 「`/` で統一せよ」なので、**復帰手順が適用できない拒否**になっていた。
// `(?<!\w)` が語の途中を落とし、`{2,}` が `a:\s` のような 1 文字続きを落とす。
// 代償: `cd C:\`（ドライブルート）と `C:\a` は検出しない（過小検出・受容する）。
// `.\scripts\x.ps1` のような相対形と、接頭辞を持たない `docs\x.md` も見ない。`.\` は PowerShell では
// 動くので、誤爆の代償が大きい。
const BACKSLASH_PATH = [/(?<!\w)[A-Za-z]:\\[\w.$%~-]{2,}/, /\$env:\w+\\/i, /%\w+%\\/];

/** パス区切りに `\` を使っているか。 */
export function usesBackslashPath(command) {
  return BACKSLASH_PATH.some((re) => re.test(command));
}

// 旧い前置と引用符で囲んだ値を読む前置のどちらかで当たれば対象（`ENV_PREFIX_QUOTED` の doc）
const PYTHON_AT_CMD_FORMS = [ENV_PREFIX, ENV_PREFIX_QUOTED].map((env) => new RegExp(`${AT_CMD_POS}${env}(?:python3?|py)\\b`));
// 非 ASCII を安全に出す設定。どれか 1 つあれば足りる（`-X utf8` も等価な解である）。
const PY_UTF8 = /PYTHONIOENCODING\s*=|PYTHONUTF8\s*=|-X\s*utf8/i;
const NON_ASCII = /[^\x00-\x7F]/;

/**
 * Python を起動し、非 ASCII を含むのに出力エンコーディングを指定していないか。
 *
 * コマンド文字列に非 ASCII が現れない形（`python foo.py` でスクリプト側が出す）は見えない —
 * 過小検出として受容する（コマンドの形からは判定材料が無い）。
 */
export function needsPyEncoding(command) {
  return PYTHON_AT_CMD_FORMS.some((re) => re.test(command)) && NON_ASCII.test(command) && !PY_UTF8.test(command);
}

// `git -C <tree> push` を意図的に外す GIT_PUSH とは違い、こちらは**すべての** git 呼び出しを
// 拾う。`--no-verify` はどのツリーに対しても人間専用であり、`-C` の有無で変わらない。
// 旧い前置と引用符で囲んだ値を読む前置の両方で探す（`ENV_PREFIX_QUOTED` の doc）
const GIT_AT_CMD_FORMS = [ENV_PREFIX, ENV_PREFIX_QUOTED].map((env) => new RegExp(`${AT_CMD_POS}${env}(git)\\b`, "g"));

/**
 * コマンド位置の `git` ごとに「`git` から次の区切りまで」を切り出す。
 *
 * セグメントに閉じて判定するのが要点である — コマンド全体を見ると
 * `grep -n "--no-verify" CLAUDE.md` のような「言及」で発火する（#482）。
 * 引用内の区切り（`git commit -m "a;b" --no-verify`）と、行継続をまたぐ形（`git commit \` + 改行 +
 * `--no-verify`。PowerShell のバッククォート継続も同型）でセグメントが早く切れる過小検出は、
 * `sh -c` と同格の意図的迂回として受容する（引用・継続の解釈は shell パーサ相当になる）。
 * 引用符で語を割る形（`git "pull"`）は、呼び出し側が `unquotedView` の見え方でもこの関数を呼んで拾う（#1523）。
 * 見え方でも、引用内の区切りが早く切る過小検出は変わらない（区切り文字を消さないので）。
 */
export function gitSegments(command) {
  const starts = new Set();
  for (const re of GIT_AT_CMD_FORMS) {
    for (const m of command.matchAll(re)) starts.add(m.index + m[0].length - m[1].length);
  }
  return [...starts].sort((a, b) => a - b).map((at) => command.slice(at, segmentEnd(command, at)));
}

const NO_VERIFY = /(?:^|\s)--no-verify(?:\s|$)/;
// commit では `-n` は `--no-verify` そのもの（`-nm` のような結合形も同じ）。
// **push の `-n` は `--dry-run`** なので、短縮形の判定は commit セグメントに限る。
const SHORT_FLAG_N = /(?:^|\s)-[A-Za-z]*n[A-Za-z]*(?:\s|$)/;
// subcommand の前に来るグローバルフラグは FLAG で読み飛ばす。`(?:-\S+\s+)*` では
// `git -C /x commit` のスペース区切りの値を飛ばせず取りこぼした（実測 fail-open）。
// 旧い FLAG と引用符で囲んだ値を読む FLAG のどちらかで当たれば、その subcommand とみなす（`ENV_PREFIX_QUOTED` の doc）
const GIT_COMMIT_FORMS = [FLAG, FLAG_QUOTED].map((flag) => new RegExp(`^git\\s+${flag}commit\\b`));
const GIT_PULL_FORMS = [FLAG, FLAG_QUOTED].map((flag) => new RegExp(`^git\\s+${flag}pull\\b`));
const FF_ONLY = /(?:^|\s)--ff-only(?:\s|$)/;

/**
 * 元の文字列と `unquotedView` の見え方の両方の git セグメント（#1523）。`git "pull"`・`--no-ver""ify` は見え方でだけ
 * 当たる。見え方だけにはしない——見え方では `git pull origin "x --ff-only"` が `--ff-only` 付きに見え、今は止めている
 * 非 FF の pull を通す。代償として、引用の内側の言及が見え方ではフラグに見えて止まる（`git commit -m "--no-verify"`・
 * `git commit -m "fix don't use -n"`）。fail-closed の向きゆえ受容し、テストで意図として固定する。
 */
function gitSegmentsInBothViews(command) {
  return [...new Set([command, unquotedView(command)])].flatMap(gitSegments);
}

/** `.githooks/` を迂回する形を使っているか。 */
export function usesNoVerify(command) {
  return gitSegmentsInBothViews(command).some(
    (s) => NO_VERIFY.test(s) || (GIT_COMMIT_FORMS.some((re) => re.test(s)) && SHORT_FLAG_N.test(s)),
  );
}

/** `--ff-only` の無い `git pull` か。ブランチは見ない（過剰検出を受容する）。 */
export function pullWithoutFfOnly(command) {
  return gitSegmentsInBothViews(command).some((s) => GIT_PULL_FORMS.some((re) => re.test(s)) && !FF_ONLY.test(s));
}

// 未コミットの変更を捨てる形（#1551）。サブコマンドより後ろの引数だけを見る——前に来るグローバルフラグの値
// （`git -C . checkout main` の `.`）をパスと取り違えないため。
// `checkout` は `checkout-index` と分ける（`(?![\w-])`）。
const subcommandForms = (sub) => [FLAG, FLAG_QUOTED].map((flag) => new RegExp(`^git\\s+${flag}${sub}(?![\\w-])`));
const GIT_RM_FORMS = subcommandForms("rm");
const GIT_CHECKOUT_FORMS = subcommandForms("checkout");
const GIT_CHECKOUT_INDEX_FORMS = subcommandForms("checkout-index");
const GIT_RESTORE_FORMS = subcommandForms("restore");
// 短縮形はまとめて書ける（`-rf`・`-SW`）。大文字小文字を区別する（restore の `-s` は `--source`）
const RM_FORCE = /(?:^|\s)(?:--force|-[A-Za-z]*f[A-Za-z]*)(?=\s|$)/;
const RM_CACHED = /(?:^|\s)--cached(?=\s|$)/;
const PATHSPEC_AFTER_DASHDASH = /(?:^|\s)--\s+\S/;
const DOT_PATH = /(?:^|\s)\.(?:\/\S*)?(?=\s|$)/;
const RESTORE_STAGED = /(?:^|\s)(?:--staged|-[A-Za-z]*S[A-Za-z]*)(?=\s|$)/;
const RESTORE_WORKTREE = /(?:^|\s)(?:--worktree|-[A-Za-z]*W[A-Za-z]*)(?=\s|$)/;
// `workspace` で始まるパス語（`./` の前置も可。区切りの `\` と大文字小文字の違いも拾う）。`workspaceX` には当てない。
// 捕捉 1 は `workspace` の後ろの残り
const WORKSPACE_WORD = /(?:^|\s)(?:\.[\\/])?workspace(?=[\\/\s]|$)(\S*)/gi;
// `workspace/` の下の、plan.md でない具体的なファイル名（glob の文字・展開の文字 `{}$`・区切り・`.`・`..` を含まない）
const CONCRETE_NAME = /^[^*?[\]{}$\\/]+$/;

/**
 * パス語が `workspace/plan.md` を消しうるか。fail-closed に倒し、plan.md でない具体的なファイル（`workspace/research.md`）
 * だけを対象外にする。`workspace`・`workspace/`・`workspace/*`・`workspace/.`・入れ子のパスは、plan.md を含みうるので当てる
 */
function coversPlan(rest) {
  const name = rest.slice(1);
  if (name === "" || name === "." || name === ".." || !CONCRETE_NAME.test(name)) return true;
  return name.toLowerCase() === "plan.md";
}

/** サブコマンドが forms に当たれば、その後ろの引数の文字列。当たらなければ null */
function argsAfter(forms, segment) {
  for (const re of forms) {
    const m = re.exec(segment);
    if (m) return segment.slice(m[0].length);
  }
  return null;
}

/**
 * 未コミットの変更を捨てる形か（#1551）。捨てた変更は戻せない。
 * `git checkout <path>`（`--` も `.` も無い形）はブランチ名と区別できないので見ない。`git checkout -p` も見ない
 * （#1551 の範囲外。足りないと分かったときに足す）。いずれも受容する過小検出である。
 */
export function discardsUncommitted(command) {
  return gitSegmentsInBothViews(command).some((s) => {
    const rm = argsAfter(GIT_RM_FORMS, s);
    if (rm !== null && RM_FORCE.test(rm)) return true;
    const checkout = argsAfter(GIT_CHECKOUT_FORMS, s);
    if (checkout !== null && (PATHSPEC_AFTER_DASHDASH.test(checkout) || DOT_PATH.test(checkout))) return true;
    if (argsAfter(GIT_CHECKOUT_INDEX_FORMS, s) !== null) return true;
    const restore = argsAfter(GIT_RESTORE_FORMS, s);
    return restore !== null && (!RESTORE_STAGED.test(restore) || RESTORE_WORKTREE.test(restore));
  });
}

/**
 * `git rm` で `workspace/` を消す形か（#1551）。I/O を持たない。計画の状態は `decide` が読む。
 * `--cached` は作業ツリーの `plan.md` を残すので対象外。`workspace` を名指さない形（`git rm -r .`）、
 * `git -C <dir> rm`（`readPlanState` が読むリポジトリと違いうる）、`workspace` の前に別の成分が付くパス
 * （絶対パス・`../repo/workspace`）は見ない（受容する過小検出）。
 */
export function removesWorkspace(command) {
  return gitSegmentsInBothViews(command).some((s) => {
    const rm = argsAfter(GIT_RM_FORMS, s);
    return rm !== null && !RM_CACHED.test(rm) && [...rm.matchAll(WORKSPACE_WORD)].some((m) => coversPlan(m[1]));
  });
}

/**
 * コマンド位置の `gh pr merge` か（#1551）。元の文字列と `unquotedView` の見え方の両方で探す（`ghPrCreateSites` と同じ）。
 * `merge:pr` は gh を Bash/PowerShell ツールの外で呼ぶので、この判定に当たらない。
 */
export function mergesPrByHand(command) {
  // 正規表現の走査の前の安い前判定。`merge` の語が無ければ当たりようがない。旧い FLAG の二乗（受容した残余）を、
  // 全コマンドで走るこの判定へもう 1 本足さないため（#1552 の CI で、病的入力の時間の検査が上限を越えた）
  // 前判定は `unquotedView` の見え方で行う。元の文字列だけで見ると `gh pr mer"ge"` を弾いてしまう（見え方は文字を消すだけ
  // なので、どちらかの見え方に `merge` があれば、見え方にも必ずある）
  if (!unquotedView(command).includes("merge")) return false;
  return commandSites(GH_PR_MERGE_FORMS, command).length > 0;
}

const GIT_REBASE_FORMS = subcommandForms("rebase");
// 進行中の rebase を終える・覗く操作。止めると、始まってしまった rebase から抜けられない
const REBASE_CONTROL = /(?:^|\s)--(?:abort|continue|skip|quit|edit-todo|show-current-patch)(?=\s|$)/;

/**
 * コマンド位置の `git rebase` か（ルート CLAUDE.md「Git/GitHub 運用」・#1357）。push 済みのブランチを rebase すると
 * force-push が要り、auto mode の分類器がそれを拒む。upstream の有無は見ない——規則は「main を取り込むときは merge する」と
 * 無条件で、squash マージなので未 push のブランチでも rebase は要らない（I/O を足さずに形だけで決める）。
 * 進行中の rebase を終える操作（`REBASE_CONTROL`）は通す。`git pull --rebase` は `pullWithoutFfOnly` が止める。
 */
export function rebasesBranch(command) {
  return gitSegmentsInBothViews(command).some((s) => {
    const args = argsAfter(GIT_REBASE_FORMS, s);
    return args !== null && !REBASE_CONTROL.test(args);
  });
}

// origin/main を起点にした差分と範囲の形。`diff` と `log` を `diff-tree`・`difftool`・`shortlog` と分ける（`(?![\w-])`）
const GIT_DIFF_FORMS = subcommandForms("diff");
const GIT_LOG_FORMS = subcommandForms("log");
// main の側。名前そのものに限る。`origin/main~1` のような祖先の指定は、版を意図して選んだ形として見ない
const MAIN_REV = /^(?:(?:refs\/remotes\/)?origin\/main|(?:refs\/heads\/)?main)$/;
// 空白区切りの 2 語目を rev とみなす形。パスと区別できない語（`src/x`）は rev とみなさない。`feat/`・`fix/`・`chore/` は
// このリポジトリでよく使うブランチの接頭辞で、その名前のディレクトリは無い。ほかの接頭辞（`claude/` など）のブランチ名は
// rev とみなさないので、`git diff origin/main claude/x` は止まらない（パスと区別できないため受容する）
const OTHER_REV = /^(?:(?:HEAD|@|ORIG_HEAD|FETCH_HEAD|MERGE_HEAD|[0-9a-f]{7,40})(?:[~^]\d*)*|(?:origin|refs|feat|fix|chore)\/\S+)$/;
// diff を 2 つの木の比較にしない形（merge-base と比べる・リポジトリの外のファイルを比べる）
const DIFF_NOT_TWO_TREES = /(?:^|\s)--(?:merge-base|no-index)(?=\s|$)/;
// 対称差の左右を区別して出す形。他の PR のコミットが混ざっても見分けられ、2 点形へ直すと意図が壊れる
const LOG_SIDES_MARKED = /(?:^|\s)--(?:left-right|left-only|right-only|cherry-pick|cherry-mark|cherry)(?=\s|$)/;

// 語の末尾の、コマンド置換の閉じ（`)` とその後ろの引用符）。`x=$(git diff HEAD..origin/main)` の `origin/main)` を読むため
const SUBSTITUTION_CLOSE = /\)[)"'`]*$/;

/**
 * サブコマンドより後ろの、`--` より前の語（`--` の後ろはパス）。引用符を含む語と、引用の内側の語は返さない——
 * `git log -S "git log origin/main...HEAD"` の引用の内側は rev ではない。引用の対応は、`"` と `'` の数だけで見る
 * （エスケープは解釈しない）。語の末尾のコマンド置換の閉じは外してから見る
 */
function revWords(args) {
  const out = [];
  let open = null;
  for (const word of args.split(/\s+/)) {
    if (word === "") continue;
    if (open !== null) {
      if (word.includes(open)) open = null;
      continue;
    }
    if (word === "--") break;
    const w = word.replace(SUBSTITUTION_CLOSE, "");
    const quote = w.match(/["']/)?.[0];
    if (quote !== undefined) {
      if (w.split(quote).length % 2 === 0) open = quote;
      continue;
    }
    out.push(w);
  }
  return out;
}

/** 語が `A<dots>B` の範囲で、どちらかの側が main か。点の数はちょうど `dots` 個（`..` と `...` を取り違えない） */
function mainRange(word, dots) {
  if (word.startsWith("-")) return false;
  const sides = word.split(".".repeat(dots));
  if (sides.length !== 2 || sides.some((s) => s.startsWith(".") || s.endsWith("."))) return false;
  return sides.some((s) => MAIN_REV.test(s));
}

/**
 * main / origin/main を片側に置き、2 つの木を直接比べる `git diff` か（2 点形 `A..B`、または空白区切りの 2 つの rev）。
 * 2 点形の diff は merge-base を取らないので、origin/main が先へ進むと自分の変更が消え、他の PR の変更が逆向きに出る。
 * main を含まない 2 つの版の比較（`git diff <sha1> <sha2>`・`git diff HEAD`）は意図した比較として見ない。
 * 空白区切りでは、2 語目がパスと区別できる rev の形（`OTHER_REV`）のときだけ当てる。1 つの rev だけの形
 * （`git diff origin/main`。作業ツリーとの比較）も見ない。
 *
 * 他の git の判定と違い、`unquotedView` の見え方では探さない。見え方では引用の内側の言及（`git log --grep "origin/main..HEAD"`）が
 * 範囲の語に見え、拒否文言の手（点の数を直す）が当てはまらない拒否になる。この形を引用符で割って書く動機は無い（直すのは
 * 点 1 つ）ので、引用符で語を割る形（`git "diff"`・`"origin/main..HEAD"`）を通すのは受容する過小検出である。
 * 区切りを含む引用の内側の言及（`git commit -m "x; git diff origin/main..HEAD y"`）は、`AT_CMD_POS` の過剰検出で止まる
 * （範囲の語が閉じの引用符に接していれば、`revWords` が引用の語として外す）。
 */
export function diffsMainTwoTrees(command) {
  // 全コマンドで走るので、`main` の語が無ければ正規表現を回さない（`mergesPrByHand` の前判定と同じ理由）
  if (!command.includes("main")) return false;
  return gitSegments(command).some((s) => {
    const args = argsAfter(GIT_DIFF_FORMS, s);
    if (args === null || DIFF_NOT_TWO_TREES.test(args)) return false;
    const words = revWords(args);
    if (words.some((w) => mainRange(w, 2))) return true;
    const revs = words.filter((w) => !w.startsWith("-") && !w.includes(".."));
    if (revs.length < 2) return false;
    const [a, b] = revs;
    const isRev = (w) => MAIN_REV.test(w) || OTHER_REV.test(w);
    return (MAIN_REV.test(a) && isRev(b)) || (MAIN_REV.test(b) && isRev(a));
  });
}

/**
 * main / origin/main を片側に置いた `git log` の 3 点形（`A...B`）か。log の 3 点形は対称差なので、origin/main が先へ進むと
 * 他の PR のコミットが混ざる。左右を区別して出す形（`LOG_SIDES_MARKED`）は、対称差を意図して使う形として見ない。
 * 見え方で探さない理由と、引用の扱いは `diffsMainTwoTrees` の doc と同じである。
 */
export function logsMainSymmetric(command) {
  if (!command.includes("main")) return false;
  return gitSegments(command).some((s) => {
    const args = argsAfter(GIT_LOG_FORMS, s);
    if (args === null || LOG_SIDES_MARKED.test(args)) return false;
    return revWords(args).some((w) => mainRange(w, 3));
  });
}

/**
 * 拒否文言。**「なぜ止めたか」と「代わりに何をするか」を必ず持つ**（#768）。
 *
 * 規範を常時ロード面から降ろす設計は、この文言がその場で教えることに賭けている。
 * ここが痩せると、規範は機構へ移らずに消えるだけになる。
 */
const SHAPE_REMEDY = Object.freeze({
  heredoc:
    "bash の HEREDOC は Windows で引用境界が壊れ、終端マーカーがコミットメッセージ本文へ漏れる事故が起きています。" +
    "複数行テキストは Write ツールで一時ファイルへ書き、`git commit -F <path>` / `--body-file <path>` で渡してください" +
    "（ファイルの中身なら Write ツールで直接書く）。" +
    "**コマンドに書くパスは、先頭から末尾まで区切りを `/` にしてください**（絶対パスなら `C:/Users/...` の形）。",
  backslashPath:
    "パス区切りの `\\` はエスケープが要るため壊れやすく、Bash では黙って食われて**エラーではなく誤った結果**になります" +
    "（**この判定は Bash / PowerShell の両方に発火します**——ツールを替えても要件は変わりません）。" +
    "`/` で統一してください — PowerShell でも Git / Node / Cargo は `/` を受け付けます。",
  pyEncoding:
    "cp932 コンソールで非 ASCII（`—`・日本語など）を print すると `UnicodeEncodeError` で落ちます。" +
    "`PYTHONIOENCODING=utf-8` を前置してください（`PYTHONUTF8=1` か `python -X utf8` でも同じです）。",
  noVerify:
    "`--no-verify`（commit では `-n` も同義）は `.githooks/` の main 保護を迂回します。**人間専用であり、エージェントは使用してはなりません**。" +
    "hook が拒んだなら、迂回せずその理由を解消してください。main へ入れたい変更は feature ブランチと PR を経由します。" +
    "（引用符で囲んだ言及も止まります。コミットメッセージで触れるなら `-F <path>` で渡し、文字列を探すなら Grep ツールを使ってください。）",
  pull:
    "非 FF の `git pull` はマージコミットを作り、main では `.githooks/pre-merge-commit` が拒否します。" +
    "`git pull --ff-only` を使ってください（**この判定はブランチを問わず発火します**。FF できないほど発散しているなら、" +
    "feature ブランチでは `git fetch` してから `git merge` を明示的に打ち（rebase は force-push が要るので使いません）、" +
    "main では `.githooks/` が rebase も非 FF merge も拒むので、想定外のコミットが local main に入っていないかを先に確認してください）。",
  discard:
    "未コミットの変更を捨てる形です（`git rm -f`・`git checkout -- <path>`・`git checkout .`・`git checkout-index`・" +
    "`--staged` だけでない `git restore`）。捨てた変更は戻せません。まず `git status` で何が未コミットかを確かめ、" +
    "残すなら WIP コミットにしてください。ステージだけ外すなら `git restore --staged <path>` か `git reset` を使ってください" +
    "（どちらも作業ツリーには触りません）。委譲先の worktree で、自分が入れた変異を戻すときだけは、" +
    "`git show HEAD:<path>` の内容を Write ツールで書き戻してください。それ以外で変更を捨てたいときは、捨てずにユーザーへ確かめてください。",
  ghPrMerge:
    "手打ちの `gh pr merge` は止めています。閉じる issue の照合とマージ後の検証を通すため、`/merge-pr` から" +
    "`npm run merge:pr -- <PR> --closes <N,...|none> --body-file <path>` を使ってください（PowerShell からは `--` を `'--'` と引用する）。" +
    "ツールを経ないマージ（Web UI・手打ち）は人間だけが行います。" +
    "マージするのは、ユーザーが `/merge-pr` でマージを頼んだときだけです。頼まれていなければ、マージせずにユーザーへ確かめてください。",
  rebase:
    "`git rebase` は止めています。push 済みのブランチを rebase すると force-push が要り、auto mode の分類器がそれを拒みます（#1357）。" +
    "main を取り込むなら、`git fetch origin` してから `git merge origin/main` を打ってください（squash マージなので、merge コミットは main に残りません）。" +
    "進行中の rebase を終える `--abort`・`--continue`・`--skip`・`--quit` は止めません。",
  diffMainTwoTrees:
    "main / origin/main を片側に置いた 2 点形（`A..B`）や空白区切りの 2 つの rev の `git diff` は、merge-base を取らずに 2 つの木を比べます。" +
    "origin/main が先へ進むと自分の変更が消え、他の PR の変更が逆向きに出ます。" +
    "`git fetch origin` してから、3 点形の `git diff origin/main...<rev>` で取ってください（ローカルの `main` は fetch では進まないので、起点は `origin/main` にする）。" +
    "2 語目がパスなら、前に `--` を置いてください（`git diff origin/main -- <path>`）。" +
    "版を意図して直接比べるなら、`git rev-parse origin/main` で sha にしてから渡してください。" +
    "（引用符で囲んだ言及も、区切りを含むと止まります。コミットメッセージで触れるなら `-F <path>` で渡してください。）",
  logMainSymmetric:
    "main / origin/main を片側に置いた `git log` の 3 点形（`A...B`）は対称差なので、他の PR のコミットが混ざります。" +
    "`git fetch origin` してから、2 点形の `git log origin/main..<rev>` で取ってください（ローカルの `main` は fetch では進まないので、起点は `origin/main` にする）。" +
    "対称差を意図して見るなら、左右を区別する `--left-right`（か `--cherry-pick` などの左右を分けるフラグ）を付けてください。" +
    "（引用符で囲んだ言及も、区切りを含むと止まります。コミットメッセージで触れるなら `-F <path>` で渡してください。）",
});

/** `git rm` で `workspace/` を消そうとしたのに、`plan.md` に未チェックが残っているときの文言（#1551） */
const workspaceRemoveRemedy = (unchecked) =>
  `workspace/plan.md に未チェックの項目が ${unchecked} 件残ったまま、workspace/ を消そうとしています。` +
  "消すと、PR 前ゲートが計画を見られなくなります。項目を完了させて [x] にするか、やらないと決めた項目は計画から外し、" +
  "理由を ADR か issue へ記録してから消してください。";

/**
 * コマンドの形だけで決まる判定（#768）。I/O を要さないので git / plan.md を読む前に走る。
 *
 * `platform` を**値で**受けるのは `process.platform` が失敗しないためである — `readGitState` の
 * ような `{ ok: false }` を持つ reader 形にすると、失敗しえないものへ失敗の表現を与えて嘘になる。
 *
 * **`platform` が渡されないときは Windows 専用判定を発火させない。** これは「判定不能」ではなく
 * 「規範の対象外」であり、block にすると非 Windows で false block になる。製品コードでこの状態へ至るのは、
 * 呼び出し側が `decide` へ platform を渡さないときである。`main()` のその配線は、ソースカナリアと
 * process 級 e2e（`npm test` は ubuntu と windows の両方で走る）が固定する。
 *
 * 一致は最初の 1 件で返す。複数該当しても、直せば次が出るので取りこぼしにはならない。
 */
export function judgeCommandShape(command, platform) {
  if (usesNoVerify(command)) return block(SHAPE_REMEDY.noVerify);
  if (pullWithoutFfOnly(command)) return block(SHAPE_REMEDY.pull);
  if (discardsUncommitted(command)) return block(SHAPE_REMEDY.discard);
  if (mergesPrByHand(command)) return block(SHAPE_REMEDY.ghPrMerge);
  if (rebasesBranch(command)) return block(SHAPE_REMEDY.rebase);
  if (diffsMainTwoTrees(command)) return block(SHAPE_REMEDY.diffMainTwoTrees);
  if (logsMainSymmetric(command)) return block(SHAPE_REMEDY.logMainSymmetric);

  // 以下は Windows 固有の失敗様態（cp932 コンソール・`\` を食う shell）にのみ当たる。
  if (platform !== "win32") return null;
  if (usesHeredoc(command)) return block(SHAPE_REMEDY.heredoc);
  if (usesBackslashPath(command)) return block(SHAPE_REMEDY.backslashPath);
  if (needsPyEncoding(command)) return block(SHAPE_REMEDY.pyEncoding);
  return null;
}

/**
 * 判定の SSOT。reader（`readGitState` / `readPlanState` / `readVerifyState`）を注入することで、
 * 分岐表全体が git 無しでテストできる。引数は options オブジェクトである（#1299。位置引数のまま
 * 5 本目を足すと、省略可能な `platform` の後ろに穴が開く）。
 *
 * 「管轄外」と「判定不能」を混同しない。前者は allow（対象ツール以外・形の判定に当たらず、`workspace/` の
 * `git rm` でも `gh pr create` でもないもの）、後者は block（見えないものは通さない）。**reader は 3 つとも必須で、
 * `gh pr create` の経路で渡されていなければ block する**。`workspace/` の `git rm` の経路では `readPlanState` を
 * 同じく必須とする（配線忘れを allow にしない）。
 *
 * `platform` は `judgeCommandShape` へそのまま渡る（省略時の意味はそちらの注釈が SSOT）。
 */
export function decide(payload, { readGitState, readPlanState, readVerifyState, platform } = {}) {
  const tool = payload?.tool_name;
  if (!TARGET_TOOLS.includes(tool)) return ALLOW; // 管轄外

  const command = payload?.tool_input?.command;
  if (typeof command !== "string") {
    return block(`${tool} の tool_input.command を読めませんでした。何が実行されるか判定できません。`);
  }

  // コマンドの形だけで決まる判定（#768）。I/O を要さないのでここに置く。
  const shape = judgeCommandShape(command, platform);
  if (shape) return shape;

  // `workspace/` を `git rm` で消すときの計画の状態（#1551）。`/implement` は `workspace/` を消してから PR を作るので、
  // 下の PR 作成時の plan.md の照合は、正しい手順では plan.md を見られない。消す瞬間に見る。
  // 当たらなければ、または未チェックが無ければ、ALLOW で打ち切らずに後ろへ進む（同じチェーンの `gh pr create` を見るため）
  if (removesWorkspace(command)) {
    if (typeof readPlanState !== "function") return block("readPlanState が渡されていません（hook の配線の欠陥）。判定できません。");
    const plan = readPlanState();
    if (!plan.ok) return block(`${plan.reason}。計画の完了状態を判定できません。`);
    if (plan.exists && plan.unchecked > 0) return block(workspaceRemoveRemedy(plan.unchecked));
  }

  const sites = ghPrCreateSites(command);
  if (sites.length === 0) return ALLOW; // ここから先の PR 作成の判定の管轄外

  // cwd 変更は、検出した見え方それぞれの中で位置を比べる（#1499）
  for (const { text, at } of sites) {
    const cwdAt = tokenStart(CWD_CHANGE, text);
    if (cwdAt >= 0 && cwdAt < at) {
      return block("PR 作成の前に作業ディレクトリを変更しています。どのリポジトリに PR が作られるか判定できません。");
    }
  }

  // reader はすべて必須（#1299）。渡されなければ止める——配線忘れを allow にも未捕捉の例外にもしない
  for (const [name, reader] of Object.entries({ readPlanState, readVerifyState, readGitState })) {
    if (typeof reader !== "function") return block(`${name} が渡されていません（hook の配線の欠陥）。判定できません。`);
  }

  const plan = readPlanState();
  if (!plan.ok) return block(`${plan.reason}。計画の完了状態を判定できません。`);
  if (plan.exists && plan.unchecked > 0) {
    return block(
      `workspace/plan.md に未チェックの作業項目が ${plan.unchecked} 件残っています。` +
        `項目を完了させて [x] にするか、やらないと決めた項目は計画から外して理由を記録してから、PR を作成してください。`,
    );
  }

  // ツールの要約の照合（#1299）。`hasSafeChain` の allow より前に置く——安全なチェーンは「push が先に走る」ことしか
  // 保証せず、検証とは無関係である
  const verified = readVerifyState();
  if (!verified.ok) return block(`${verified.reason}`);

  // push が `&&` で先行する。元の文字列で検出し、かつ検出したすべての見え方で成り立つときだけ認める——見え方でだけ
  // 当たる gh が push より前にあれば（`gh pr "create"; git push && gh pr create`）、それはチェーンの外で走る
  if (sites.some((s) => s.text === command) && sites.every((s) => hasSafeChain(s.text))) return ALLOW;

  const state = readGitState();
  if (!state.ok) return block(`git の状態を確認できませんでした（${state.reason}）。${REMEDY}`);
  if (!state.upstream) return block(`upstream が未設定です（またはリポジトリ外です）。${REMEDY}`);
  if (state.unpushed) return block(`未 push のコミットがあります。空 PR / \`Closes\` 誤 close を防ぐため止めました。${REMEDY}`);

  return ALLOW;
}

/** upstream の有無と未 push コミットの有無。判定できないときは `{ ok: false }`。 */
export function readGitState(cwd) {
  const git = (args) =>
    spawnSync("git", args, { cwd, encoding: "utf8", shell: false, timeout: GIT_TIMEOUT_MS });

  const upstream = git(["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]);
  if (upstream.error) {
    return { ok: false, reason: `git rev-parse を実行できません: ${upstream.error.code ?? upstream.error.message}` };
  }
  // 非ゼロは「upstream 未設定」または「リポジトリ外」。どちらも block にするため区別しない。
  if (upstream.status !== 0) return { ok: true, upstream: null, unpushed: false };

  const log = git(["log", "@{u}..HEAD", "--oneline"]);
  if (log.error) {
    return { ok: false, reason: `git log を実行できません: ${log.error.code ?? log.error.message}` };
  }
  if (log.status !== 0) return { ok: false, reason: `git log が exit ${log.status} で失敗しました` };

  return { ok: true, upstream: upstream.stdout.trim(), unpushed: log.stdout.trim().length > 0 };
}

/** 行頭（インデント許容）の未チェック項目。plan.md のコードブロック内の一致は過剰検出として受容する。 */
export function countUnchecked(text) {
  return (text.match(/^\s*[-*]\s+\[ \]/gm) ?? []).length;
}

/**
 * 祖先を遡り relTarget を含むディレクトリを返す。見つからなければ null。
 */
export function findUp(startDir, relTarget) {
  let dir = path.resolve(startDir);
  for (;;) {
    if (existsSync(path.join(dir, relTarget))) return dir;
    const parent = path.dirname(dir);
    if (parent === dir) return null;
    dir = parent;
  }
}

/**
 * リポジトリルート（cwd から最近接の `.git` へ遡って導出）の `workspace/plan.md` の完了状態。
 * cwd がサブディレクトリ（例: src-tauri/）でもゲートが黙って外れないようにする（I2）。
 * `.git` が見つからなければ cwd 自身を root とみなす（リポジトリ外での誤爆を作らない）。
 * plan.md が無ければ管轄外、存在するのに読めなければ判定不能。
 * 見るのは `workspace/plan.md` だけで、これは射程の欠落ではなく設計である（2026-08-09 に利用者が明示）。
 */
export function readPlanState(cwd) {
  const root = findUp(cwd, ".git") ?? cwd;
  const file = path.join(root, "workspace", "plan.md");
  if (!existsSync(file)) return { ok: true, exists: false, unchecked: 0 };
  try {
    return { ok: true, exists: true, unchecked: countUnchecked(readFileSync(file, "utf8")) };
  } catch (e) {
    return { ok: false, reason: `workspace/plan.md を読めません: ${e.code ?? e.message}` };
  }
}

/** 要約の照合で git を呼ぶときの上限。hook 全体の上限は 30 秒（`.claude/settings.json`）で、越えると
 *  非ブロッキングのエラー＝検出されなくなる。`readGitState`（2 本 × 10 秒）と合わせても収まるよう、3 本
 *  （ブランチ・本体のルート・差分）× 3 秒にする（#1436 で本体のルートの 1 本が増えた） */
export const VERIFY_GIT_TIMEOUT_MS = 3_000;

const VERIFY_REMEDY =
  "変更をコミットしてから、その作業ツリーで `npm run verify:tree -- run --sha HEAD --categories <該当カテゴリ>` を回し、" +
  "green の要約を作ってください（カテゴリは `docs/build-commands.md`「変更後の検証チェックリスト」で判定する。E と F はツールが常に回す）。";

/**
 * ツールの要約の中身の判定（#1299）。照合を続けてよければ null、止めるなら理由を返す。
 * 照合するのはツールの A〜G だけである——委譲のレビューが見た sha は見ない（利用者の裁定・#1303）。
 * 照合に例外の口は無い。要約の無いブランチも通さない——迂回を設けると、ツールの回し忘れが黙って通る。
 */
export function judgeSummary(summary, branch) {
  if (summary == null) return `このブランチ（${branch}）のツールの要約が無い。${VERIFY_REMEDY}`;
  if (summary.branch !== branch) {
    return `ツールの要約が別のブランチ（${summary.branch}）のものである（今のブランチは ${branch}）。${VERIFY_REMEDY}`;
  }
  if (summary.status !== "green") return `ツールの要約が green でない（status: ${summary.status}）。${VERIFY_REMEDY}`;
  // 40 桁の 16 進に限る。`-` で始まる値を git の位置引数へ渡すと、オプション（`--output=<path>` 等）として解釈される
  // SHA-256 形式の repo（64 桁）では常に止まる（fail-closed。このリポジトリは SHA-1）
  if (typeof summary.sha !== "string" || !/^[0-9a-f]{40}$/.test(summary.sha)) {
    const got = typeof summary.sha === "string" ? `（${summary.sha}）` : "（sha が無い）";
    return `ツールの要約の sha が 40 桁の 16 進でない${got}。${VERIFY_REMEDY}`;
  }
  return null;
}

/**
 * ツールの要約が green で、要約の sha から HEAD までに `workspace/` の外の変更が無いか。
 * `tool` は `scripts/verify-tree.mjs` のモジュール（`main()` が `gh pr create` を検出したときだけ動的に読み込んで
 * 渡す）で、`summaryPathFor` と `mainRoot` を使う。読み込めなかった（null）なら止める。
 * 要約の置き場は本体のルート（`mainRoot`）から、ブランチと HEAD は呼び出し元の作業ツリーから読む——harness の
 * linked worktree で動くセッションも、本体に置かれた要約で照合する（#1436）。
 *
 * このゲートが防ぐのは事故であって改竄ではない——要約は自己申告で、`categories_run` が変更に見合うかは見ない。
 * 照合は `gh pr create` の時点だけで走るので、PR を作ったあとに足したコミットと、`--out` で既定の置き場の外へ
 * 出した要約は見ない。
 */
export function readVerifyState(cwd, tool, importError = null) {
  if (typeof tool?.summaryPathFor !== "function" || typeof tool?.mainRoot !== "function") {
    const why = importError ? `（${importError}）` : "";
    return { ok: false, reason: `要約の置き場を導く scripts/verify-tree.mjs を読み込めませんでした${why}` };
  }
  const caller = findUp(cwd, ".git");
  if (caller == null) return { ok: false, reason: "リポジトリの外です" };
  const git = (args) =>
    spawnSync("git", args, { cwd: caller, encoding: "utf8", shell: false, timeout: VERIFY_GIT_TIMEOUT_MS });

  // verify-tree の callerContext と同じ読み方にする（`rev-parse --abbrev-ref HEAD` は、同名のタグがあると
  // `heads/<name>` を返し、要約の branch と一致しない）
  const head = git(["branch", "--show-current"]);
  if (head.error || head.status !== 0) return { ok: false, reason: "今のブランチを読めませんでした" };
  const branch = head.stdout.trim();
  if (branch === "") return { ok: false, reason: `detached HEAD です。ブランチから PR を作ってください。` };

  let root;
  try {
    root = tool.mainRoot(caller, { timeout: VERIFY_GIT_TIMEOUT_MS });
  } catch (e) {
    return { ok: false, reason: `要約の置き場（本体の作業ツリー）を導けませんでした（${(e?.stderr ?? e?.message ?? String(e)).trim()}）` };
  }
  return verifiedSummaryState({ root, gitCwd: caller, branch, target: "HEAD", summaryPathFor: tool.summaryPathFor });
}

/**
 * `branch` のツールの要約が green で、要約の sha から `target` までに `workspace/` の外の変更が無いか。
 * 消費者は 2 つ: PR 前ゲート（`readVerifyState` が `target: "HEAD"` で呼ぶ）と、マージのツール
 * （`scripts/merge-pr.mjs` が PR の head の sha と head ブランチ名で呼ぶ・#1312）。判定を写さないために共有する。
 * `target` は git が解決できる rev であること（commit を手元へ取ってくるのは呼び出し側の仕事）。
 * `root` は要約の置き場（本体のルート）、`gitCwd` は `target` を解決する作業ツリー（既定は `root`）。`HEAD` は
 * worktree ごとに違うので、PR 前ゲートは呼び出し元を渡す（#1436）。
 */
export function verifiedSummaryState({ root, gitCwd = root, branch, target, summaryPathFor }) {
  // 要約の sha と同じ理由（`-` で始まる値を git の位置引数へ渡さない）で、HEAD か 40 桁の 16 進に限る
  if (target !== "HEAD" && !/^[0-9a-f]{40}$/.test(String(target))) {
    return { ok: false, reason: `照合の相手（${target}）が HEAD でも 40 桁の 16 進でもありません` };
  }
  const git = (args) =>
    spawnSync("git", args, { cwd: gitCwd, encoding: "utf8", shell: false, timeout: VERIFY_GIT_TIMEOUT_MS });
  const file = summaryPathFor(root, branch);
  let summary = null;
  if (existsSync(file)) {
    try {
      summary = JSON.parse(readFileSync(file, "utf8"));
    } catch (e) {
      return { ok: false, reason: `ツールの要約を読めません（${e.message}）。${VERIFY_REMEDY}` };
    }
  }
  const judged = judgeSummary(summary, branch);
  if (judged) return { ok: false, reason: judged };

  // 2 端点で比べる（3 点形は、HEAD が sha の祖先へ戻ると空を返す）。`--no-renames`: 既定の rename 検出は、
  // `workspace/` の外から中への移動で移動元を出さない。`-z`: 引用符で囲まれたパスが接頭辞に当たらなくなる形を防ぐ
  const diff = git(["diff", "--name-only", "--no-renames", "-z", summary.sha, target]);
  if (diff.error || diff.status !== 0) {
    return { ok: false, reason: `ツールの要約の sha（${summary.sha}）から ${target} までの差分を取れません。${VERIFY_REMEDY}` };
  }
  const outside = diff.stdout.split("\0").filter((p) => p !== "" && !p.startsWith("workspace/"));
  if (outside.length > 0) {
    const shown = outside.slice(0, 10).join(", ") + (outside.length > 10 ? ` ほか ${outside.length - 10} 件` : "");
    return {
      ok: false,
      reason: `ツールの要約の sha（${summary.sha.slice(0, 8)}）のあとに、workspace/ の外の変更が載っています（${shown}）。${VERIFY_REMEDY}`,
    };
  }
  return { ok: true };
}

/** stderr は exit 2 のときだけ Claude に届く。allow は無出力（沈黙 = 許可）。 */
function emitBlock(reason, toolName) {
  const who = toolName ? ` (tool_name=${toolName})` : "";
  process.stderr.write(`BLOCKED [pre-bash]${who}: ${reason}\n`);
  process.exitCode = 2;
}

async function main() {
  let payload;
  try {
    payload = JSON.parse(readFileSync(0, "utf8"));
  } catch (e) {
    return emitBlock(`payload の JSON 解析に失敗しました: ${e.message}`);
  }

  // hook プロセスの cwd ではなく、セッションの作業ディレクトリで git を評価する。
  const cwd = typeof payload?.cwd === "string" && payload.cwd.length > 0 ? payload.cwd : process.cwd();

  // 要約の置き場の導出は `scripts/verify-tree.mjs` が持つ（写さない）。**`gh pr create` を検出したときだけ**
  // 動的に読み込む——静的 import にすると、あちらの構文エラー 1 つで全コマンドが止まる（爆発半径）。
  // 読み込めなければ null と失敗の理由を渡し、reader が止める
  let tool = null;
  let importError = null;
  const command = payload?.tool_input?.command;
  // `decide` と同じ関数で検出する（`ghPrCreateSites` の doc）
  if (typeof command === "string" && ghPrCreateSites(command).length > 0) {
    try {
      tool = await import(new URL("../../scripts/verify-tree.mjs", import.meta.url).href);
    } catch (e) {
      importError = e?.message ?? String(e);
    }
  }

  const result = decide(payload, {
    readGitState: () => readGitState(cwd),
    readPlanState: () => readPlanState(cwd),
    readVerifyState: () => readVerifyState(cwd, tool, importError),
    // platform は値で渡す（reader 形にしない理由は judgeCommandShape の注釈）。
    // この 1 行が Windows 専用判定の唯一の配線であり、カナリアと e2e が両方でこれを固定する。
    platform: process.platform,
  });
  if (result.action === "allow") {
    process.exitCode = 0;
    return;
  }
  emitBlock(result.reason, payload?.tool_name);
}

// テストが import しただけで stdin 読み取りが走らないようにする。
const invokedDirectly =
  Boolean(process.argv[1]) && import.meta.url === pathToFileURL(process.argv[1]).href;

if (invokedDirectly) {
  // 既定は block。allow が確定した経路だけが 0 を書く。
  // Node は未捕捉例外時に process.exitCode を無視して 1 で終了するため、catch は省略できない
  // （exit 1 = 非ブロッキング = コマンドが実行される = fail-open）。
  // main() は async（要約の置き場を動的 import で読むため・#1299）。rejection は `.catch` で受ける——
  // 未処理の rejection も Node は 1 で終了させるので、受けなければ fail-open になる。
  // Node は待ちの残る Promise があるあいだ終了しないので、exitCode は main() の決着後に確定する。
  process.exitCode = 2;
  main().catch((e) => emitBlock(`HOOK ERROR: ${e?.stack ?? String(e)}`));
  // process.exit() は使わない。stdout/stderr がパイプのとき未 flush 出力を切り捨てる。
}
