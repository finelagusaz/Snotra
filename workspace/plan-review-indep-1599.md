# #1599 独立導出（コードから。workspace/ の計画文書は読んでいない）

- 入力: `gh issue view 1599` の本文だけ。ブランチ `feat/search-debounce-1599`（HEAD `950f1b77` 時点のツリーを読んだ）
- 計画の文書（`workspace/plan.md` など）は開いていない・目にしていない
- 母集団: `git grep -n -i debounc` と `git grep -n -E "50 ?ms|trailing|leading …|バースト"` を、指定のパス
  （`src-tauri/src` `snotra-egui-runtime/src` `snotra-core/src` `scripts` `docs` `SPEC.md` `PERFORMANCE.md`
  `src-tauri/CLAUDE.md` `AGENTS.md`）へ当てた。`src-tauri/src/config_watcher.rs` の debounce（config 監視の 100 ms）と
  `view.rs:441` の 50ms（#872 の別件）・`startup.rs:920` は無関係として外した
- ⚠️ 見ていない範囲: `formal/`・`.claude/skills/`・`.claude/agents/`・`snotra-settings/` は指定のパスの外なので grep していない

## 0. 機構の要点（以下の判定の前提）

- `Debouncer`（`src-tauri/src/egui_shell/layout.rs:666-735`）: 状態は `Idle` / `LeadingOnly` / `TrailingPending`。
  `on_input` は `Idle` なら leading（true）を返して `LeadingOnly`、armed 中なら `TrailingPending`。
  `poll(elapsed)` は armed かつ `elapsed >= interval` で `Idle` へ落とし、`TrailingPending` だったときだけ true
- 値の正本は `LauncherController::new_search_debounce`（`launcher_controller.rs:134-136` の `Duration::from_millis(50)`）。
  構築時（:111）と reset-on-show（`frame_stages.rs:53`）が共有
- 打鍵（Plain）: `search_flow.rs:266-272` で `last_input_at = now` → `on_input()` が true なら `run_search_with`（leading）→
  `request_repaint_after(interval)`
- 毎フレーム: `view.rs:1279` `drain_search` → `view.rs:1282` `poll_search_debounce`（`search_flow.rs:294-308`。trailing を撃ち、
  armed なら残余を `request_repaint_after`）
- worker（`search_worker.rs:27-29,42-44`）は溜まった要求の最後だけを走らせる。採り込みは seq が現 pending と一致したときだけ
  （`drain_search`・`SearchState::accept_worker_rows`）。追い越された結果は `egui_search:dropped`（reason="seq"）

## 1. armed 状態（`is_armed`）の消費者 — 全件

`git grep -n -E "is_armed|is_search_armed|\.interval\(\)|is_unsettled\(|enter_folder\(" -- src-tauri/src` を実行した結果。
製品の呼び出し点は下の表のとおり。テストの呼び出しは `search_state.rs` に `enter_folder("…", bool)` が 33 件、
`is_unsettled(true|false)` が 22 件ある（`git grep … | wc -l` で数えた）。`layout.rs` のテストは自前の `Debouncer` を建てている。
`.interval()` の製品側の呼び出しは `search_flow.rs:271,304` の 2 件。
あわせて `デバウンス|連打|armed` の概念語でも grep した（`debounc` では当たらない語）。新しく見つかった現在形の記述は
`PERFORMANCE.md:12`（「入力デバウンス」。もともと捕捉済み）、`results_view.rs:780`・`view.rs:1331`・`icon_textures.rs:433`（「連打中は icon worker を積まない」）。
`SPEC.md:507`（ウィンドウ位置のデバウンス保存）は別件。

