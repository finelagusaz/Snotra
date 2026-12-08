# 調査: issue #1621（smoke-egui の「起動→hotkey:registered 観測」の外れ値）

## issue の要約

`scripts/smoke-egui.ps1` が出す `起動→hotkey:registered 観測: N ms` は、固定待機 4,000 ms を引いた値の max が #1540 の後も 15,399 ms ある（#1540 を含む 102 実行のうち 5 実行が 1,000 ms 以上）。同じ版の `smoke-startup.ps1` の `first_trace_ms` は max 511 ms なので、issue は smoke-egui 側のハーネス（固定の `Start-Sleep`・待ち関数・その間の何か）を疑うが、どれも測っていない。

受け入れ: 外れ値の回で遅れが固定待機・待ち関数・アプリのどこにあるかを分けられること。分かったら `$StartupObserveTimeoutMs` のコメントと `docs/build-commands.md` の `-StartupObserveTimeoutMs` の項にある「原因は未解明」を直すこと。

## 関連するファイル・シンボル

- `scripts/smoke-egui.ps1`
  - 起動: `Start-SnotraProcess ... -StandardErrorPath $errPath` の直後に `$launchedAt = Get-Date`（呼び出しが戻った後の時刻。`Start-Process` 自体の所要は区間に入らない）
  - `try` 冒頭の `Start-Sleep -Milliseconds $StartupWaitMs`（4,000 ms）→ `$proc.HasExited` 判定 → `Wait-SnotraTraceEvent -EventName "hotkey:registered" -TimeoutMs $StartupObserveTimeoutMs` → `$startupMs = ((Get-Date) - $launchedAt).TotalMilliseconds` → `Write-Host "起動→hotkey:registered 観測: ..."`
  - `param` の `$StartupObserveTimeoutMs` のコメント（「この二極の原因は未解明」）
  - `Show-FailureEvidence`（失敗時の証拠。起動からの経過を出す）
  - シナリオ 2 も同じ待ちを持つ（`$hk2 = Wait-SnotraTraceEvent ... 'hotkey:registered'`）が、観測時間は出していない
- `scripts/lib/SnotraSmoke.psm1`
  - `Wait-SnotraTraceEvent` → `Wait-SnotraTraceCondition`（待ちループの唯一の実装。評価 → 期限判定 → `Start-Sleep $PollMs`。PollMs は `Wait-SnotraTraceEvent` 既定 200）。返すのは一致したイベント（`ConvertFrom-Json` の結果）だけで、所要・周回数は返さない
  - `Read-SnotraTraceSnapshot`（毎周ファイル全体を `Get-Content` して parse）
  - `Initialize-SnotraNativeInterop`（`Add-Type` の実行時コンパイル。最初の打鍵で呼ばれ、hotkey の待ちより後）
  - `Send-SnotraKey` が `ts_ms={epoch ms}` を出す既存の例（`[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()`。本体の `ts_ms` と比べられると doc にある）
- `src-tauri/src/trace.rs` の `trace()`: 各行に `seq` と `ts_ms`（`SystemTime::now()` の UNIX epoch ms）を載せる
- `src-tauri/src/platform/hotkey.rs` の `trace_registration`: `hotkey:registered` を出す
- `docs/build-commands.md`「スモーク運用メモ」付近の `hotkey:registered だけは別の予算を持つ` の項（「この二極の原因は未解明である」）
- `.github/workflows/smoke.yml`: 同じジョブで `Build release binary` → `Run egui smoke` → `Run startup smoke` → `Measure startup timeline` の順

## 既存ログから分かること（実測・2026-12-08）

- 直近 60 の成功実行のうち最大は run 47624871424（sha aa370a74・2026-12-06）の 19,399 ms。ログの行時刻は `Seeded verification profile` 07:53:23.92 → `Hotkey VKs (from trace)` 07:53:43.56 で、その間に 1 行も出ていない。成功時は trace を出力しないので、本体の `ts_ms` もログに無い。**既存のログだけでは区間を分けられない**
- 他の上位: 7,793 / 6,746 / 4,321 ms（60 実行中 3 実行が固定待機の後で 1,000 ms 以上）

## 再利用できるパターン

- 本体の `ts_ms` と、ハーネスの `[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()` を同じ時計で比べる（`Send-SnotraKey`・`scripts/measure-memory-stages.ps1` の `$launchedMs`）
- 区間の所要は `[System.Diagnostics.Stopwatch]`（`smoke-startup.ps1` の `$swFirst`）
- 成功時にも数字を出す方針（#693。`起動→hotkey:registered 観測` の行そのもの）

## 技術的な制約

