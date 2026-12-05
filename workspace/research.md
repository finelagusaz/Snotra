# 調査: issue #1599 — 続けた打鍵の遅れを debounce を見直して縮める

## issue の要約

- 続けた打鍵（30 ms 間隔）の `since_key_us` が 58〜70 ms あり、うち 50 ms は検索 debounce の trailing の待ち（`PERFORMANCE.md`「文字検索の打鍵ごとの最悪の場合（#1596…）」層 2）
- やること: debounce の理由を洗う → 案（なくす／縮める／今のまま）を比べる → 採った案で `since_key_us` と打鍵中の CPU を前後で測る
- 受け入れ: 続けた打鍵の名前のクエリで p50 ≤ 40 ms／孤立した打鍵が悪くならない／CPU の増え方を `PERFORMANCE.md` に記録／`SPEC.md` 840 行（「検索の debounce をキャンセルして」）が真のままか確かめ、偽なら直す

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/layout.rs` — `Debouncer`（`new(interval, leading)`・`is_armed`・`on_input`・`poll`・`cancel`・`DebounceState{Idle, LeadingOnly, TrailingPending}`）と単体テスト（`Debouncer::new(..)` を使う 4 本）
- `src-tauri/src/egui_shell/launcher_controller.rs` — `search_debounce` フィールド、`new_search_debounce()`（interval の正本: `Debouncer::new(Duration::from_millis(50), true)`）、`is_search_armed()`
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs`
  - `on_input_changed` の `QueryIntent::Plain` 枝: `last_input_at` 更新 → `on_input()` が leading なら `run_search_with` → `request_repaint_after(interval)`
  - `Instant` / `Command` 枝: `cancel()`（SPEC 840 行の実体）
  - `poll_search_debounce`: `poll` が真なら `run_search()`（trailing）、armed の間は残り時間で repaint を再要求
  - `clear_search`: `cancel()`（doc の理由は「クリア後に stale trailing 検索が発火」の防止）
  - `run_search_with` の Plain 枝: 空クエリ・indexing は同期クリア、それ以外は `issue_search` → worker へ送信、送信失敗は同期クリア
- `src-tauri/src/egui_shell/search_worker.rs` — `coalesce`（溜まった要求は最後だけ）、worker は `engine.search` の間 engine lock を握る
- armed の消費者（`git grep -n "search_debounce\|is_search_armed"` で列挙）
  - アイコンのゲート: `view.rs:1333` `let input_idle = !self.controller.is_search_armed();` → `results_view.rs:783` `if snapshot.input_idle {` の内側で、可視範囲の行のアイコン抽出を worker に積む（抽出は engine lock を経ない・`commands/icon.rs` の錠だけ。所見 3 で出典を直した）。`icon_textures.rs` の `icon_gate_keeps_input_idle_semantics` がソーステキストで両行を固定
  - Enter の flush: `activation.rs:600` `self.state.is_unsettled(self.search_debounce.is_armed())` → 真なら同期で `engine.search`（`activation.rs:610` が UI スレッドで engine lock を取る）。`activation.rs:517`・`602` に `cancel()`
  - folder 突入: `folder_nav.rs:194`・`228` `enter_folder(.., is_armed())` → `FolderFrame::unsettled_at_entry`
  - show の reset: `frame_stages.rs:53` が `new_search_debounce()` で作り直す
- `search_state.rs` — `is_unsettled(armed)` の doc（armed を残す理由＝「最新クエリの要求がまだ出ていない間を覆う」）、`FolderFrame::unsettled_at_entry` の doc（`poll` で最後の打鍵から interval 後に落ちる）
- `results_view.rs:37-41` — `RowsSnapshot::input_idle` の doc
- 写し: `docs/architecture.md:177`（シーケンス図「Debouncer（leading 発火 + 50ms arm。arm 中に打鍵が続いたときだけ trailing）」）、`scripts/smoke-egui.ps1:483`（`Start-Sleep 120 # debounce(50ms) の trailing を跨がせる`）、`SPEC.md:840`
- 記録（更新しない）: `docs/superpowers/specs/2026-08-10-search-worker-design.md` §4.6「debounce は維持する」・§5.2、`docs/superpowers/specs/2026-07-22-su3-search-experience-design.md` 決定 7

## debounce を入れた理由と、worker 化の後に残る理由

| 理由（出所） | worker 化（#1004）の後 |
|---|---|
| 同期直 Engine で 1 打鍵ごとの全走査は無駄（SU3 決定 7・#630） | フレームは止まらない。残るのは CPU と engine lock の占有回数 |
| engine lock の占有回数を減らす（worker 設計 §4.6） | lock を待つ者: アイコン抽出は経ない。UI スレッドで待つのは Enter の flush（`activation.rs:610`）・`/r`（`search_flow.rs:160`）。他は folder 列挙スレッド・config_watcher・indexing・tray |
| 走り出した走査は止まらない実害は小さい（§5.2: debounce が発行を先頭 1 回に抑えるため） | 打鍵ごとに発行すると「走査の残り＋新しい検索」が見える遅れに乗る |
| armed の窓をアイコンのゲートに使う（#532・#646） | 検索の発行とは別の役割。窓の長さを変えるとゲートの挙動も変わる |
| armed を `is_unsettled` の disjunct に使う（#1038） | 「最新クエリの要求が未発行」を覆う。trailing を待つ間が典型 |

