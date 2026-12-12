# 調査: 走査から除外するフォルダを設定できるようにする（issue #1632）

## issue の要約

- フォルダごと索引する根では、ランチャーから開かない中身（`.git` の下・`%TEMP%` の下・`WinSxS\Temp`・アプリのキャッシュ）が索引の大半を占めうる（issue のコメント 2026-12-12 の実測。開発機 1 台の値で、`Temp` の多くはテストの残骸と見られている）。
- 外し方には 2 つの形が要る（issue のコメント「照合の形への影響」）:
  - `Temp`・`WinSxS\Temp` は名前で選べないので、パスで外す
  - AppData の中のキャッシュは散らばっているので、フォルダ名のパターンで外す
- スタートメニュー（`AppData\Roaming\...\Start Menu`）は別の根として登録されている。全体で 1 つの除外が AppData を外しても、その根を消してはならない（issue のコメント「除外の範囲」）。
- 外したフォルダはフォルダ展開で見られるのがよい（issue の最初のコメント）。

## 会話で合意した骨格（2026-12-12）

- 照合は種別を前置した 2 形: `name:<glob>`（どの深さでもフォルダ名に当てる）と `path:<絶対パス>`（そのフォルダとその下）
- 除外の一覧は全体で 1 つ。ただし、登録された根そのものと、根より上（祖先）を指す `path:` は、その根には当てない（別の根の内側には及ばない）
- 「外す」は降りないこと。フォルダ自身の項目（`include_folders` の根で登録されるもの）は残す
- 候補はオープナーのプリセットと同じく、押したときに設定へ書く。暗黙の既定値は持たない（既存の利用者の索引は黙って縮まない）

## 関連するファイル・シンボル

- 走査: `snotra-core/src/indexer/scan.rs` の `scan_all` / `scan_all_with_threads` / `scan_directory` / `Item::Dir { folder, path }`。`Item::Dir` は登録（`folder`）と降下（`path`）を別に持つので、「項目は残し、降りない」が書ける
- 根の重なり: 同ファイルの `is_ancestor_or_same`（private）/ `roots_overlap_pair` / `root_roles`
- パスの正規化: `snotra-core/src/config/paths.rs` の `normalize_scan_path_key`（`pub(crate)`。trim・`/`→`\`・`to_lowercase`・末尾 `\` の除去〈ドライブ根は残す〉。NFC は含まない）
- NFC: `snotra-core/src/query.rs` の `compose_for_path_match`（`pub(crate)`）
- 設定: `snotra-core/src/config/paths.rs` の `PathsConfig { additional, scan }`。新しいキーは `paths.exclude` に置く
- 走査対象の同一性: `snotra-core/src/indexer/cache.rs` の `compute_config_hash(scan, show_hidden_system)`（`index.bin` の `config_hash`）と `scan_identity_hash`（`src-tauri/src/scan_log.rs` の進捗の分母の照合）
- `(scan, show_hidden_system)` の組を受け渡す関数: `cache.rs` の `scan_and_sort_timed` / `try_load_with_stats_in` / `load_or_scan_with_stats_in` / `load_cache_with_stats_in` / `load_cache_with_stats` / `load_or_scan_with_stats` / `load_cached_material` / `rebuild_and_save` 系（`show_hidden_system: bool` を引数に持つもの。数は `git grep -n "show_hidden_system: bool" snotra-core/src/indexer` が正本）と、`scan.rs` の 3 関数。呼び手は `src-tauri/src/indexing.rs`・`src-tauri/src/main.rs`・テスト
- 再構築の判定: `snotra-core/src/engine.rs` の `IndexInputs { scan, show_hidden_system, include_path_env, migemo_enabled }`（`PartialEq` の差分で再構築を決める）
- 環境変数の展開: `src-tauri/src/commands/launch.rs` の `expand_env`（`ExpandEnvironmentStringsW`）。core には `indexer/path_env.rs` の `read_user_path` の中に、レジストリの UTF-16 バッファへ当てる別の展開がある
- フォルダ展開: `snotra-core/src/folder.rs` の `read_dir_entries` はその場で `read_dir` する。索引に依らないので、除外したフォルダの中身も展開すれば見える（追加の実装は要らない）
- 設定 UI: `snotra-settings/src/tabs/index.rs`（スキャンパスの一覧とモーダル）、`tabs/opener.rs`（プリセットの節 `detect_opener_presets` / `is_preset_already_added`）、`app.rs` の `SECTION_TABLE`、`i18n.rs`
- 設定の検証: `snotra-core/src/config/validate.rs` の `Config::validate`（設定アプリの保存と import だけが呼ぶ。本体は呼ばない）
- 仕様: `SPEC.md` §3.1・§7.2・§7.5・§13.1

## 再利用できる既存のパターン

- プリセット: `opener.rs` の `OpenerPreset` / `detect_opener_presets` / `is_preset_already_added` と、`tabs/opener.rs` の「よく使うツール」の節
- 種別を前置した文字列: オープナーの `target`（`folder` / `ext:`）。`snotra-settings/CLAUDE.md`「opener のターゲットエンコーディング」
- 型を core のモジュールに置き、`config.rs` が re-export する形: `opener.rs`（`snotra-core/CLAUDE.md` のモジュール構成）
- 既定値のときにハッシュを変えない足し方: `compute_config_hash` のコメント（「入れる欄は、既定値のときにハッシュを変えない形で足す」）
- 空のときに TOML へ書かない: `#[serde(default, skip_serializing_if = "Vec::is_empty")]`（既存の golden / 凍結の `config.toml` を変えない）

