# 計画: issue #1621 smoke-egui の「起動→hotkey:registered 観測」の外れ値を区間に分ける

## 目的と受け入れ条件

- smoke-egui のシナリオ 1 の起動で、遅れが「固定待機（`Start-Sleep $StartupWaitMs`）」「待ち関数（`Wait-SnotraTraceEvent`）」「本体（プロセス作成 → `main()` / `main()` → `hotkey:registered`）」「本体の書き込み」「書いてからハーネスが読むまで」のどこにあるかを、成功時の CI ログ 1 行（内訳の行）から読めるようにする
- 計装を入れたブランチで smoke を繰り返し実行し、外れ値（固定待機の後で 1,000 ms 以上）の回の区間を読む
- 測定の結果で、`scripts/smoke-egui.ps1` の `$StartupObserveTimeoutMs` のコメントと `docs/build-commands.md` の `-StartupObserveTimeoutMs` の項の「原因は未解明」を書き直す
- 既存の行 `起動→hotkey:registered 観測: N ms（うち固定待機 …）` の書式と値の定義は変えない（issue の集計が grep で読む）

## 変更するファイル

- `scripts/smoke-egui.ps1`
  - シナリオ 1 の起動: `$launchedAt = Get-Date` の直後に、単調時計 `[System.Diagnostics.Stopwatch]::StartNew()` と起点の epoch ms（`[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()`）を続けて取る。`$launchedAt` は今のまま残す（既存の観測行と `Show-FailureEvidence` が使う）
  - `try` 冒頭の `Start-Sleep -Milliseconds $StartupWaitMs`: 実所要を Stopwatch で測る
  - `hotkey:registered` の `Wait-SnotraTraceEvent`（`-HotkeyVks` を明示しない分岐）の前: 入口の時刻（単調時計）を取り、`@(Read-SnotraTraceEvents -Path $errPath)` で 1 度読んで、`hotkey:registered` が既にファイルに見えていたかと、その読みの所要を記録する。待ちの後に所要を取る
  - 観測の後（`$startupMs` と観測の epoch ms を取った後）: `Wait-SnotraTraceEvent -EventName "startup:ready" -TimeoutMs 1000` で `startup:ready` を待つ（成立しなければ `n/a`。合否に使わない）
  - 内訳の行 `起動→hotkey:registered 内訳: …` を出す（中身は下の定義）。待ちが成立しなかったときも、ハーネス側の値を出してから今の throw へ進む
  - `param` の `$StartupObserveTimeoutMs` のコメント: 「この二極の原因は未解明」を測定の結果で書き直す。同じ段落の「seed の print から hotkey 観測までの壁時計には、下の `Add-Type` … を含む」は今は偽（`Initialize-SnotraNativeInterop` は hotkey の観測より後の最初の打鍵まで呼ばれない。run 47624871424 で seed 行から起動まで約 248 ms）なので、同じ変更で直す
- `docs/build-commands.md`
  - `hotkey:registered だけは別の予算を持つ` の項: 「この二極の原因は未解明である」を測定の結果で書き直す
  - `壁時計から起動レイテンシを推定してはならない` の項: `Add-Type -MemberDefinition` が起動前の時間に乗るという記述を、上と同じ理由で直す（「壁時計から推定しない」という規範そのものは残す）
  - `成功時にも観測レイテンシを出す。` の項: 内訳の行の読み方を 1 文足す（観測行の説明の正本はそこにある）

## 内訳の行の中身（定義）

区間の長さ（ハーネス側）は Stopwatch、本体との比較は epoch ms で取る（本体の `ts_ms` は行ごとに書き込みの前に取る `SystemTime` の UNIX epoch ms。`Send-SnotraKey` と同じ比べ方）。起点は `$launchedAt` の直後に取る単調時計と epoch ms（`Start-SnotraProcess` が戻った直後。前置きは 117 実行で最大 334 ms と小さいので、呼び出しの前は取らない）。