- `起動→hotkey:registered 観測: N ms` の行は issue の集計（`gh run view --log` の grep）が読む。書式を変えると過去との比較が切れるので、この行は変えず、内訳は別の行で出す
- `Wait-SnotraTraceCondition` は待ちループの唯一の実装（#872）。所要を測るなら呼び出し側で囲む（返り値の形を変えると全呼び出し元へ波及する）
- `ts_ms` は壁時計（`SystemTime`）。同じ機械の同じ時計なので比べられるが、時刻の補正（NTP）がまたぐと狂う。区間の長さ（ハーネス側の区間）は Stopwatch で取る
- smoke-egui はジョブで最初に新しくビルドした exe を起動する。smoke-startup はその後に走る。**smoke-startup の裾が消えたことは、smoke-egui の 1 回目の起動（新しい exe の初回起動）が速いことを意味しない**——issue の「アプリの起動が遅れた回とは読みにくい」は、この順序を考えると根拠が弱い
- ~~smoke-startup の `first_trace_ms` は最初の trace 行まで。`hotkey:registered` はその後の行~~ — 偽（下の F1）。`hotkey:registered` が最初の trace 行である
- 外れ値は 100 実行に 5 回程度。この PR の CI 1 回で外れ値が出る見込みは低い。原因の確定（受け入れの 2 項目め）は計装を入れた後の実行の蓄積を要する

## 未解決の疑問

- 受け入れの 2 項目め（「原因は未解明」を直す）を、この PR で閉じるか。閉じるには外れ値の回を観測する必要があり、`workflow_dispatch` で繰り返すか、マージ後の蓄積を待つかになる（範囲の裁定）
- `$launchedAt` は `Start-SnotraProcess` が戻った後の時刻で、`Start-Process` の所要（本体はその間に走り始めうる）が見えない。呼び出しの前後も取るか → 取らない（下の 3b の反映）
- シナリオ 2 の `hotkey:registered` の待ちにも同じ内訳を出すか → 出さない（F11）

## 敵対的調査（3b）の反映（`workspace/adversarial-1621.txt`）

壊せた項目と採否:

- **F1 採る（自分で確かめた）**: `hotkey:registered` は本体の最初の trace 行（seq=1）である（手元の `snotra_smoke_egui.err` で、非 trace の `[index-load]` の次が `hotkey:registered` seq=1、次が `startup:ready` seq=2）。上の「技術的な制約」の「`first_trace_ms` は最初の trace 行までで、`hotkey:registered` はその後の行」は**偽**。smoke-startup の `first_trace_ms` は同じ事象の観測を測っている。#1007 の 298〜2,171 ms を根拠にした補強も #1540 より前の書き込みの話で、現行には当たらない。残る論点は順序だけである（smoke-egui はビルド直後の初回起動、smoke-startup はその後）
- **F2 採る（自分で確かめた）**: 本体は `startup:ready`（seq=2。`ts_ms` は行ごとに書き込みの前に取るので、`hotkey:registered` との差は最初の行の書き込みの所要の上限になる。手元の 1 標本では同値だった）に `pre_main_ms`（プロセス作成 → `main()`）と `post_main_ms` などの区間を出している（`src-tauri/src/startup.rs`）。内訳の行へ載せれば、本体側をローダ・AV（pre_main）と main 内（post_main）に分けられる
- **F3 採る**: `ts_ms` は書き込みの前に取る。stderr への最初の書き込みは `WriteFile` の中で待ちうる（`PERFORMANCE.md` の #1541 の小節）。その待ちは「出てから観測まで」に入り、ハーネス側と区別できない。対処: 待ちの入口で 1 度 trace を読み、`hotkey:registered` がその時点で既にファイルに見えていたかを記録する（見えていたのに待ちが長いならハーネス側、見えていなかったなら書き込みか本体側）
- **F10 採る**: 「4,321」は固定待機の後で 321 ms で、1,000 ms 以上の 3 件は 19,399 / 7,793 / 6,746。117 実行では 7 件
- **F11 採る**: シナリオ 2 は固定待機が無く 2 回目の起動なので、同じ待ちの対照ではない。範囲に入れない

壊せなかった項目: 命題 1（既存ログでは 3 分割できない。起動前の処理と job 全体の停止ではないことまでは言える）、命題 2 の同じ壁時計（pwsh の `UtcNow` は ms より十分細かい）、命題 3 の前半（ジョブ内の順序）、命題 4（固定待機と待ちの間に重い処理は無い）、命題 5（`$launchedAt` は呼び出しの後。前置きは 117 実行で最大 334 ms）、`-HotkeyVks` を CI は渡さない・release で trace が出る・集計行の書式（117/117）。

⚠️ の採否:

- 壁時計の飛び — 採る。既存の観測行は `Get-Date` の差なので、内訳の行に単調時計（Stopwatch）での「起動→観測」を併記し、両者のずれで見分ける
- Defender など pwsh の外の遅れ — F2 の `pre_main_ms` で分ける
- `-RedirectStandardError` が親の中継か — 採らない（F3 の入口での読みが、ファイルに見えていたかを直接見る）
- `Send-SnotraKey` の `ts_ms` は env を立てた実行だけ — 事実として正しい。比べ方の手本として使うだけで、既定で出ることには依存しない
- 標本の偏り（期間・7 標本） — 採る。この PR の繰り返し実行で、計装つきの標本を新たに取る

範囲はユーザーの裁定で「PR 上で繰り返し実行して確定」。