## 技術的な制約

- `compute_config_hash` の入力を、除外が空のときにも変えると、全員の `index.bin` が一斉に無効になり、次の起動で全走査を払う
- `DefaultHasher` は固定キーで、値はプロセスをまたいで安定する（`scan_identity_hash` の doc）
- 設定アプリと本体は `config.toml` だけでつながる（`snotra-settings/CLAUDE.md`「アーキテクチャ」）。本体は `config_watcher` が `IndexInputs` の差分で再構築する
- core は UI の文字列を持たない（`snotra-core/CLAUDE.md`「開発ルール」）。プリセットの説明文は設定アプリの `i18n.rs` が持つ
- 配列要素の必須フィールドの欠落は不正な設定として扱う（`SPEC.md` §13.1）。不正な設定は `.bak` へ退避し、既定値で起動する
- `regex` / `glob` は直接の依存に無い（`Cargo.lock` に推移的に入っているだけ）。`name:` の照合は `*` と `?` だけの小さな照合で足りる
- 走査は rayon で子フォルダを並列に降りる。除外の判定は各ディレクトリの列挙の中で、共有の不変データ（コンパイル済みの除外）を読むだけにする

## 未解決の疑問

- 手書きで壊れた除外（未知の種別・空の値・`name:` に区切りを含む）を、読み込みでどう扱うか。案 A: 型で受けて不正な設定（`.bak` 退避）にする（§13.1 の配列要素の扱いに揃う）。案 B: 文字列で持ち、走査では無視し、設定アプリの検証だけが弾く
- `path:` の値の環境変数をいつ展開するか。案: 走査のたびに展開する（設定ファイルを別のユーザーへ持ち出しても効く）。`index.bin` の `config_hash` は展開前の文字列で取るので、`%TEMP%` の実体が変わっても再構築されない
- 除外の効果（何件外れるか）の事前表示と、索引の件数上位から候補を出す案を、この計画に含めるか

## 敵対的調査の所見と採否（`workspace/adversarial-1632.txt`）

### 壊せた主張