| 欄 | 値 | 何を分けるか |
|---|---|---|
| 固定待機 | `Start-Sleep` の実所要 | sleep の超過（ハーネス） |
| 入口 | 起点から入口の読みを始めるまで（単調時計） | sleep の後・待ちの前の停止（ハーネス） |
| 入口の読み | 入口の読みの所要と、`hotkey:registered` が見えていたか（`yes` / `no`） | `$errPath` の読みそのものの停止／書いた後に読めていたか |
| 待ち | `Wait-SnotraTraceEvent` の所要 | 入口で見えていたのに長いならハーネスの待ち関数 |
| 本体 hotkey:registered | `ts_ms` − 起点の epoch ms（符号付き。プロセス作成は起点より前なので負になりうる） | 本体が出した時刻 |
| pre_main / post_main | `startup:ready` の `pre_main_ms` / `post_main_ms`（値が null・行が取れないときは `n/a`） | ローダ・AV（pre_main）か `main()` 内か。本体の `Instant` 由来なので、ランナー全体の停止とハーネスの超過を見分ける唯一の手がかりでもある |
| 書き込みの上限 | `ts_ms(startup:ready)` − `ts_ms(hotkey:registered)` | 最初の trace 行の `WriteFile` の待ち（#1541）の上限 |
| 出てから観測まで | 観測時の epoch ms − `hotkey:registered` の `ts_ms` | 本体の書き込み・ファイルの可視化・ハーネスの読み（上の 2 欄と入口の読みで切り分ける） |
| 起動→観測（単調時計） | Stopwatch での起点 → 観測 | 既存の観測行（`Get-Date` の差）とのずれで、壁時計の飛びを見分ける |

入口の epoch ms は「起点の epoch ms + 入口」で足し直せる（`ts_ms` < 入口なのに `no` なら、書いた後の可視化が遅れている）。

内訳の行は一時的な足場ではなく、既存の観測行と同じく恒久に出す（#693 の「成功時にも数字を出す」方針。外れ値は今後も出うるので、次の回も区間を分けられるようにする）。一時的な足場は Phase 2 の逐次実行のループだけで、scratchpad に置きリポジトリへ入れない。撤去は Phase 2 の表を書き終えた時点（Phase 3 の前）でファイルを消す。生ログはコミットせず、派生の表だけを PR 本文へ載せる（`docs/development-principles.md`「一時的な足場は、撤去までを新設の時点で決める」）。

## 実装の順序

1. 計装を入れ、ローカルで `smoke:egui` を走らせて内訳の行を読む。コミットする
2. push し、逐次の `workflow_dispatch` で回す（手順は下）
3. 各実行のログから既存の観測行と内訳の行を集め、表にする
4. 結果で文書を書き直す。表（run id・event 付き）は PR 本文に載せる

### 逐次の `workflow_dispatch` の手順

- `smoke.yml` の `concurrency` は `group: smoke-${{ github.ref }}` で、main 以外は `cancel-in-progress: true`。dispatch の ref は `refs/heads/<branch>`、PR の自動実行は `refs/pull/N/merge` で別の group なので、PR への push は dispatch を取り消さない。同じ ref へ 2 回目の dispatch を投げると前の実行が取り消されるので、1 回ずつ完了を待つ
- 1 回の手順: 直前の `gh run list --workflow smoke.yml --branch <branch> --event workflow_dispatch --limit 1 --json databaseId` を控え → `gh workflow run smoke.yml --ref <branch>` → `databaseId` が控えと変わるまで `gh run list` を引き直して新しい run id を拾う → `gh run watch <id> --exit-status` で完了を待つ → `gh run view <id> --log` から 2 行を抜く
- PR の自動実行（`pull_request`）も計装つきの標本なので、母集団へ入れる（表に event の列を置く）

## 不変条件と異常系

