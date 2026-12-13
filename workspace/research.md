# 調査: issue #1666（キャッシュ済みのアイコンを結果と同じフレームで出し、icons.bin をシャットダウンでも保存する）

## issue の要約

- 検索結果が確定してから行のアイコンがそろうまで、GPD WIN Mini（120 Hz）で p50 約 70 ms。icons.bin にあるアイコンでも同じ。
  - 約 55 ms: 抽出要求のゲート `RowsSnapshot::input_idle`（= `!search_debounce.is_armed()`、armed の窓 50 ms）が開くまで要求を積まない。
  - 約 14 ms: 要求から取り込みまでの床。worker の `egui_ctx.request_repaint()` が配送の下限間隔（120 Hz で 8.3 ms）を待つ。
- `icons.bin` は `flush_persistent_state` でしか書かれず、それを呼ぶのはトレイの終了（`exit-requested`）と updater の `on_before_exit` だけ。OS のシャットダウンで終わると保存されない。
- Fine の裁定（2026-12-13、決定カード）: 「SYNC + BYPASS + 終了時保存」を製品化する。打鍵中の抽出（NOGATE）は入れない。

## 計測（調査用ブランチ `claude/project-thread-bkhh78` の 7f152a0 / 0c8fa0a。どちらも revert 済み）

GPD の `C:\workspace\perfstudy-out\icon\summary.txt` / `summary2.txt`。使い捨てプロファイル・3 巡。
- W0（既定・icons.bin あり）: 確定 → そろう p50 71.1 ms。W0'（最後に再測）69.5 ms。
- W1（SYNC）: 1.9 ms。hits 94%（1441/1528）。UI スレッドの負担 1 回 p50 0.2 ms・最大 1.1 ms。
- W2（BYPASS）: 要求 → 取り込み p50 14.0 → 2.7 ms。確定 → そろう 58.6 ms（残りはゲート）。
- 打鍵から検索の確定（打ち終わり）p50 3.3〜5.1 ms で条件間に差なし。`egui_search:dropped` 0 件。

## 関連するファイル・シンボル

- `src-tauri/src/egui_shell/results_view.rs`
  - `ResultsView`（`icon_textures` / `icon_attempts` / `icon_pending` / `icon_tx` / `icon_rx`）
  - `ResultsView::request_icons_for_results`・`ResultsView::spawn_icon_load`（worker の末尾で `egui_ctx.request_repaint()`）
  - `EguiView for ResultsView::update`: 冒頭で `icon_rx` を drain → `results_list_ui` で全行を描く → 世代交代なら `retain_visible` → `snapshot.input_idle` なら `layout::icon_prefetch_range` の範囲で `request_icons_for_results`
- `src-tauri/src/egui_shell/icon_textures.rs`: `png_to_color_image`・`needs_extraction`・`wanted_icon_keys`・`visible_icon_keys`・`icon_for_row`、ソーステキスト検査 `icon_gate_keeps_input_idle_semantics`
- `src-tauri/src/egui_shell/layout.rs`: `icon_prefetch_range`（可視 + 上下 1 画面）
- `src-tauri/src/commands/icon.rs`: `ensure_icon_cache_loaded_if_enabled`・`load_icon_pngs`（3 段ロック規律）
- `src-tauri/src/icon.rs`: `IconCache::get`（read-only・アクセス順を変えない）・`IconCacheState = Mutex<Option<IconCache>>`
- `src-tauri/src/egui_shell/window_coordinator.rs`: `wake_results_bypassing_gate`（#1612）。`egui_shell/mod.rs` が re-export
- `snotra-egui-runtime/CLAUDE.md`「配送の規律」: 迂回の要求は「呼ばれる数が打鍵の速さに比例し、ポインタ移動などの入力の洪水に比例しないもの」に限る
- `src-tauri/src/main.rs`: `flush_persistent_state`・`setup_exit_listener`（`handle_for_exit.exit(0)`）・`tauri::Builder::run(app_context)`
- tao 0.38.0 `platform_impl/windows/event_loop.rs` の `thread_event_target_callback`: `WM_ENDSESSION`（wParam=TRUE）で `event_loop_runner.loop_destroyed()` → `std::process::exit(0)`。tauri-runtime-wry は `Event::LoopDestroyed` を `RunEvent::Exit` としてコールバックへ渡す。スレッドのイベント対象ウィンドウは `HWND_MESSAGE` ではなく親無しの `WS_OVERLAPPED`（シャットダウンのブロードキャストが届く）
- `SPEC.md` §3.4「UI への受け渡しは worker スレッドで PNG を取得 → decode → テクスチャ登録」・§13.2

## 再利用できる既存のパターン

- `wake_results_bypassing_gate`（view.rs の snapshot publish が使う）
- `IconCache::get` の read-only 規律
- `layout::icon_prefetch_range`（範囲の算出）
- `tauri::Builder::build(ctx)` + `App::run(|app, event| …)`（tauri の標準の終了フック）

## 技術的な制約

- `TextureHandle` は results ウィンドウの `egui::Context` に従属する。UI スレッドで `load_texture` できるのは results の `update()` の中だけ。
- 描画より前に、そのフレームのスクロール位置は分からない（`ScrollArea::end()` が `scroll_to_me` を適用した後の値は描画の後に出る）。描く前に引く範囲は、前フレームの位置から導いた範囲と、選択行の近傍の和で近似する。
- UI スレッドで `IconCacheState` のロックを待たない（worker の `ensure_icon_cache_loaded_if_enabled` は icons.bin のロードをロックの中で行う。初回 10 ms）。`try_lock` で取れなければそのフレームは引かず、worker 経路に任せる。
- `IconCache` が `None`（未ロード）なら引かない（ロードは worker の仕事のまま）。
- BYPASS はスクロールで積まれる要求にまで広げると、ホイールの洪水に比例する。迂回は世代ごとに 1 回（打鍵に比例）へ絞る。
- tao の `WM_ENDSESSION` は `loop_destroyed` の直後に `process::exit(0)` する。`RunEvent::Exit` のコールバックは、その前にイベントループのスレッドで同期に走る。

## 未解決の疑問

- `RunEvent::Exit` のコールバックで `flush_persistent_state` を呼ぶと、トレイの終了（`exit(0)` → ExitRequested → Exit）でも 2 回目の flush が走る。履歴は `NEXT_SAVE_SEQUENCE` の単調ガード、アイコンは `save_if_dirty` で無害のはず（要確認）。
- `WM_ENDSESSION` がイベントループのスレッドへ届く時点で、そのスレッドが engine のロックを持ったまま送信メッセージを処理する経路（再入）があるか。あれば flush が自分自身を待って止まる。
- 実機のシャットダウンで本当に保存されるか。代わりに、計測用に起動したプロセスのイベント対象ウィンドウへ `WM_ENDSESSION`（wParam=1）を送って確かめる。
