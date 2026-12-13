# 計画: issue #1666（キャッシュ済みのアイコンを結果と同じフレームで出し、icons.bin をシャットダウンでも保存する）

## 目的と受け入れ条件

1. **icons.bin にあるアイコンは、結果の行が初めて描かれるフレームで一緒に描かれる。** 抽出ゲート（`RowsSnapshot::input_idle`）を待たず、worker も通さない。
   - 受け入れ: GPD で、確定 → アイコンがそろうまでの p50 が、icons.bin ありの条件で 10 ms 未満（試作では 1.9 ms、基準は約 70 ms）。
   - UI スレッドで `IconCacheState` のロックを待たない（`try_lock`。取れなければそのフレームは引かない）。ロックを持つのは PNG のバイト列を複製する間だけで、decode と `load_texture` はロックの外で行う。
   - `IconCache` が未ロード（`None`）なら引かない（ロードは worker の仕事のまま）。
2. **結果の世代ごとに最初の 1 回だけ、抽出完了の wake を配送の下限間隔の外へ出す。** スクロールで積まれる 2 回目以降の要求は、これまでどおり下限間隔に従う。
   - 受け入れ: キャッシュに無いアイコンを含む世代で、要求 → 取り込みの床（試作で 14.0 ms）が縮む。
3. **OS のシャットダウン・サインアウト（`WM_QUERYENDSESSION`）で `flush_persistent_state` を呼ぶ。** platform スレッドの最上位ウィンドウ（`Snotra Platform`）のウィンドウプロシージャで、返答する前に同期で保存する。
   - 受け入れ: 計測用に起動したプロセスの `Snotra Platform` ウィンドウへ `WM_QUERYENDSESSION` を送ると、`icons.bin` が書かれ、`TRUE`（終了を許す）が返る。プロセスは生きたまま。
4. 打鍵中のゲート（`input_idle`）と、抽出の範囲（`icon_prefetch_range`）は変えない。NOGATE は入れない（Fine の裁定）。

## 変更するファイル

- `src-tauri/src/egui_shell/icon_textures.rs`: 新しい純粋関数 `cached_icon_rows`（描く前に引く行の添字を、前フレームの範囲と選択行の近傍から導く）と `cached_icon_candidates`（その行のうち、テクスチャも in-flight も引き済みも無いキー）。単体テスト。ゲートのソーステキスト検査の doc に、キャッシュ済みはゲートの外で引くことを足す。
- `src-tauri/src/egui_shell/results_view.rs`:
  - `ResultsView` に `icon_cache_probed: HashSet<String>`（この世代で icons.bin を引き済みのキー。世代交代でクリア）、`last_list_offset_y` / `last_list_viewport_h`（前フレームの `ScrollArea` の値）、`icon_wake_bypass_pending: bool`（世代交代で true、最初の spawn で false）を足す。
  - `ResultsView::draw_cached_icons`（新設）: 描画の前に呼ぶ。上の 2 関数で候補を出し、`try_lock` → `IconCache::get` → バイト列を複製 → ロックを外す → decode → `load_texture` → `icon_textures` へ。
  - `spawn_icon_load` に `bypass_gate: bool` を足す。真なら worker の末尾で `wake_results_bypassing_gate(&app)`、偽ならこれまでどおり `egui_ctx.request_repaint()`。`request_icons_for_results` が `std::mem::take(&mut self.icon_wake_bypass_pending)` を渡す。
  - `update`: 世代交代の検知を描画の前へ寄せたまま、`icon_cache_probed` のクリアと `icon_wake_bypass_pending = true` を足し、`results_list_ui` の前で `draw_cached_icons`、後で前フレームの値を保存する。`RowsSnapshot::input_idle` の doc を「worker の抽出のゲート。キャッシュ済みの描画はゲートの外」へ直す。
