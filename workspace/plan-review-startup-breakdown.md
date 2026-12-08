# 計画レビュー: #1621 内訳の行（plan.md）

対象の版: ブランチ chore/smoke-egui-startup-timing（HEAD 87ca57ed）。ファイルは編集していない。

## 要対処

1. 入口の読みが、計画の足し算を壊し、いちばん疑わしい操作の停止を無帰属にする。
   - 計画は、待ちの入口の時刻を取った後で `Read-SnotraTraceEvents` を 1 度呼ぶ。その後で `Wait-SnotraTraceEvent` を呼び、所要を測る。ところが `Wait-SnotraTraceCondition` は最初の周回で必ず `Read-SnotraTraceSnapshot`（`Get-Content` で全体読み）を呼ぶ（scripts/lib/SnotraSmoke.psm1:830-838。評価 → 期限判定 → sleep の順）。つまり入口の読みは、待ちの 1 周目と同じ操作の二重化である。
   - 入口の読みの所要は、どの欄にも入らない。計画の検算式「入口 + 待ちの所要 ≒ 観測値」は、読みの分だけ必ず欠ける。Defender や IO が `$errPath` の読みを止める仮説（pwsh の外の遅れ）が当たったとき、その停止は入口の読みの中で起き、無帰属になる。
   - さらに、既存の観測行の値（`$launchedAt` から待ちの後までの `Get-Date` の差）が、この追加読みの分だけ増える。不変条件の「値の定義は変えない」は守られるが、「値は変わらない」は守られない。通常は数 ms で、外れ値の側へ寄与するのは停止したときだけである。
   - 対処案:
     - 入口の読みの所要を独立の欄にする。または入口の時刻を読みの後に取る。
     - 読みを 1 度に絞りたいなら、待ちの 1 周目を「入口で見えていたか」の根拠に流用する。そのために `Wait-SnotraTraceCondition` に周回数を返させると、全呼び出し元へ波及する。計画が避けたい形なので、別読みを残して所要を測るほうが安い。
   - 入口の読みの戻り値も要る。`Read-SnotraTraceEvents` は 0 件のとき `return @()` が何も出力せず `$null` になる（psm1:696）。`@(...)` で包まないと、`.Count` や `Where-Object` が StrictMode（`Set-StrictMode -Version Latest`、smoke-egui.ps1:62）の下で落ちうる。`$ErrorActionPreference = "Stop"`（同 :63）なので、新しく書く計装の例外は合否を変える。計画の「読みの失敗は `n/a`」は、読み取り失敗（`ReadError`）を `Read-SnotraTraceSnapshot` が吸収する分にしか効かない。ps1 側の `.ts_ms`、`.data.pre_main_ms` などの参照が例外になる経路は、計画が別に塞ぐ必要がある。
2. 「出てから観測まで」は、書き込みの待ちとハーネスの読みを分けない。ところが、分けられる値がすでに trace に入っている。
   - 本体は `register_prepared` で、`RegisterHotKey` の直後に `at` を取り、`hotkey:registered` を `trace()` で書く（src-tauri/src/platform/hotkey.rs:171-179）。`startup::finish_at` はその後に `startup:ready` を `trace()` で書く。`ts_ms` は各行の `trace()` の先頭で取る（src-tauri/src/trace.rs:57）。`write_line` は line 73 にある。
   - したがって `ts_ms(startup:ready) − ts_ms(hotkey:registered)` は、seq=1 の `WriteFile` の所要の上限そのものである。F3 の誤帰属（WriteFile の待ちがハーネス側に付く）を、入口の読みの「yes / no」に頼らず直接見られる。計画はこの引き算を欄にしていない。
   - 加えて `pre_main_ms + post_main_ms` は、`RegisterHotKey` が戻るまでの本体側の所要を、書き込みを含まずに与える（startup.rs の `finish_at` の doc。`post_main` は `at` から取り、trace の書き込みを入れない）。`ts_ms(hotkey:registered)` を作成時刻に引き直した値との差が、`trace()` に入る前の遅れと書き込みの待ちである。この残差を 1 欄にすると、本体の遅れと書き込みの待ちが分かれる。