- 既存の観測行の書式と値の定義（`$launchedAt` 起点の `Get-Date` の差）を変えない。値には入口の読み 1 回分（ms 程度）が加わる。これは PR 本文に書く
- 計装は合否を変えない（throw・`$failures` の条件を足さない・変えない）。`$ErrorActionPreference = "Stop"` の下なので、計装の計算は例外を出さない形にする: 読みの結果は `@()` で包む（`Read-SnotraTraceEvents` は 0 件で `$null` を返す）、イベントのプロパティ（`ts_ms`・`data.pre_main_ms` など）は存在と非 null を確かめてから読み、欠ければ `n/a`
- `-HotkeyVks` を明示した分岐では `hotkey:registered` を待たないので、内訳の行を出さない（既存の観測行と同じ扱い）
- `startup:ready` の待ち（予算 1,000 ms）は、成立しなくても失敗にしない（`Wait-SnotraTraceCondition` の警告が 1 行出るだけ）。外れ値の回ほど書き込みが遅れて欠けやすいので、観測の直後に 1 度読むだけにはしない
- 待ちが成立しなかったとき: ハーネス側の欄（固定待機・入口・入口の読み・待ち）を出してから、今の throw へ進む

## テスト方針と検証コマンド

- ローカル: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ C の `smoke:egui` を走らせ、内訳の行が既存の観測行と整合することを読む（固定待機 ≦ 入口、入口 + 入口の読み + 待ち ≒ 観測値、起動→観測（単調時計） ≒ 観測値）。既存の観測行が同じ正規表現（`起動→hotkey:registered 観測: [0-9,]+ ms`）で取れることも確かめる。カテゴリ A（`governance:check` を含む）
- `n/a` の分岐: `ts_ms` を持たない行・`startup:ready` の欠け・`pre_main_ms` が null の場合に例外にならないことを、smoke の一時コピーに変異を当てて確かめる（`/implement` の委譲先が行う）
- CI: 逐次の `workflow_dispatch`（下の停止規則）

## SPEC.md・関連文書

- `SPEC.md`: 変更なし（ハーネスの出力だけで、アプリの挙動を変えない）
- `docs/build-commands.md`: 上記の 3 項
- PR 本文の冒頭に「マージは合意してから」と書く（`scripts/**` はセーフティネットの範囲・ルート `CLAUDE.md` の最重要ルール）。内訳の行の読み手は CI ログを読む人と issue の集計であることも書く

## 作業項目

### Phase 1: 計装

- [x] `scripts/smoke-egui.ps1` に、起点（単調時計・epoch ms）・固定待機の実所要・入口と入口の読み（所要と可視）・待ちの所要を足す
- [x] 観測の後に `startup:ready` を予算 1,000 ms で待ち、本体側の欄（`hotkey:registered` の `ts_ms` − 起点・`pre_main_ms` / `post_main_ms`・書き込みの上限）と「出てから観測まで」「起動→観測（単調時計）」を足して、内訳の行を出す（待ちが成立しなかったときはハーネス側だけ出してから throw）
- [x] ローカルで `smoke:egui` を走らせ、内訳の行と既存の観測行が整合することを読む（2026-12-08・debug: 観測 4,085 ms / 内訳 入口 4,005 + 読み 42 + 待ち 25 ≒ 単調時計 4,074・本体 +909〔pre_main 48・post_main 875〕・書き込みの上限 1。未観測の経路〔`-StartupWaitMs 0 -StartupObserveTimeoutMs 1`〕ではハーネス側の内訳を出してから throw）

- [x] 3c ラウンド 1（アンカー b348384）: verify:tree green（C・E・F）。/dry-check 1 件（Get-TraceField → Get-SnotraTraceProperty・b348384 で修正済み）。委譲レビュー: High 1 件（`$null -as [double]` が 0 を返し、欠けた欄が n/a でなく 0 ms・巨大な負値になる。pwsh 7.7.0 で主も再現）→ 委譲先の 01f75e01 を f134c4d として取り込み。⚠️ Medium 1（コメントが指す読み方は Phase 3 まで文書に無い）・Low 3（新語の glossary 要否・観測行に入口の読み分が乗る〔PR 本文へ〕・`$hk.ok` 偽の throw では内訳が出ない〔計画の範囲外〕）。変異注入 6 本すべて赤（scratchpad の切り出し再現。直接参照・裸のキャスト・`@()` 外し・未観測行の位置・修正の巻き戻し）。実地: 委譲先の実機 smoke 1 回合格・内訳が観測行と整合