| # | 消費者 | 何に使うか | debounce をなくす | 待ちを縮める | 今のまま |
|---|---|---|---|---|---|
| A1 | `search_flow.rs:301`（`poll_search_debounce`） | armed 中の repaint 残余の再要求 | 関数ごと消える | 変更なし | – |
| A2 | `activation.rs:600`（`on_enter`） → `SearchState::is_unsettled(armed)` → `should_flush_on_enter` | Enter 時の同期 flush 判定 | 引数が消える。`is_unsettled` は `pending_seq != 0 \|\| restored_rows_stale` だけになる（毎打鍵がその場で要求を出すか同期で行を差し替えるので、「最新クエリの要求がまだ出ていない」区間が無くなる）。⚠️ この主張は `run_search_with` の Plain 分岐が打鍵の同じフレームで必ず `issue_search` か `set_results` に至ることに依る（`search_flow.rs:84-109` で確認。送信失敗も `set_results(空)`） | 変更なし | – |
| A3 | `folder_nav.rs:194`・`:228` → `SearchState::enter_folder(dir, armed)` → `FolderFrame::unsettled_at_entry` | folder 往復を跨いだ未反映 | 引数が消える（`enter_folder` のシグネチャ変更） | 変更なし | – |
| A4 | `launcher_controller.rs:166-168` `is_search_armed` → `view.rs:1333` `input_idle = !is_search_armed()` → `RowsSnapshot::input_idle`（`results_view.rs:37-41`）→ `results_view.rs` の `if snapshot.input_idle {`（icon worker のゲート） | 連打中は icon worker を積まない perf ゲート | **材料が消える。** 置き換えを決める必要がある: (a) 常に true（毎打鍵の結果でアイコン要求が出る）か (b) 打鍵からの時間で判定（期限を待つ armed 状態を別に持ち直すことになり、`src-tauri/CLAUDE.md`「イベント駆動 wake の不変条件」の残余再要求も要る）。ソーステキスト検査 `icon_textures.rs:422-432` `icon_gate_keeps_input_idle_semantics` が `view.rs` の逐語 `let input_idle = !self.controller.is_search_armed();` を assert しているので、(a)(b) どちらでもこの検査を直す | コードは変更なし。ただし armed の時間が D に縮むので、30 ms 間隔の打鍵の間でも `input_idle` が真になるフレームが生じる。ゲート本体（`results_view.rs:783` `if snapshot.input_idle {` の内側で viewport 範囲のアイコン抽出を要求する）を読んで確かめた。**アイコン要求が打鍵ごとに出る**ので、ゲートは実質効かなくなる。CPU の測定に icon worker を含める。**「連打中は icon worker を積まない」と現在形で書いた doc（`results_view.rs:37`・`:780-782`・`view.rs:1331`・`launcher_controller.rs:166`・`icon_textures.rs:433` の assert メッセージ）は、30 ms 間隔の打鍵では偽になる**（⚠️ 間隔 < D のバーストではなお真。今の 50 ms でも 60 ms 間隔の打鍵では同じく偽なので、もともと近似である。直すか、「間隔 < D の連打」へ言い換えるかは判断が要る） |
| A5 | `launcher_controller.rs:73,111`・`frame_stages.rs:53`・`search_flow.rs:33`・`activation.rs:517,602`・`search_flow.rs:276,283`（`cancel` / 作り直し） | armed を落とす経路 | すべて消える | 変更なし | – |

`last_input_at`（`launcher_controller.rs:74,112`・`search_flow.rs:93,267,296,305`）は debounce と対で動くが、
`issue_search(self.last_input_at, …)`（`search_flow.rs:93`）が `since_key_us` の起点として使う。**なくす案でも
`last_input_at` は残す**（`since_key_us` の測定器の始点。`search_dispatch.rs` の `//!`「計測コードが改修の前後で同じ区間を測る」）。

## 2. 案ごとの変更ファイルとシンボル

### 2a. debounce をなくす（打鍵ごとに発行し worker の `coalesce` に任せる）

コード:
- `src-tauri/src/egui_shell/layout.rs`: `Debouncer`・`DebounceState`・`impl Debouncer`（`new`/`interval`/`is_armed`/`on_input`/`poll`/`cancel`）の削除。
  テスト `leading_fires_on_burst_start_then_trailing`・`no_leading_mode_only_trailing`・`cancel_disarms_pending_trailing`・
  `leading_only_burst_does_not_fire_trailing` の削除。`//!`（:3「検索 debounce の判定」）と `FrameTimer` の doc（:652「間隔は debounce 幅・打鍵間隔まで開く」）の書き換え