- `src-tauri/src/egui_shell/window_coordinator.rs`: `wake_results_bypassing_gate` の doc の「snapshot を発行したフレームのみ」に、抽出完了（世代ごとに 1 回）を足す。
- `src-tauri/src/platform/wndproc.rs`: `WM_QUERYENDSESSION` を受けたら `flush_persistent_state` を呼んで `LRESULT(1)` を返す。`AppHandle` は platform スレッドの thread_local に置く。
- `src-tauri/src/platform/mod.rs`: `platform_thread_loop` の入口で、その thread_local に `AppHandle` を入れる（ウィンドウ生成より前）。
- `src-tauri/src/main.rs`: `flush_persistent_state` の doc に呼び手（シャットダウン）を足す。
- `SPEC.md`: §3.4「UI への受け渡し」を、icons.bin にあるものは描く前に UI スレッドで decode する形に直す。§13.2 に、保存の契機（トレイの終了・`/q`・アップデートの前・OS のシャットダウン/サインアウト）を足す。
- `docs/architecture.md`: アイコンの節（121 行付近）に、キャッシュ済みを描く前に引くことを 1 行足す（写しにせず正本 `results_view.rs` を指す）。
- `snotra-egui-runtime/CLAUDE.md`: 「配送の規律」の迂回の前例に、抽出完了の wake（世代ごとに 1 回）を足す。
- `PERFORMANCE.md`: 「採用: キャッシュ済みのアイコンを描く前に引き、抽出完了の wake を世代ごとに 1 回迂回させる（#1666）」の節。条件・A/B の値・測っていないもの。

## 実装の順序

1. 純粋関数 2 つと単体テスト（Red → Green）。
2. `draw_cached_icons` と `update` の配線。
3. 世代ごとの迂回。
4. `WM_QUERYENDSESSION`。
5. 文書（SPEC・architecture・runtime の CLAUDE.md・各 doc）。
6. GPD で A/B（基準 = origin/main、新 = この版。どちらにも同じ一時的な計測の trace を手元で当てる。trace はコミットしない）と、`WM_QUERYENDSESSION` の確認。PERFORMANCE.md に記録。

## 不変条件と異常系

- `IconCache::get` は read-only のまま（アクセス順を変えない）。UI スレッドは `IconCacheState` を `try_lock` でしか取らない。
- `icon_attempts` と `icon_pending` は描く前に引く経路では触らない。in-flight のキーも引く（worker は全件がそろってから送るので、除くと遅い抽出の間に来た新しい世代で描かれない。後から届いた結果はテクスチャを差し替えるだけ）。worker が諦めたキー（`ICON_MAX_ATTEMPTS`）は引かない。
- `icon_cache_probed` は世代交代でクリアする（クリアしないと、新しい世代で同じキーを引かない）。世代内のスクロールでは増えるだけで、上限は `snapshot.rows` の件数。
- 引けなかったキー（キャッシュに無い・decode に失敗）は `icon_cache_probed` に入るだけで、worker 経路（ゲートの後）がこれまでどおり抽出する。`try_lock` が取れなかったフレームは `icon_cache_probed` に入れない（次のフレームで引き直す。来なければ worker 経路が拾う）。
- 迂回は世代ごとに最大 1 回。フラグは spawn のときに UI スレッドで取り出し、worker のクロージャへ値で渡す（共有の旗にしない。古い世代の worker が新しい世代の分を消費しない）。
- `WM_QUERYENDSESSION` で保存しても終了が取り消されることがある。そのときは早めに保存しただけで害は無い（`save_if_dirty`・履歴の seq ガード）。
- `WM_QUERYENDSESSION` の保存は platform スレッドで行う。tao のイベントループのスレッドで行わないのは、tao の `call_event_handler` が再入で panic（release は abort）するため（反証 ⚠️1-A）と、UI スレッドで engine のロックを待たないため（#1123）。

## テスト方針と検証コマンド

- `icon_textures.rs` の単体テスト: `cached_icon_rows`（前フレームの範囲と選択行の近傍の和・`len` でのクランプ・`viewport_h = 0`・空）、`cached_icon_candidates`（テクスチャ有り・in-flight・引き済み・重複・`icon_key` を持たない行を除く）。
- `docs/build-commands.md`「変更後の検証チェックリスト」の該当カテゴリ（A: fmt/clippy/test、C: smoke。表示経路を変えるため）。Windows でしか走らないので、GPD で実行する。
- GPD の A/B（上の 6）と `WM_QUERYENDSESSION` の確認。