## 案の比較（見積もり）

人の打鍵間隔は 50 ms を超えることが多く、そのときは今でも毎打鍵が leading で発行される（worker 設計 §1）。差が出るのは間隔が interval より短いバーストだけである。

- **A 今のまま**: 30 ms 間隔で 58〜70 ms。受け入れを満たさない
- **B 待ちを縮める（例: 15〜20 ms）**: 1 行の変更。30 ms 間隔の打鍵が leading になるのは、**前の打鍵と次の打鍵の間に `poll` が disarm するフレームが走ったときだけ**である。`view.rs` の順序は入力処理（1035 行 `on_input_changed`）が先で `poll_search_debounce`（1282 行）が後なので、次の打鍵のフレームの中では disarm が間に合わない。間のフレームは `request_repaint_after(interval)` の起床か worker の `wake_main` に頼る。起床の精度に依存するので、30 ms 間隔でも trailing（interval＋正味）に落ちる打鍵が混ざりうる。アイコンのゲートの窓も同じだけ縮む
- **C 打鍵ごとに発行し、armed の窓（50 ms）は残す**: Plain の打鍵はすべてそのフレームで発行し、worker の `coalesce` に任せる。trailing を撃つ機構は消え、`Debouncer` は「最後の入力から interval の間 armed」を表すだけになる。見える遅れは起床の精度に依らない。アイコンのゲート・`is_unsettled`・`unsettled_at_entry` が読む armed は今と同じ 50 ms の窓のまま
  - 最悪の場合: 走っている検索の残り＋新しい検索。名前のクエリは正味 max 約 15 ms（Fuzzy）なので ≤ 約 30 ms、`c:\` は max 約 23 ms なので ≤ 約 46 ms
  - CPU: 30 ms 間隔の N 打鍵のバーストで、発行が 2 回（leading＋trailing）から最大 N 回になる。worker は 1 本なので、同時に走る検索は 1 つまで
  - Enter の flush: 最後の打鍵の検索が走っている間の Enter は、UI スレッドで lock を待ってから同期の検索を走らせる。最悪は正味の約 2 倍（`c:\` で約 46 ms）。今は trailing 前の Enter では worker が走っていないことが多い

## 技術的な制約

- `Debouncer::on_input` / `poll` の `#[must_use]` の理由（#934）は trailing を前提にしている
- `is_unsettled` の doc は armed の理由を trailing 前提で書いている。C では Plain の入力は必ず同じフレームで発行か同期差し替えになるので、armed の disjunct は冗長（安全側の過剰近似）になる
- `icon_gate_keeps_input_idle_semantics` は `view.rs` の綴り `let input_idle = !self.controller.is_search_armed();` を固定している。改名すればここも直す
- 測定は #1596 と同じ: HAL9000（`hostname` で確認済み）・release・実 config を写した使い捨てプロファイル（`SNOTRA_CONFIG_DIR`）・`SNOTRA_TRACE=1`。注入スクリプトは残っていないので、`scripts/lib/SnotraSmoke.psm1` の `Send-SnotraUnicodeText` で組み直す
- 実 config（`%APPDATA%\Snotra\config.toml`）は `normal_mode = "substring"`・`migemo_enabled = true`・`show_icons = true`（2026-12-06 に読んだ）
- 母集団: 今のコードでは、続けた打鍵のうち先頭（leading）でも最後（trailing）でもない打鍵は `settled` を出さない（所見 5 で言い直した）。C では打鍵ごとに出うる（`coalesce` で間引かれたものは出ない）。前後で比べる値は「最後の打鍵から」に揃える

## SPEC.md 840 行

「コマンド文字列（例: `/o`）が完全一致した時点で、検索の debounce をキャンセルして即座にそのコマンドの動作を実行する」。

- B: 真のまま
- C: 検索の発行を遅らせる debounce が無くなるので、「検索の debounce をキャンセルして」は指す先を失う。動作（即座に実行）は変わらないが、文を直す必要がある（仕様の挙動は変えない文言の修正）

## 未解決の疑問（敵対的調査の後に解消）

- 起床の精度が B を崩すか → 解消。下の所見 1
- C の名前・`is_unsettled` の armed → B を採るので不要になった

## 敵対的調査（3b）の所見と採否

出力: `workspace/adversarial-1599.txt`。

壊せた項目:

1. **B の起床（採る）**: `PERFORMANCE.md` の既存値で `since_key − since_dispatch` は 50.8〜50.9 ms。50 ms の deadline の超過は約 0.9 ms なので、HAL9000 では起床の粗さは問題にならない。効くのは `repaint.rs` の配送の下限間隔（min_interval・リフレッシュレートの 1 周期）である。144 Hz（6.9 ms）なら 15〜20 ms どちらでも間の disarm が間に合う。60 Hz（16.7 ms）では interval=20 の disarm が 33.4 ms のフレームまで押され、30 ms の次の打鍵に追い越される。interval=15 なら 16.7 ms のフレームで disarm できる（机上の導出・60 Hz は測っていない）。→ 前半（起床の粗さは HAL9000 で問題にならない）は採る。60 Hz の導出は採らない: 主が `repaint.rs` を読み直すと、下限間隔の基準 `next_allowed` を進めるのは scheduler の配送だけで、打鍵のフレームは進めない。disarm のフレームの時刻は結果の `wake_main` の時刻と前回の配送に依るので、15 と 20 を机上で分けられない。interval は 15 ms にし、根拠は HAL9000 で測った範囲に限る。trailing に落ちても `since_key` は interval＋正味（名前のクエリで約 22〜30 ms）
2. **消費者の漏れ（採る）**: `poll_search_debounce` の「armed の間は残り時間で repaint を再要求する」も armed の消費者である。B では窓が縮むだけで、挙動は同じ
3. **lock の出典（採る）**: `activation.rs:341` の doc は instant の action 抽出の話だった。アイコン抽出が engine lock を経ないことは `commands/icon.rs` で確かめた（別の錠だけ）
4. **写しの不足（採る）**: `docs/architecture.md` の 184・187・190・220・249 行、`mod.rs:104`、`lifecycle.rs:112`、`SnotraTraceInvariants.psm1` の H7 の注釈。B では trailing も cancel も残るので、これらは真のまま。値（50）を綴る写しは `docs/architecture.md:177` と `scripts/smoke-egui.ps1:483` のコメントだけ（`git grep -n -E "50 ?ms|from_millis\(50\)"` で確かめた。`layout.rs` のテストは `Debouncer` 自身の値で、製品の interval ではない）
5. **「途中の打鍵は settled を出さない」（採る・言い直す）**: バーストの先頭（leading）は出す。出ないのは先頭でも最後でもない打鍵である

壊せなかった項目: view.rs の順序（入力処理が `poll` より先）／C で armed が冗長（ただし変異は当てていない）／armed の消費者の列挙（上の 2 を除く）／UI スレッドで engine lock を待つのは `activation.rs:610` と `search_flow.rs:160` だけ／B で SPEC 840 行は真のまま／`since_key` の始点 `last_input_at` は leading・trailing で同じ意味／実 config の値（`normal_mode=substring`・`migemo_enabled=true`・`show_icons=true`・`result_limit=200`）。

⚠️ の採否:

- C でも `cancel()` が残るので SPEC 840 行は文字どおりには真、という指摘 → B を採るので争点にならない
- Fuzzy の利用者へ CPU を外挿できない（採る）→ 記録に「Substring で測った」と書き、外挿しない
- 実 `index.bin` は v10・測定プロファイルは v12（採る）→ #1596 と同じく使い捨てプロファイルで測り、実ファイルは触らない
- 結果のフレームが min_interval で次の打鍵を押しうるので `since_key` に入らない遅れがある（採る）→ 測っていないものとして記録する
- `egui_input:changed` の trace が `last_input_at` より前にある（採る）→ 前後で同じ測り方なので差は比べられる。絶対値の注記を添える
- 30 ms は名目値（採る）→ `egui_input:changed` の `ts_ms` から実間隔を出し、記録に書く
- 続けた打鍵の p50 の母集団（採る）→ 「バーストの最後の打鍵」の `settled` に絞る。B では途中の打鍵も leading で出るので、全打鍵の p50 も併記する
- CPU は trace を切った別の走りで測る（採る）

## 採る案

**B（interval を 50 → 15 ms）**。理由:

- 打鍵の間に disarm のフレームが走れば、30 ms 間隔の打鍵は leading になり、見える遅れは正味だけになる（HAL9000・144 Hz で測って確かめる）。trailing に落ちても受け入れ（≤ 40 ms）の内に収まる見込み
- 変更は `new_search_debounce` の 1 値と値の写し 2 か所。trailing・cancel・armed の消費者・`is_unsettled`・SPEC 840 行はすべて意味が変わらない
- C は見える遅れが起床に依らない点で強いが、trailing の機構を消すので `Debouncer`・`is_unsettled`・`FolderFrame`・`RowsSnapshot::input_idle` の doc・`docs/architecture.md`・H7 の注釈・SPEC 840 行を書き直すことになる。B が受け入れを満たす以上、その費用に見合わない

B の副作用: armed の窓が 15 ms になるので、15 ms より間の空いた打鍵の間にアイコン抽出が積まれうる（抽出は engine lock を経ない）。打鍵中の CPU の測定にはこれも入る。今でも 50 ms より間の空いた打鍵では同じことが起きている。