- `src-tauri/src/egui_shell/mod.rs:104-105`: `pub(crate) use layout::Debouncer;` とコメントの削除
- `src-tauri/src/egui_shell/launcher_controller.rs`: フィールド `search_debounce`（:73）・初期化（:111）・`new_search_debounce`（:127-136）・`is_search_armed`（:166-169）。`use` 行（:53）
- `launcher_controller/search_flow.rs`: `//!`（:1）、`clear_search` の doc と `cancel`（:26-33）、`on_input_changed` の Plain/Instant/Command 分岐（:264-284。Plain は `run_search_with` を無条件に呼ぶ。`request_repaint_after(interval)` も消える）、`poll_search_debounce`（:293-308）の削除、コメント :104（「debounce が armed でない Enter が…」）
- `launcher_controller/activation.rs`: :516-517（`enter_tool` 前の cancel）、:598-603（`is_unsettled(armed)` と cancel）
- `launcher_controller/folder_nav.rs:194,228`: `enter_folder` の第 2 引数
- `launcher_controller/frame_stages.rs`: `//!`（:5 の `poll_search_debounce` 名指し）と :42-53（debounce の作り直し）
- `search_state.rs`: `enter_folder(dir, armed)`（:348）・`is_unsettled(armed)`（:645）のシグネチャ、`FolderFrame::unsettled_at_entry` の doc（:85-101「控えた armed は減衰しない…」）、`is_unsettled` の doc（:593-643。armed の disjunct・reset 経路・`last_input_at` の議論）、`should_flush_on_enter` 周辺。テスト `unsettled_covers_in_flight_after_trailing_fired`（:1110-）・`folder_entry_captures_armed_not_only_in_flight`（:1185-）など `is_unsettled(true/false)`・`enter_folder(_, bool)` を呼ぶテスト全部（⚠️ 件数は `cargo build -p snotra --all-targets` の compile-fail で数える）
- `view.rs`: :831 のコメント（「debounce leading で同期検索」。⚠️ 今でも「同期検索」は偽——leading は worker へ出す）、:1278-1282（`poll_search_debounce` の呼び出しとコメント）、:1331-1333（`input_idle` の材料。A4 の決定次第）
- `results_view.rs:37-41`（`RowsSnapshot::input_idle` の doc）と、ゲート本体（A4 の決定次第）
- `icon_textures.rs:388-432` `icon_gate_keeps_input_idle_semantics`（逐語 assert と doc）
- `search_dispatch.rs:9`（`Settled` の doc「trailing で発行した要求は…debounce の待ちを含む」）
- doc の先例参照: `lifecycle.rs:112`（「armed 期限 2 つ（`notify::NoticeSlot` / `layout::Debouncer`）」）、`notify.rs:4`（「layout.rs Debouncer と同じ流儀」）、`hide_request.rs:97`（「検索 debounce・通知期限・起動タイムアウトと同じ流儀」）——どれも存在しなくなるものを指す

文書・スクリプト:
- `SPEC.md:840`（§15.3「検索の debounce をキャンセルして即座に」）→ 偽。「通常検索を発行せず即座に」などへ
- `docs/architecture.md:177`（Debouncer の行）・`:184,187,190`（`debounce.cancel()`）・`:220`（`poll_search_debounce`）→ 偽
- `src-tauri/CLAUDE.md:32`（`layout.rs` — 「…debounce の純粋核」）→ 偽
- `PERFORMANCE.md:12`（「入力デバウンスは leading edge + trailing 50ms である」）→ 偽。`:1236`（#1443 の「`Debouncer` は…trailing を撃たない」）は採用記録の現在形 ⚠️（記録として残すか、撤去の追記を足すかの判断）
- `scripts/smoke-egui.ps1:154`（「debounce を跨がせる」）・`:483`（「debounce(50ms) の trailing を跨がせる」）→ 偽（sleep 120 ms 自体は残してよい）
- `scripts/lib/SnotraTraceInvariants.psm1:397-398`（H7 の発火のさせ方「`Debouncer`（leading）がバースト中の再発火を抑える…debounce 幅と拮抗する」）→ 偽。⚠️ debounce が無くなると H7 の故障注入が人工遅延なしで発火しうるので、記述を測り直す対象