## SPEC.md・関連文書の更新

- 要る（上の「変更するファイル」）。仕様変更である（§3.4 の受け渡しの記述を変える）。

## 作業項目

### フェーズ 1: 描く前に引く

- [x] `cached_icon_rows` / `cached_icon_candidates` とテスト
- [x] `ResultsView` のフィールドと `draw_cached_icons`、`update` の配線
- [x] `RowsSnapshot::input_idle` とゲート検査の doc

### フェーズ 2: 世代ごとの迂回

- [x] `spawn_icon_load(bypass_gate)` と `icon_wake_bypass_pending`
- [x] `wake_results_bypassing_gate` の doc と `snotra-egui-runtime/CLAUDE.md`

### フェーズ 3: シャットダウンの保存

- [x] `wndproc.rs` の `WM_QUERYENDSESSION` と、`platform/mod.rs` の thread_local
- [x] `flush_persistent_state` の doc（OS の終了の知らせは起動の途中にも届きうるので、`state` を `try_state` にした）

### フェーズ 4: 文書と計測

- [x] `SPEC.md` §3.4 / §13.2、`docs/architecture.md`
- [x] GPD で検証（カテゴリ A・C）、A/B、`WM_QUERYENDSESSION` の確認
- [x] `PERFORMANCE.md` の節

### 実行記録

- /race-check（基準 origin/main・71b59fd）: 境界 3 つ、すべて [安全]。(1) `draw_cached_icons` の `IconCacheState` の読み: 失効は worker と同じくキーで無害、`try_lock` が取れないフレームは引き済みにしないので次のフレーム（worker の完了の wake）で引き直す、テクスチャは同じフレームで描くので wake は要らない。順序（世代交代のクリア → 描く前に引く → 描画）にコメントを足した。(2) platform スレッドの flush: platform スレッドは engine のロックを文の中でしか持たず（`tray.rs`）、`ShellExecuteW` の間も持たない（`launch_item_with_state`）ので、送信メッセージの配送で自分を待たない。tray の終了の flush とは engine・`HISTORY_WRITE_STATE`・`IconCacheState` の mutex で直列になる。(3) 世代ごとの迂回: 旗は spawn のときに値で渡すので、古い世代の worker が新しい世代の分を消費しない。hide をまたいでも、hidden の results への wake は無害（`wake_results` の doc）

- ラウンド 1（GPD・アンカー b19fc1c）: verify:tree A,C = red（clippy `single_range_in_vec_init` 1 件・テストの `&[4..99]`。fmt / check / 各 test / doc / C の build・npm test・test:powershell・smoke:startup・smoke:egui / F は緑）。テストの範囲を `std::slice::from_ref` で渡す形に直した。委譲レビューはこのラウンドでは起動せず、直した HEAD で起動する
- ラウンド 2（GPD・アンカー c3c86ee）: verify:tree A,C = green（warnings なし）。委譲レビュー 1 体: Critical 0 / High 0 / Medium 2 / Low 9（⚠️ 5）。変異: 純粋関数 M1〜M7 は 7/7 killed（assert で赤）、results_view.rs / wndproc.rs の 3 件は単体テストが無く survived（X1 世代交代の `icon_cache_probed.clear()` を消す・X2 `mem::take` をやめて毎回迂回・X3 WM_ENDSESSION の wParam 条件を落とす。X3 は無害、X1/X2 は検知器の無い所として残す）。実地: tao-0.38.0 の event_loop.rs で WM_ENDSESSION → exit(0)・WM_QUERYENDSESSION 未処理を確認。直したもの: R1（SPEC §3.4 に、icons.bin が未ロードの間は描く前に引けない前提を書き添え）、R2（`try_state` のコメントが偽だった。常に Some であることと、それでも `state()` にしない理由（wndproc での panic）に直した）、R3（wndproc の WM_CONTEXTMENU のコメントを自分の分岐の上へ戻した）、R9（WM_ENDSESSION の保険が効くとは限らないことを doc に足した）。残したもの: R4〜R8・R10・R11（言い回し・精度だけで、挙動を変えない）
- ラウンド 3（GPD・アンカー cbc1d52）: verify:tree A,C = green（warnings なし）。修正は文書・コメントだけ（R1・R2・R3・R9）で、委譲レビューは繰り返さない