- [x] （計画外・2026-12-08 追加）内訳の行へ `startup:ready` の区間別の値（`data` のうち `_ms` で終わる欄。pre_main / post_main を除く。区間名は写さず欄を回す）を足す。理由: dispatch の 13 回目で外れ値（run 47991988090・観測 5,426 ms）を捕まえ、遅れは post_main 5,023 ms（`main()` から登録まで）だった。ハーネス側は正常（固定待機 4,003・入口の読みで未着・書き込みの上限 73）。成功時は trace がログに残らないので、`main()` のどの区間かはこの回について取り戻せない。また CI では外れ値でない回も post_main が 1.5〜2.5 s（14 回中・ローカルは約 50 ms）で、外れ値はこの分布の裾が固定待機 4,000 ms を越えた回だと読める。区間別の値があれば毎回の標本が情報になる。ローカル smoke で全区間が出ること・`path_merge` の null が `n/a` になることを確認

### Phase 2: CI で集める

- [x] 計装のコミットを逐次の `workflow_dispatch` で回し、停止規則まで集める（51 回目で外れ値 2 回に達して停止。run 47987274405〜48008171880・1〜15 回は f1a4c12、16〜51 回は a467d66〔区間あり〕）
- [x] 集めた全実行の既存の観測行と内訳の行を、run id・headSha 付きの表にまとめる（PR 本文へ載せる。PR はまだ無いので PR の自動実行の標本は 0 件）。書き終えたので scratchpad のループと生の TSV を消した。要点: 固定待機の実所要 4,001〜4,018 ms（全 51 回）／待ちが長いのは入口で未着（no）の 3 回だけ／post_main 1,514〜9,704 ms（ローカル約 50 ms）／区間のある 36 回で windows_create ≒ post_main − 10 ms／外れ値 2 回（観測 5,426・10,075）はどちらも本体側（post_main 5,023・9,704。後者は windows_create 9,690）
- [x] 3c ラウンド 3（アンカー a467d66）: verify:tree green（C・E・F）。委譲レビュー Critical/High 0・⚠️ Low 1（`index_load_unattributed` は `Phase` でない派生の欄なのにコメントが「区間の正本は `Phase`」と書いていた → Phase 3 でコメントを直した）。変異注入 4 本すべて赤（変換を外す 2 本は出力の差・裸のキャストと null 判定外しは例外）

### Phase 3: 文書