偽にならないもの（列挙のみ）: `search_flow.rs:114,274`（「debounce しない・#532」— Instant 分岐の説明で、なくしても真）、
`PERFORMANCE.md:684,1243-1244,3768,4351-4371`（日付付きの計測記録。過去形で読める）、
`docs/adr/ADR-rescan-explicit-only.md:11`（ADR は凍結・直さない）、`docs/superpowers/**`・`docs/design/**`（更新しない記録。
`2026-08-10-search-worker-design.md` §4.6「debounce は維持する」は否定の根拠として読むべき箇所）

### 2b. 待ちを縮める（例 10〜20 ms）

コード:
- `launcher_controller.rs:135` `new_search_debounce` の `Duration::from_millis(50)` の 1 か所だけ（正本がここ 1 つであることは同関数の doc :129-131 が宣言している。`search_state.rs:100` は長さを書かない方針）
- `layout.rs` のテスト 4 本は自前の `Debouncer::new(50ms/30ms)` を建てる fixture なので**変えなくてよい**（製品値を主張していない）

文書・スクリプト（50 ms を現在形で書いているもの）:
- `PERFORMANCE.md:12`（「trailing 50ms」）→ 偽
- `docs/architecture.md:177`（「50ms arm」）→ 偽
- `scripts/smoke-egui.ps1:483`（「debounce(50ms)」）→ 偽（値の写し。待ち 120 ms は D ≤ 20 でも跨ぐので挙動は変わらない）
- `scripts/lib/SnotraTraceInvariants.psm1:397-398`（「検索時間が debounce 幅と拮抗する」）→ ⚠️ D=10 なら「拮抗」は崩れる（検索 7〜18 ms が D を上回る）。偽になりうる理由の説明なので、測り直すか一般化する
- `PERFORMANCE.md:4353-4355,4371`（#1596 の記録「debounce の 50 ms が正味より大きい」）→ 日付付き計測記録。新しい節で上書き関係を示す（記録自体は直さない）

⚠️ 30 ms 間隔の打鍵では偽になりうるもの（上の表の A4）: `results_view.rs:37`・`:780-782`、`view.rs:1331`、`launcher_controller.rs:166`、`icon_textures.rs:433` の「連打中は icon worker を積まない」。

真のまま: `SPEC.md:840`。`search_state.rs`・`search_dispatch.rs`・`lifecycle.rs`・`notify.rs`・`hide_request.rs`・`src-tauri/CLAUDE.md:32` の doc（値を書いていない）。`architecture.md:184-220`（cancel・poll は残る）