3. 本体の起点が `$launchedAt` だけだと、符号が混ざる。`ts_ms − 起点の epoch` は、プロセス作成が `Start-Process` の戻りより前なので、`pre_main` の分だけ短く出る。`Start-SnotraProcess` の内側で本体が走り始めると負にもなりうる。区間の定義は「`$launchedAt` 起点の相対値」と明記し、負数の書式を決める。作成時刻起点の値は、要対処 2 の残差で取る。
4. 同じ偽の記述が、直す計画に載っていない場所に残る。
   - 計画は ps1 の `param` コメントの「`Add-Type` を含む」だけを直す。ところが docs/build-commands.md:356（「壁時計から起動レイテンシを推定してはならない」の項）が、同じ主張を現在形で書いている（「`Add-Type -MemberDefinition` … を含む、起動前の時間が乗る」）。
   - 同じ変更で直さないと、自分の変更が偽にした記述を範囲外に置く形になる（governance-docs.md の「自分の変更が偽にした記述」）。ただし偽かどうかは、`Initialize-SnotraNativeInterop` が観測より後であることの確認（adversarial F8 の grep 済み）が前提である。計画の記述も同じ前提に立つ。
5. 本体の `startup:ready` を「観測の後に 1 度読み、無ければ `n/a`（待たない）」とすると、n/a が体系的に偏りうる。
   - `startup:ready` は `hotkey:registered` の次の行である。観測の直後は、ちょうど seq=1 の書き込みが終わり seq=2 が出る瞬間と重なる。F3 の仮説どおり seq=1 の書き込みが遅れた回は、seq=2 の出現が遅れ、n/a になる確率が上がる。外れ値の回ほど `pre_main` が欠ける。
   - 対処案: `$startupMs` と観測の epoch を取った後で、短い予算（たとえば 1 秒）の `Wait-SnotraTraceEvent -EventName startup:ready` を 1 回置く。既存の行の値は、これを取った後なので変わらない。待ちが成立しなくても `n/a` にする。
6. 逐次 `workflow_dispatch` の手順に、計画に無い欠けがある。
   - `gh workflow run` は run id を返さない。次の実行を `gh run list --workflow smoke.yml --branch <b> --event workflow_dispatch --limit 1` で拾うことになる。直前の run を拾い直す競合を避ける手順（前回の `databaseId` との差、`createdAt` の比較）が要る。
   - ログは `gh run view <id> --log` で拾う。完了を待つのは `gh run watch` か status の polling である。計画は書いていない。手順に落とす前に、1 実行で空の通しを試す。
   - concurrency の確認はできた。`group` は `smoke-${{ github.ref }}`（smoke.yml の `concurrency`）で、dispatch は `refs/heads/<branch>`、PR の自動実行は `refs/pull/N/merge` と別の group である。PR に push しても dispatch は取り消されない。ただし dispatch の最中に、同じブランチへ push（`workflow_dispatch` は PR の `pull_request` と別のイベントなので別の group）しても取り消されない一方、同じ ref への 2 回目の dispatch は前の実行を取り消す（`cancel-in-progress` は main 以外で true）。逐次にする計画は正しい。
   - PR の `pull_request` の自動実行も、同じ計装つきの標本になる。計画は無視しているが、母集団に入れられる。入れるなら、event 種別を表の列に載せる。

## 軽微

- 停止規則の根拠の数字（計算で確かめた）:
  - p を 7/117 = 約 6% とすると、60 実行で 1 回以上出る確率は 1−0.94^60 = 97.6% である。計画の「約 97%」は合っている。issue の post-#1540 の率 5/102（4.9%）なら 95%。
  - 一方、停止規則の本命である「2 回を捕まえる」確率は、60 実行で 88% である（p=6% のとき。1 回以下が 12%）。1 回だけで 60 に達する回が約 1 割ある。この場合の文書の書き方は、計画の「未確定」の 3 項目めが外れ値 0 回の場合しか決めていない。1 回の場合の扱いを足す。
  - 7 件の母集団は #1540 の前後が混ざる（adversarial ⚠️4）。時期にも偏りがあり、独立な試行として扱えない。繰り返しの dispatch は同じ runner プールの同じ時間帯に集まる。外れ値が時間帯と相関するなら、率は PR の自動実行より高くも低くもなる。