- [x] `$StartupObserveTimeoutMs` のコメントの「原因は未解明」と、同じ段落の `Add-Type` の記述を書き直す（事実の写しを 2 か所に置かないよう、ps1 は `docs/build-commands.md` の項を指す形に縮めた）
- [x] `docs/build-commands.md` の 3 項（`hotkey:registered だけは別の予算を持つ`・`壁時計から起動レイテンシを推定してはならない`・`成功時にも観測レイテンシを出す。`）を直す
- [x] 3c ラウンド 4（アンカー 95e3abc）: verify:tree green（C・E・F）。委譲レビュー High 4（文書の数値が測った事実を超えていた: windows_create の範囲を 51 回分として書いた・外れ値 #1 の 5.0 s は post_main で windows_create ではない・「ハーネス側の待ちは伸びていない」は字義どおり偽・読み方の規則が本体側の外れ値をハーネス側と判定する）→ 委譲先の 40fe2ddd を取り込み、主の表で 4 件とも再確認。⚠️ Medium 1（「予算は緩和であって修正ではない」が消えていた → 戻した）・Low 2（「出てから観測まで」の読み方 → 足した／「入口」など他の欄の説明は足さない）
- [x] 3c ラウンド 5（アンカー 8e21f68）: verify:tree green（E・F）。委譲レビュー High 0・前回の High 4 件の解消を確認・⚠️ Low 1（「出てから観測まで」の構成要素にポーリングの待ちが無い。判定を変えないので直さない）
- [x] 3c 軸の違うレビュー: 立った条件 (1)（挙動を変えない Low を主の裁定で退けた）。`/code-review high chore/smoke-egui-startup-timing`・7 件（すべて nit）・直した 6・残した 1。直したもの: 測定記録を `PERFORMANCE.md` の末尾の H2 へ移し、`docs/build-commands.md` は帰結と参照だけにした／「ローカルは数十 ms」を debug の実測（47〜875 ms）へ／`見えていた: no` の 2 通りの読みと分け方／「本体 起動から」の起点／ps1 のコメントが結論を写していた／`startup:ready` の待ちの警告が失敗と読まれる（`Wait-SnotraTraceCondition` の `-Description` で診断の待ちだと出す）。残したもの: 観測値に入口の読みの分（数十 ms）が乗る — 計画で受け入れ済み。PR 本文に書く
- [x] 3c ラウンド 6（アンカー 395a840）: verify:tree green（C・E・F）。委譲レビュー High 0・⚠️ Low 2（パーセンタイルの取り方の明記／開発機の値の一部は委譲先が照合していない。どちらも判定を変えないので直さない）。変異注入: 述語を `$_.event` へ戻す 1 件 → 赤（StrictMode の PropertyNotFoundException）・生き残り 0。実地の確かめ: repro1621 で startup:ready あり/なし/data なし/event なしの行の 14 本を打ち、例外なし・新しい Description の文面で警告
- 新しい語（内訳の行の欄名「入口の読み」「書き込みの上限」など）は glossary に足さない。ログの欄名を引用しているだけで、仕組みに付けた名前として他の文脈で使う語ではないため

## 未確定（実装前に潰す）

- [x] （裁定）範囲 — 問い: 「外れ値は CI 100 回に 5 回ほどで、PR の CI 1 回では確定できない見込み。この PR をどこまでにするか（計装だけで issue を残す / PR 上で繰り返し実行して確定）」。回答: 「PR 上で繰り返し実行して確定」
- [x] 繰り返しの停止規則 — 決めた: 外れ値（固定待機の後で 1,000 ms 以上）を 2 回捕まえるか、dispatch が 60 実行に達したら止める。根拠: 117 実行で 7 件（約 6%。#1540 の前後が混ざり独立な試行ではない）なので、60 実行で 1 回以上出る確率は約 97%、2 回出る確率は約 88%。1 回は 2.5〜3.3 分で、逐次 60 回は約 3 時間
- [x] 文書に書く中身の決め方 — 決めた（結果によらず同じ作業）: 書くのは測った事実だけ。捕まえた外れ値の回ごとに、どの欄が伸びたか（区間）と run id。回によって伸びた欄が違えば、それぞれを書く（1 つの原因へまとめない）。原因の機序までは、内訳の行が分ける範囲を超えて書かない（たとえば「pre_main が伸びた」は書くが、「Defender の走査だ」は測っていなければ書かない）。外れ値が 0 回だったら、観測した分布と「60 実行で再現しなかった」ことを書き、内訳の行で次の外れ値を分けられることを書く。「二極」の記述（#693 の当時の観測・12,000 ms で trace 0 行）は、`.claude/rules/governance-docs.md` の書く約束（古い情報を残さない）で、歴史として残すか縮めるかを判断する

## 承認

- [x] 承認済み — 2026-12-08 / 問い: "この計画（`workspace/plan.md`）を承認して、実装へ進めてよろしいでしょうか。" / 回答: "承認します。実装へ進んでください"

## plan-review 結果

- リスク: 高（`scripts/**` はセーフティネットの範囲で、CI が走らせる smoke を変える）
- レビュー方式: 計画準拠レビュー1体（issue に無い人間の裁定〔範囲〕が前提にあるため Step 2。成果物 `workspace/plan-review-startup-breakdown.md`）
- エージェント数: 1