- **「`IndexInputs` に欄を足せば再構築が走る」は半分だけ正しい。** 採る。再構築は起動するが、設定変更だけでは `must_scan` が偽で、`src-tauri/src/indexing.rs` の `drain_index` は `indexer::load_cached_material(&i.scan, i.show_hidden_system)` で読み直しを試みる。読み直してよいかを決めるのは `index.bin` の `config_hash` の一致だけである（`indexing.rs` を読んで確かめた）。ゆえに除外は `compute_config_hash` に必ず入れ、`load_cached_material` へ渡す。`must_scan` の判定（`begin_index_drain`）は変えなくてよい。計画の未確定「走査か読み直しかの判定の所在」はこれで解消する
- **受け渡す関数の列挙に漏れがあった。** 採る。`cache.rs` の `load_cached_entries`（`#[doc(hidden)]`、呼び手は `search/tests/common.rs` と `tests/path_query_cost.rs`）、`indexing.rs` の `scan_identity_hash` の呼び、`src-tauri/src/icon.rs` の計測プローブ、`snotra-core/tests/` の統合テスト（`match_cost.rs`・`memory_footprint.rs`・`path_query_cost.rs`・`search_allocations.rs`）。数え方の正本は grep ではなく、`ScanTarget` へ型を替えたあとのコンパイラにする
- **`normalize_scan_path_key` は NFC を含まない。** 採る。オープナーは `opener.rs` の `lower_composed`（小文字化してから `compose_for_path_match`）を通す。除外の照合キーもこれに揃える
- **core に環境変数の展開関数が無い。** 採る（計画は既に `env_expand.rs` を新設する）
- **`path:C:` のような区切りの無い値は、根の祖先として黙って無効になる。** 採る。`%` を含まない `path:` の値は、parse で絶対パス（`X:\` か `\\` で始まる）かを確かめて弾く。`%` を含む値は展開後に確かめ、絶対パスでなければその走査では無視する
- **8.3 短縮名の `%TEMP%` は長い形のフォルダに一致しない。** 採る。今回の実機は長い形で反例は成立しないが、`%TEMP%` が短縮名になる機は実在する。`path:` の展開後に `GetLongPathNameW` で長い形へ直す（走査ごとに除外の数だけ呼ぶ。存在しなければ展開したまま使う）。ジャンクションや `\\?\` は別のパスとして扱う（解決しない）

### 壊せなかった主張

- フォルダ展開は索引に依らない（`src-tauri` の `spawn_folder_load` は `capture_folder_list_context` と `read_dir` だけを使う）。ただし展開も `show_hidden_system` に従うので、`.git` は設定が偽なら展開でも見えない（今と同じ）
- `Item::Dir` で「項目を残して降りない」は書ける。列挙は 1 スレッド、子の降下だけが並列で、出力の順序・`dirs`・重複排除の前提は壊れない。局所でない点は、除外を再帰の各段へ渡すこと（`scan_directory` を直接呼ぶテストが `scan/tests.rs` にある）と、根ごとの除外を `scan_all_with_threads` のループで作ること
- `compute_config_hash` の末尾に「空でなければ足す」形で入れれば、空のときの値は変わらない
- `regex` / `glob` は直接の依存に無い。`*` と `?` の照合の既存の実装も無い

### 採った注意

- 判定は約 131 万のディレクトリ（実機の `dirs`）で走る。除外がある根でも、名前の判定は ASCII の名前なら確保せずに比べる高速路を持つ。`path:` の判定は、子のフルパスを毎回正規化しない形（除外の親と等しいディレクトリの下でだけ名前を比べる）にする。除外が空なら何もしない
- 実 `index.bin` を読む corpus テスト（`load_cached_entries` を使うもの）は、実設定の除外も `ScanTarget` で渡す。渡さないと、利用者が除外を足した後にハッシュが合わず、理由つきでスキップされる
- issue の件数は `show_hidden_system = true` の機の値である（実設定も `true`）。偽の機では AppData は隠し属性で初めから外れる