- 外れ値が 1,552 / 1,641 / 2,597 / 3,793 / 15,399 と幅があり、原因が複数の区間にまたがる可能性がある。「2 回で止める」前に、区間ごとに分類する。計画の「文書へ書く中身」は測定の事実だけ書くとしており、この点は足りている。ただし、区間が違う 2 回で止まった場合の扱いは決まっていない。
- 検算式の書き方: 「固定待機 + 入口までのずれ + 待ちの所要 ≒ 観測値」は、入口が起動からの値なので「固定待機」を二重に数える。「入口（起動から）+ 入口の読み + 待ちの所要 ≒ 観測値」へ直す。
- 「入口で見えていたか」と「出てから観測まで」を結ぶには、入口の epoch を欄に載せるか、起点 epoch と入口 ms から足し直せることを書く。`ts_ms < 入口の epoch` なのに「no」なら、ファイルの可視化遅れ（書き込みは済み、ハーネスの読みから見えない）だと読める。計画はここまで書いていない。
- 起点 epoch は `([DateTimeOffset]$launchedAt).ToUnixTimeMilliseconds()` で、`Get-Date`（ローカル時刻）経由である。壁時計の飛びを疑う計装なのに、起点の `Get-Date` と Stopwatch を別々に開始する。`[DateTimeOffset]::UtcNow` と Stopwatch の開始を同じ箇所で取るほうが、2 つの時計のずれが減る（`Send-SnotraKey` と同じ取り方）。
- ps1 の StrictMode の下で、`startup:ready` の `data.pre_main_ms` は Option が `null` で出る（startup.rs の `put` は null を載せ、キー自体は常にある）ので、欠けるのは `startup:failed` と trace 不在のときだけである。計画の「欠けたプロパティを読まない」は、`startup:ready` を取れなかったときの `$null.data` を含めて書く。`.data.pre_main_ms` の値が `$null` のときも `n/a` にする。
- 恒久の行にすると、毎回 CI に追加の `Get-Content` が走る。安全網の観点（safety-nets.md の「壊れたとき緑のまま推移するか」）では、この行は読み手がいる限り意味を持つ。読み手（`gh run view --log` の grep）が無くなったとき、残骸になる点を、PR 本文に 1 行書く。
- research.md の F2「`startup:ready` は `hotkey:registered` と同じ `ts_ms`」は、実コードでは別の値である（trace() が行ごとに `SystemTime::now()` を取る。trace.rs:57）。plan.md は「直後に書かれる」と書いていて正しい。research.md は計画の根拠なので、手元で直す価値がある。

## 未検証

- ⚠️ `Start-Process -RedirectStandardError` が、子へファイルのハンドルを直接渡すのか、親が中継するのか。中継なら、親 pwsh の停止（sleep の超過の中）が trace の可視化を遅らせる。入口の読みの「yes / no」は、この場合も ts_ms 側の書き込み済みと区別できない。直接渡すなら問題はない。#1541 の記述は直接渡す前提である。
- ⚠️ CI の pwsh のバージョンでの `[DateTime]::UtcNow` の解像度。手元の 7.7 では 1.5 µs 刻み（adversarial の測定）。windows-latest の pwsh は未測定。ms 差の比較には十分な見込みである。
- ⚠️ 外れ値が `Start-Sleep` の超過に由来する場合の、時計の挙動。VM が止まったときは、Stopwatch も `UtcNow` も同じ停止を数える。区別できるのは、本体側の `post_main_ms`（`Instant` 由来の単調時計）が正常かどうかだけである。つまり「ランナー全体の停止」と「ハーネスの sleep の超過」は、本計装では分けられない可能性がある。分けたいなら、sleep の前後で別の単調な外部時計（`Get-Process` の `TotalProcessorTime` など）を取る必要がある。
- ⚠️ ジョブの順序（Build release binary → egui → startup → bench）は、`smoke.yml` を読んで確かめた。ビルド直後の初回起動で exe が新しい（Defender の初回走査）仮説は、`pre_main_ms` が分ける。ただし startup:ready を取れない回では分けられない。要対処 5 の対処と組にする。
- ⚠️ dispatch の実行が、PR の自動実行と同じ条件か。両者とも `target/release` をキャッシュから復元して `cargo build` するが、キャッシュの scope は別になりうる（`save-if` が main のみで、dispatch は branch ref を持つ）。ビルドの重さ（直後の IO 負荷）が外れ値に関与するなら、率が変わりうる。確かめるには、dispatch の標本の率を、PR の自動実行の率（post-#1540 で約 5%）と比べる。
- 確かめたこと（問題なし）:
  - CI の実引数は `-ExePath target/release/snotra.exe` のみ（smoke.yml の `Run egui smoke`）。`-HotkeyVks` は渡さない。`$PSBoundParameters.ContainsKey('HotkeyVks')` は false で、`from trace` の分岐に入る（smoke-egui.ps1:339）。計装する分岐と外れ値が起きる分岐は一致する。
  - 既存の行（smoke-egui.ps1:360-366）の書式を変えない限り、集計の grep は壊れない。`起動→hotkey:registered 観測` を読むのは docs/build-commands.md の記述だけで、ほかに参照する検査は無い（`git grep`）。
  - `Wait-SnotraTraceCondition` は期限後に成立しても失敗にしない（psm1:841-844）。計装は合否を足さない限り、合否を変えない。
  - 直近の smoke の所要は created→updated が約 2.5〜3.3 分（`gh run list`）で、計画の「3 分程度」は合う。60 実行で約 3 時間。