`scripts/smoke-egui.ps1` の挙動は変わらない。`Start-Sleep` を全件出して確かめた（`Send-KeyTap` の HoldMs は既定 50 ms・:158）。
- パスクエリの打鍵の間隔は、BackSpace → `c` が約 100 ms（hold 50 ＋ sleep 50・:479-481）、`c` → `:`・`:` → `\` が約 170 ms。results 検査の再注入（:452-455）も約 100 ms。
- どの間隔も今の 50 ms より長く、どの打鍵も今すでに leading である。D ≤ 20 にしても分類は変わらない。
- `SnotraTraceInvariants.psm1` の検索系の不変条件は H7（`dispatch_seq < pending_seq` の settled）だけで、発行数・件数には依らない（:17・:409-427）。
- よって `scripts/` の変更はコメントだけで済む。

### 2c. 今のまま

コード変更なし。受け入れ条件 1（p50 ≤ 40 ms）は満たせない（今 58 ms。打鍵から最低 50 ms 待つので構造的に不可能）。

## 3. 見える遅れの最悪の場合の見積もり

材料（`PERFORMANCE.md`「文字検索の打鍵ごとの最悪の場合（#1596・2026-12-05 計測・HAL9000）」）:
- 層 2 孤立した打鍵 `since_key_us`（leading・Substring）: 名前 3.3〜15.2 ms（最悪は表示後の `c` 14.4/15.1）、`c:\` 23.3/23.9
- 層 1 正味（Substring）: `c` p50 6.4〜7.9・3 モード max 9.5、`c:\` p50 16.3〜18.5・max 22.7、`c:\users\` max 22.9。Fuzzy の名前 max 14.4（`a.d`）
- 孤立打鍵の正味以外の残り約 7 ms（機序未測定）。trailing の `since_dispatch` − 正味は 0〜4 ms

式: 見える遅れ（下限）≈ 走っている検索の残り R（0〜前の正味）＋ 新しい要求の `since_dispatch`（≈ 孤立打鍵の値）。
（worker は `recv` → `coalesce` なので、走っている検索が終わるまで新要求は待つ。間の要求は `coalesce` で畳まれ 1 回しか走らない）

| 案 | 30 ms 間隔・名前クエリ | 30 ms 間隔・`c:\` | 最悪（前の検索の直後に打鍵） |
|---|---|---|---|
| なくす | 正味 ≤ 9.5 ms < 30 ms なので前の検索は終わっている → 孤立打鍵と同じ 4〜15 ms | `c:` の正味 ≈ 6 ms は 30 ms 内に終わる → 約 23 ms | 名前→名前: 9.5 + 15.2 ≈ **25 ms**（Fuzzy なら 14.4 + 14.4 + 7 ≈ 36 ms）。パス→パス（`c:\` → `c:\u`）: 22.7 + 23.9 ≈ **47 ms**、p50 で 18.5 + 23.3 ≈ 42 ms。今の続けた打鍵 58〜70 ms より小さい |
| 縮める（D） | 打鍵が leading になれば「なくす」と同じ。trailing に落ちたら D + 孤立値: D=10 → 14〜25 ms、D=20 → 24〜35 ms | D=10 → 約 33 ms、D=20 → 約 43 ms | trailing の時点で leading の検索がまだ走っていれば R が乗る: D + R + 孤立値。D=20・パス: 20 + (22.7−20) + 23.9 ≈ 47 ms 程度。⚠️ 間隔 < D の高速バースト（オートリピート・ロールオーバー）でだけ起きる |
| 今のまま | 58〜70 ms（実測） | 68.9 ms（実測） | 50 + 正味 + 残り ≈ 75 ms 程度（`c:\` max 69.8 実測） |

注: 「なくす」で 30 ms 間隔の場合、追い越し（R > 0）は起きにくい——追い越しが起きるのは打鍵間隔が `since_dispatch`（名前 ≤ 15 ms・パス ≤ 24 ms）より短いときだけである。
受け入れ条件の 30 ms 間隔では、なくす案・縮める案（leading になる場合）ともに p50 は孤立打鍵の値（名前で 4〜15 ms）に近づく見込み（⚠️ 見積もり。測っていない）。

CPU（推論・未測定）: 30 ms 間隔で今は「先頭 leading + 最後の trailing」の 2 回/バーストだが、なくす案・縮める案（leading になる場合）では毎打鍵 1 回。1 回は rayon で 16 スレッド並列（正味 名前 ≈ 2〜9 ms・パス ≈ 16〜18 ms）。
加えて A4 の icon ゲートが打鍵ごとに開くので icon worker の要求も増える。engine Mutex の UI スレッド側の取り手（`activation.rs:610` の Enter flush・`search_flow.rs:160` の `/r`）が待つ最大は「走っている検索 1 回の残り」で debounce の有無に依らない（頻度だけが上がる）。⚠️ `commands/launch.rs:55` がどのスレッドで走るかは確かめていない。

## 4. 「縮める」案で、30 ms 間隔の打鍵が leading になる条件

順序（`view.rs`）: 入力の処理（`search_input_ui` :991 → `on_input_changed` :1035）が先、`drain_search`（:1279）→ `poll_search_debounce`（:1282）が後。
ゆえに**同じフレームに次の打鍵が届くと、`on_input` が `LeadingOnly`（armed）を見て `TrailingPending` にし、`last_input_at` が更新されて
その後の `poll` は disarm しない**——その打鍵は trailing（D 後）になる。

配送（`snotra-egui-runtime/src/repaint.rs`）: 入力も `scheduler.request(ZERO)`（`runtime.rs:275`）を通るので、すべてのフレームは
`pace(deadline, gate)`（:111-122）＝「要求 deadline と、前回 dispatch + min_interval の遅い方」で配送される。
min_interval G = 1/リフレッシュレート（144 Hz で 6.94 ms、取得失敗・60 Hz で 16.7 ms。`FALLBACK_INTERVAL_NANOS` :98）。

記号: 打鍵 k の OS 到着 a_k、処理フレーム t_k（a_k ≤ t_k ≤ a_k + G）、`last_input_at` ≈ t_k。次の打鍵 a_{k+1} = a_k + 30。

**打鍵 k+1 が leading になる ⇔ 時刻 t_k + D 以降・a_{k+1} より前に、入力を含まないフレームが 1 枚ある（そこで `poll` が `LeadingOnly` → `Idle`）。**

そのフレームの時刻 P は、打鍵フレームの後に間のフレーム（worker の結果の `wake_main`、t_k + S 付近）があるかで決まる:
- 間のフレームが無い/D 以降: P = max(t_k + D, t_k + G)
- 結果フレームが t_k + x（x < D）にある: そこで `poll_search_debounce` が残余を再要求するので P = max(t_k + D, t_k + x + G)
- 結果フレームが D 以降に来るなら、そのフレームの `poll`（drain の後）が disarm する

十分条件（最悪の位相 t_k = a_k + G）: **G + max(D, x + G) < 30 ms**（x は D 未満で来た中間フレームの遅れ、無ければ 0）
- 144 Hz（G = 6.94）: 中間フレームが無ければ D < 23 ms。名前クエリの結果フレーム（x ≈ 4〜15 ms）が D より前に来ると x + G < 23 → x < 16 ms が要る。D = 10〜20 ならおおむね leading
- 60 Hz（G = 16.7）: G + G = 33.4 > 30 なので、最悪の位相では**満たせない**（⚠️ 位相次第で leading にも trailing にもなる）。trailing に落ちた打鍵は D + S（D=10 なら名前で 14〜25 ms）
- `last_input_at` は OS の到着ではなくフレームで打つので、30 ms の間隔はフレームの刻みで最大 G だけ縮む——これが上の式の左辺の G
- 予約は単一スロットで、より早い要求（打鍵・結果の wake）が割り込むと後の deadline は消える（`snotra-egui-runtime/CLAUDE.md`「配送の規律」）が、
  `poll_search_debounce` は armed の間毎フレーム残余を再要求するので、D の期限のフレームは失われない（:301-307）

帰結: 受け入れ測定（HAL9000・144 Hz・30 ms 間隔）では D ≤ 20 で大半が leading になり、「なくす」と区別がつかない見込み。
60 Hz の機体では一部が trailing に落ちる（⚠️ 未測定）。区別がつくのは間隔 < D の打鍵だけである。

## 5. 推す案

**待ちを縮める（D = 10 ms 前後）を推す。** 理由:
1. 変更は次で閉じる。
   - `new_search_debounce` の 1 値
   - 50 ms を写した散文 4 か所（`PERFORMANCE.md:12`・`architecture.md:177`・`smoke-egui.ps1:483`・`SnotraTraceInvariants.psm1:397`）
   - icon ゲートの「連打中は」の doc 5 か所を言い換えるかどうかの判断（A4・⚠️）
   `is_unsettled` / `enter_folder` / `unsettled_at_entry` / flush-on-Enter / icon ゲートの不変条件（#1038・#1039・#1074・#1079・#1133 で積んだもの）を作り直さずに済む。なくす案は A2〜A4 の述語を設計し直し、`/state-check`・`/race-check`・`/symmetric-check` を要する
2. 30 ms 間隔の打鍵は 144 Hz でほぼ leading になり、なくす案と同じ値が出る。trailing に落ちても D + S（名前で 14〜25 ms）で 40 ms を満たす。60 Hz でも目標を満たす余裕がある
3. 間隔 < D の高速バースト（オートリピート・ロールオーバー）では発行を間引く役が残る。#1596 の利用者判断「1〜2 フレームの差は知覚できない」から、D ≈ 1〜2 フレーム（144 Hz で 7〜14 ms）の待ちは許容範囲

保留点（⚠️）: icon ゲート（A4）は縮めた時点で実質効かなくなる。打鍵中の CPU に icon worker の費用が乗るかを測って記録する。測った結果が「縮めても leading にしかならない＝なくすと同じ」なら、機構を残す理由は高速バーストの間引きだけになる——その費用対効果で「なくす」に倒す判断は測定後に行う。

## 6. 受け入れ条件を測る作業

#1596 の使い捨ての手順（実 config・history を写したプロファイル 2 つ・`SNOTRA_CONFIG_DIR`・Alt+F12・`auto_update` 無効・v12 `index.bin` 約 160 万件・
release・`SNOTRA_TRACE=1`・`SendInput` の Unicode 注入（BackSpace は `keybd_event`）・表示 → 打鍵 → Escape を 10 巡）を、**変更前（`950f1b77`）と変更後**で同じ機体（HAL9000・144 Hz）で回す:
1. 続けた打鍵（30 ms 間隔）: `egui_search:settled` の `since_key_us` と `since_dispatch_us` の p50 / max。名前クエリで p50 ≤ 40 ms を確かめる（目標）
2. 孤立した打鍵（300 ms 間隔）: 同じ値が悪くならないこと（前後比較）
3. 打鍵中の CPU 時間: プロセスの CPU 時間（ユーザー＋カーネル）を打鍵区間の前後で差し引く（⚠️ #1596 は CPU を測っていない。手段を決める必要がある——`Get-Process` の `TotalProcessorTime` の差など）。icon worker の分も含む
4. 発行数: `dispatch_seq` の差（#1443 と同じ数え方。`settled`/`dropped` の件数は `coalesce` が間引いた要求を数えないので使わない）と、`egui_search:dropped` の reason="seq" の件数（追い越しの頻度）
5. leading / trailing の別: `since_key_us` と `since_dispatch_us` の差（leading は 3 µs 以内に一致・trailing は D 前後）で各打鍵を分類し、§4 の導出（144 Hz で大半 leading）を実測で確かめる
6. （任意・⚠️）60 Hz 表示での 30 ms 間隔
7. 記録: `PERFORMANCE.md` に新しい節（日付・機体・基準 sha・前後の表・CPU の増え方・測っていないもの）。#1596 の節の「debounce の 50 ms」の記述は日付付き記録なので直さず、新節から参照する。`PERFORMANCE.md:12` の現在形は直す
8. `SPEC.md:840` の確認: 縮める案なら真のまま（debounce は残り、Command 分岐は `cancel` する）。なくす案なら書き換える
9. 回帰: `npm run smoke:egui`（`scripts/smoke-egui.ps1` の `c` → `c:` → `c:\` の打鍵間隔はどれも 100 ms 以上で、今も D ≤ 20 でもすべて leading。挙動は変わらない。根拠は §2b の末尾）と `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリ

## 7. セーフティネットに当たるか

`.claude/rules/safety-nets.md` のフロントマター `paths` は `scripts/**` を含む。
- 縮める案: `scripts/smoke-egui.ps1:483`（コメントの値）・`scripts/lib/SnotraTraceInvariants.psm1:397-398`（コメント）を直すなら**当たる**。コメントだけの変更でも対象（ルート `CLAUDE.md` の規則 2 により、マージは合意してから・PR 本文冒頭に明記）
- なくす案: 同じ 2 ファイル（:154 も）に加え、H7 の発火手順の記述を測り直す必要があり、より強く当たる
- 直さない（散文の 50 ms を残す）選択をすれば当たらないが、`PERFORMANCE.md:12` 等と違い `smoke-egui.ps1:483` は現在形の値の写しで偽になる——AGENTS.md の「自分の変更が偽にした記述は範囲外に置けない」（`.claude/rules/governance-docs.md`）により直す側を推す
- コードと `SPEC.md`・`PERFORMANCE.md`・`docs/architecture.md`・`src-tauri/CLAUDE.md` は `paths` に無い（規範文書はルート `CLAUDE.md` と `AGENTS.md` だけ）