- /code-review high（claude/project-thread-bkhh78・e99a200）: 5 件（important 1・nit 4）。直したもの 4 件: (1) in-flight のキーを描く前に引く候補から外していたため、同じ要求の遅い抽出を待つ間に来た新しい世代で、icons.bin にあるアイコンが描かれなかった → in-flight も引く (2) decode できないバイト列を世代ごとに decode し直していた → worker が諦めたキーは引かない (4) 世代交代のフレームで前の世代のスクロール位置の行まで decode していた → そのフレームは選択行の近傍だけ (5) `wake_results_bypassing_gate` の doc の呼び手の数え上げ → 正本を指す形に。残したもの 1 件: (3) 毒された mutex での `unwrap` が wndproc で panic しうる——release は `panic = "abort"` で、毒されるのは先に panic したときだけなので、その時点でプロセスは既に落ちている
- /code-review high（b017d0a）: 2 周目。直したもの: architecture.md の迂回の一覧を正本への参照に、`spawn_icon_load` の doc を 2 つの wake に、世代交代のクリアを `generation_changed` の分岐へ、SPEC §3.4 の効かない場合に索引の再構築を含める。(a)「`wanted` が空でも旗を取り出す」は 1f3aa93 で入れたが、3 周目（b017d0a..1f3aa93）で「`mem::take` により元から世代あたり高々 1 回で、前へ動かすと後から積む最初の分が迂回しなくなるだけ」と指摘され、10b95cf で戻した
- /code-review high（b017d0a..10b95cf）: correctness 0 件・nit 4 件。直したもの: doc の重複・回数の上限の言い方（打鍵ではなく世代の変わり目）・見出し名（bed449a、文書とコメントだけ）。残したもの: 旗を取り出す位置を守るテストが無い（ResultsView は AppHandle を要し単体で組めない。変異 X2 と同じ検知器の無い所として PR に書く）

## 未確定（実装前に潰す）

- [x] （裁定）どの組み合わせを製品化するか — 決定カード「アイコン高速化で、どの組み合わせを製品化しますか」に Fine が「SYNC+BYPASS+終了時保存」と回答（2026-12-13）。NOGATE は入れない。
- [x] シャットダウンの保存を tao の `RunEvent::Exit` で受けるか、platform スレッドの `WM_QUERYENDSESSION` で受けるか — 後者。前者は tao の再入 panic（release は abort）で flush が走らない経路があり（反証 ⚠️1-A）、UI スレッドで engine のロックを待つ。後者は Snotra の platform スレッド（egui を持たない）で、`WM_ENDSESSION` より前に必ず届く。
- [x] 迂回を絞らない版（試作の BYPASS）と、世代ごと 1 回の版の違い — 試作は絞らない版で測った（反証 M-1）。スクロールの洪水に比例させないため、製品は世代ごと 1 回に絞る。効果は A/B で取り直す（フェーズ 4）。
- [x] 描く前に引く処理が、ロックを持ったまま decode していた（反証 ⚠️3-A）— 製品はバイト列を複製してからロックを外す。

## 承認

- [x] 承認済み — 2026-12-13 / 問い: "この計画で実装に進めてよろしいですか" / 回答: "この計画で進める"

## セルフレビュー

- リスク: 高（並行性: UI スレッドと worker が `IconCacheState` を共有、wake の配送の規律、シャットダウン時の保存）
- plan-review: 反証役 1 体（Step 3b）の所見を反映。実装後に `/race-check` を当てる
- エージェント数: 1
- 要対処: 反証の 6 件（⚠️1-A・1-B・3-A・争点 4 の 3 点・争点 5・M-1）を計画へ反映
- 未検証: 実機のシャットダウン（`WM_QUERYENDSESSION` の送信で代える）、SYNC + 世代ごと迂回の組み合わせの数値（フェーズ 4 で測る）
- check スキル: なし（実装後に /race-check）