### 要対処
- 入口の読みの所要がどの欄にも入らない・`Read-SnotraTraceEvents` の `$null` で StrictMode が落ちる — 計画の修正（「入口の読み」欄・`@()`・プロパティの存在確認）— psm1 の `Read-SnotraTraceEvents` が `return $snapshot.Events` で、0 件の配列は戻り値で展開されて `$null` になることと、smoke-egui の `$ErrorActionPreference = "Stop"` を確認
- 書き込みの待ちの上限 `ts_ms(startup:ready) − ts_ms(hotkey:registered)` を欄にしていない — 計画の修正（「書き込みの上限」欄）。research.md の「同じ ts_ms」を訂正 — `trace.rs` の `trace()` が行ごとに `ts_ms` を取ることを確認
- `ts_ms − 起点` が負になりうる — 計画の修正（符号付きと明記）
- `docs/build-commands.md` の `壁時計から起動レイテンシを推定してはならない` の項にも `Add-Type` の偽の記述がある — 計画の修正（変更ファイルへ追加）— 同項の現物を読んで確認
- `startup:ready` を観測直後に 1 度読むだけだと外れ値の回ほど欠ける — 計画の修正（予算 1,000 ms で待つ）
- 逐次 dispatch の run id の拾い方・完了待ちが無い — 計画の修正（手順を追加。PR の自動実行も母集団へ）

### 軽微
- 停止規則の「2 回で止まる」確率（約 88%）と独立でない標本 — 未確定欄の根拠へ追記。伸びた欄が回ごとに違う場合の書き方を追記
- 検算式が固定待機を二重に数えていた — 「入口 + 入口の読み + 待ち ≒ 観測値」へ修正
- 起点の epoch を `Get-Date` 経由でなく `UtcNow` で Stopwatch と並べて取る — 計画の修正
- 恒久の行の読み手を PR 本文に書く — 計画へ追記

### 未検証
- `-RedirectStandardError` が親の中継か（中継なら親 pwsh の停止が可視化を遅らせる）— 内訳の行では区別しきれない。外れ値の回で「書き込みの上限」が小さく「出てから観測まで」が大きければ、この経路を含むハーネス側として書く
- ランナー全体の停止とハーネスの sleep 超過の区別 — 本体の `post_main_ms`（`Instant`）だけが手がかり。表で読む
- CI の pwsh の `UtcNow` の解像度 — ms より粗くても、分けたい区間は 1 s 以上なので結論に効かない
- dispatch と PR の自動実行でビルドの重さ（cache の scope）が同じか — 表に event の列を置き、率を比べて確かめる

### 判断
- 実装着手: 人間の裁定待ち（承認の主体は 5c で人間）
- 再レビュー: 行わない。反映した差分はすべてこのレビューの所見そのもので、変更ファイルの集合（`scripts/smoke-egui.ps1`・`docs/build-commands.md`）は変わっていない。ただし内訳の欄と異常系の扱いは変わったので、実装後のレビュー（`/implement`）でこの節の要対処 6 件を観点として渡す

## セルフレビュー

- リスク: 高
- plan-review: 独立レビュー1体
- エージェント数: 1（3b の敵対的調査を含めると 2）
- 要対処: 6 件。すべて計画へ反映（上の plan-review 結果）
- 未検証: 上の plan-review 結果の未検証 4 件
- check スキル: なし（該当するトリガーが無い。対称ペア・UI モード・永続形式・関数の新設はいずれも無い）
- 散文の全件列挙: 語 5 / 総件数 17 行 / ★未掲載 1（計画へ足した 0。`PERFORMANCE.md` の warm frame の「原因は未解明」で本件と無関係） / ☆行未掲載 0（`docs/build-commands.md` の `Add-Type` の項は語に当たらず、独立レビューで見つかって計画へ足した）
