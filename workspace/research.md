# 調査: フォルダ行を最初から標準の絵で描く

- 要求: フォルダ行は、結果と同じフレームで標準のフォルダの絵を描き、絵が違うフォルダだけ後から差し替える。もう無いフォルダや取得に失敗したフォルダも、標準の絵のまま残す（フィーネの裁定、2027-01-02）。
- 試作: 4e71ed2（このブランチの 1 つ目のコミット。計測の記録込み）。計測値は `/mnt/project-files/folder-icon/report.md` と `spike.md`。
- 関連: `src-tauri/src/icon.rs`（`prime_icon_shell`・`extract_png`）、`src-tauri/src/commands/icon.rs`（`prepare_icons`・`load_icon_pngs`・`load_icon_pngs_with`・`IconOutcome`）、`src-tauri/src/egui_shell/icon_textures.rs`（`IconMsg`・`wanted_icon_keys`・`icon_for_row`）、`src-tauri/src/egui_shell/results_view.rs`（`ResultsView`・`results_list_ui`）、`src-tauri/src/egui_shell/view.rs`（`prepare_icons` の呼び出し）、`src-tauri/src/egui_shell/window_coordinator.rs`（`wake_results_bypassing_gate`）
- 再利用: 世代の最初の抽出完了が使う `wake_results_bypassing_gate`、キーの導出 `SearchResult::icon_key`、専用プール `ICON_POOL`
- 制約: UI スレッドはシェルもファイルも待たない。アイコンのキーの導出は 1 つ。`load_texture` は results の `update()` だけ。応答しない共有では属性の読みも待たされうる（#1699 と同じ機序）
- 試作で分かった欠け: (1) 標準の絵の用意が済んでも描き直しが起きない（31.8 ms 空いた回が 1 つ）(2) 標準の絵がテクスチャになる前に「標準でよい」の知らせが届くと捨てられる (3) 全件に属性を読むので、ファイルでは無駄で、応答しない共有では待ちが二重になる (4) 用意のために別スレッドで COM を初期化している
