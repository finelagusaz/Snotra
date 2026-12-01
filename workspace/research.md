# 調査: issue #1570

## 要約

フォルダ展開ビューの列挙（`snotra-core/src/folder.rs` の `read_dir_entries`）が、ディレクトリを指すジャンクションとシンボリックリンクを非フォルダ（`is_folder = false`）にする。原因は `entry.metadata().is_dir()` で決めていることで、Rust std の Windows 実装では `DirEntry::metadata()` は列挙データ（FindFirstFile/FindNextFile）から作られリンクを辿らない。コメントは逆（辿る）を書いている。e946d7a2（#115）で `fs::metadata(path)`（辿る）から置き換えた退行で、#115 は挙動不変を意図していた。判定はバグ（`SPEC.md` は変えない）。

## 関連するファイル・シンボル

- `snotra-core/src/folder.rs` `read_dir_entries` — 修正対象（48〜62 行付近のコメントと `is_folder` の式）
- `snotra-core/src/folder.rs` `mod tests` — 検知器 2 本を足した（未コミット、Red を確認済み）:
  `read_dir_entries_treats_junction_to_dir_as_folder` / `read_dir_entries_follows_dir_symlinks`
- `src-tauri/src/egui_shell/launcher_controller/folder_nav.rs` — → は `sel.is_folder && !sel.is_error` のときだけ展開
- `src-tauri/src/egui_shell/launcher_controller/activation.rs` — Enter / Shift+Enter が `resolve_tools(&path, is_folder)` に `is_folder` を渡す
- `src-tauri/src/egui_shell/results_view.rs` — `result.is_folder` で色を変える
- `snotra-core/src/folder.rs` `folder_entry_cmp` / `build_sort_keys` — フォルダ優先の並び・展開回数

## 再利用できるパターン

- `snotra-core/src/indexer/path_env.rs` `enumerate_path_candidates`（PR #1569、未マージ）: `file_type().is_symlink()` のときだけ `path.is_dir()`、それ以外は `file_type().is_dir()`
- ジャンクションを作るテスト: #1569 の `path_env/tests.rs` `scan_path_dirs_skips_junctions_to_directories`（`cmd /C mklink /J`、CI では作れなければ落とす）

## 技術的な制約

- std の `FileType::is_symlink()` はリパースタグが name surrogate（シンボリックリンク・マウントポイント＝ジャンクション）のとき真。`is_dir()` は `!is_symlink() && directory 属性`
- `is_hidden_or_system` はリンク自身の属性を見る（変えない）
- `metadata()` が取れないときの `path.is_dir()` フォールバックは残す
- main に無い `PERFORMANCE.md` の節（#1569 の節）をコメントから指さない

## 同じパターンの別箇所

- `snotra-core/src/indexer/scan.rs` の走査も `meta.is_dir()`。索引は再帰するので辿ると循環・重複がありうる。意図の記述は無い。この issue では直さない（issue 本文に別件として記録）

## 敵対的調査（3b）の所見と採否

全文は `workspace/adversarial-1570.txt`。

- 壊せた: `is_folder` の消費者の列挙漏れ — `activation.rs` の Shift+Enter が `enter_tool(path, is_folder, tools)` で `target_is_folder` を保存する。**採る**（計画の下流の一覧へ足す）
- 壊せなかった: std の `DirEntry::metadata()` が辿らないこと（1.100.1 の std ソースと Red 2 本）、#115 以前は辿っていたこと、`SPEC.md` にリンクの記述が無いこと、修正形の分類（壊れたリンク・ファイルへのリンク・AppExecLink は非フォルダのまま）
- ⚠️ hidden/system の判定も #115 でリンク先の属性からリンク自身の属性へ変わった — **採らない（この issue の範囲外）**。Explorer もリンク自身の属性で隠すので現行の挙動に不都合は見えず、`is_folder` の退行とは別の判断になる
- ⚠️ `metadata()` の失敗時フォールバックは Windows では到達しない（find data から作るだけで常に `Ok`）— **採る（事実として）**。フォールバックは非 Windows のビルドと std の将来の変更への備えとして残し、コメントは書かない（式の形で読める）
- ⚠️ アクセス拒否のジャンクションが展開可能になり、列挙失敗のエラー行になる — 採る。`SPEC.md` §6.6 の想定内として計画の異常系に既に書いた
- ⚠️ リンクごとに stat が 1 回走る（死んだ UNC 先で遅延しうる）— 採るが対処しない。列挙は engine ロック外の worker で走り UI を止めない。#115 以前は全エントリで stat していた
- ⚠️ symlink 側の検知器は CI で作れなくても黙って抜ける — 採らない。ジャンクション側が CI で落ちる形の検知器を持ち、修正の分岐（`is_symlink()`）はジャンクションでも通る。シンボリックリンクは CI ランナーで特権の有無が環境依存

## 未解決の疑問

- 画面での確認（dev ビルドでジャンクションを → で展開できるか）は実装後に行う
