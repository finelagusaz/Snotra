# 計画レビュー（#1632 除外）: 走査・再構築と、設定ファイル・設定画面

対象: workspace/plan.md。観点は (1) 走査と再構築の正しさ、(2) 設定ファイルと設定画面。人間の裁定（種別付き照合・全体で 1 つ・根そのものと祖先には当てない・押して足す・フォルダ自身は残す）は争点にせず、守られているかだけを見た。

## 要対処

### R1. `path:` の照合は、走査のたびに「いまのディレクトリのキー」を作る形にしない。親からの状態を持ち回る形にする（観点 1-d）
- 計画の「走査」節は、`paths` を持つ根では「いま列挙しているディレクトリの照合キーを作り、除外の親と等しいときだけ子の名前を比べる」と書く。
- `scan_directory` は実機で約 131 万ディレクトリに対し 1 回ずつ呼ばれる（`snotra-core/src/indexer/scan.rs:223`）。C:\ のような大きな根に `path:%TEMP%` を 1 つ足すだけで、その根の全ディレクトリで `String` の確保 + `to_lowercase` + NFC 判定が走る。
- 「子のフルパスを毎回正規化しない」と書いてあるが、親のキーを毎回作るのは同じ費用である。除外が空の根では何もしない、という不変条件は守れる一方、現実の利用（根は C:\ で、除外は 1 つ以上）では常にこの費用を払う。
- 代案: 除外パスを根からの相対成分に割り、小さな木（`成分の照合キー -> 子の節`、終端なら降りない）にする。`scan_directory` に `Option<&節>` を渡す。節が `None` のディレクトリでは何もしない（確保も照合もしない）。子フォルダの名前は、節が `Some` のときだけキーにして引く。
  - 費用は「除外パスの上を歩くディレクトリだけ」になる。親のキーを組み立てなくてよいので、末尾 `\` の扱い・祖先判定の境界（`is_ancestor_or_same` の 2 分岐）も木の構築 1 か所に閉じる。
- 実測が要る。計画の実機確認（件数と所要の前後）に「除外が空 / `name:` だけ / `path:` あり」の 3 通りを入れる。

### R2. 根の側のキーが `path:` 側と同じ規則を通らない（観点 1-c, 2）
- 計画は「`paths` は根の照合キーに対して根より深いものだけを残す」と書く。根のキーの出所は `root_roles` と同じ `normalize_scan_path_key`（`snotra-core/src/config/paths.rs:46`）のはずだが、これは NFC も 8.3 展開もしない（小文字化・`/`→`\`・末尾 `\` の除去だけ）。
- 一方の `path:` は `expand_env` → `long_path` → `lower_composed`（NFC あり）を通る。両者が別の規則で作ったキーを `is_ancestor_or_same` で比べると、次の根で、根より深い除外が黙って捨てられる。
  - 根が 8.3 短縮名で登録されている（`C:\PROGRA~1\...`・`C:\Users\EOH~1\...`）。除外側だけ長い形になる。
  - 根が NFD（Mac 由来の名前など）の文字を含む。
  - 根に `%VAR%` が書かれている。`scan_directory` は `Path::new(&sp.path)` をそのまま開く（`scan.rs:190`）ので、展開されない根は元々動かないが、除外側だけ展開される。
- 走査中に実際に出会うディレクトリの綴りは「根の文字列 + `read_dir` の名前」で決まる。根が短縮名のままなら、長い形の `path:` は走査中のどの親にも一致しない。
- 対処: 根のキーも `path:` と同じ関数列（`long_path` → 正規化 → `lower_composed`）で作る。ただし走査に渡す根のパスは変えない。R1 の木にするなら、根を成分に割る側も同じ関数列にする。
- テスト: 根を NFD / 短縮名で登録して `path:` を当てる 1 本。短縮名は環境依存なので `#[cfg(windows)]` + 取れなければスキップ。

### R3. 手書きの不正な除外 1 件で、設定全体が既定値へ戻る。将来 `parse` を厳しくしても同じ事故になる（観点 2。計画の未解決の裁定と重なるが、帰結を明記する）
- `Deserialize` が失敗すると `toml::from_str::<Self>` が失敗し、`load_from_dir_reporting`（`snotra-core/src/config/io.rs:64-83`）が `RecoveredFromCorrupt` を返す。`config.toml` は `.bak` へ退避（移動）され、ホットキー・外観・開き方・スキャン対象を含む全設定が既定値になる。
- 計画の受け入れ条件 8 は「配列要素の必須フィールドの欠落と同じ扱い」と書くが、SPEC §13.1 の根拠は「要素そのものが利用者の記述で、既定値が存在しない」である。除外の文字列は要素の中の値であり、1 件を捨てて残りを生かす選択肢がある。同じ扱いに揃える根拠として弱い。
- 前方互換の穴がある。計画の永続化判定は「旧い版は未知のキーを無視する」ことを理由に旧版との互換を認めている。しかし未知の「種別」は無視されず、旧版では設定全体の破損になる。
  - 将来 `regex:` などの種別を足した版で書いた `config.toml` を、旧版が読むと全設定を失う。`parse` の規則を後で 1 つ厳しくしただけでも、既存の利用者の設定が一斉に飛ぶ。
- 推す案（いずれか）:
  - (a) `Deserialize` は文字列を受けるだけにして、不正な要素は読み込み時に捨てる。捨てた件数を `stderr` に出す。不正の判定は保存側（設定画面のモーダルと `Config::validate`）に置く。
  - (b) 裁定のとおり厳格にするなら、`parse` の規則を「いま書いたものから厳しくしない」と `exclude.rs` の `//!` に明記する。旧版が読めない形式を後で足すときは、別キー（`exclude2` など）にする。
- どちらにせよ、計画の「永続化の判定」の節に「未知の種別は旧版で設定全体の破損になる」を書く。現状の文は「キーの追加だけ」としか言っておらず、過小である。

### R4. `lower_composed` を `pub(crate)` にして `exclude.rs → opener.rs` を作ると、`config/paths.rs → exclude.rs → opener.rs → config/paths.rs` の輪になる（観点 2）
- 計画は「`snotra-core/CLAUDE.md` の逆向きは 1 本だけ、は `config → opener` の向きの話で当たらない」と書くが、`PathsConfig` が `ExcludeRule` を持つので `config → exclude` の辺ができ、`exclude → opener`、`opener → config/paths`（`normalize_scan_path_key`）と閉じる。同 CLAUDE.md の規則（依存方向は `config.rs → opener.rs`）は、この経路で事実上破られる。
- 解決は易しい。NFC の本体は `query.rs` の `compose_for_path_match` にある（`query.rs:108`）。`lower_composed` はその 3 行のラッパー（`opener.rs:149`）なので、`query.rs` へ `pub(crate) fn lower_composed` として移し、`opener.rs` と `exclude.rs` の両方が使う。
- `name:` と `path:` の両側が必ず同じ 1 関数を通ることが整合の根拠になる。`normalize_entry_key_into`（文字単位の `char::to_lowercase`）と `str::to_lowercase`（語末のシグマの規則あり）は別物である。走査中のディレクトリの名前をキーにする側は、`lower_composed` を通し、`normalize_entry_key` を流用しない。

## 軽微

### M1. 除外の文字列の写しで `config_hash` を取るが、展開後の値の変化は拾えない
- `%TEMP%` が指す先が変わった・`GetLongPathNameW` の結果が変わった（フォルダを後から作った・短縮名が割り当てられた）とき、`config_hash` は同じで `index.bin` は読み直される。除外は次の走査まで反映されず、保存済みの索引は古い除外のままである。
- 計画は「表記を変えただけでも走査をやり直す」利点を取っているので、この残余は受け入れてよい。「除外の文字列が同じなら索引は有効」の但し書きを `compute_config_hash` の doc に 1 行書く。

### M2. `compute_config_hash` の足し方
- 現行は `ScanPath` を分解して読み、欄を足すとコンパイルで止まる形（`cache.rs:250`）。`ScanTarget` も同様に分解して読む形で受ける。そうしないと次の欄の入れ忘れが黙る。
- 空でないときだけ足す条件は `if !exclude.is_empty()` を明示する。`Vec<ExcludeRule>` の `Hash` を無条件で呼ぶと長さの接頭辞が入り、空の既存利用者の `index.bin` が全員無効になる。空の既存の凍結テストで押さえる、という計画で足りる。
- 順序: `show_hidden_system` の後に足すと、空のときの列と一致する。

### M3. 呼び手の網羅（観点 1-e）
- 計画が挙げたもの以外にも `show_hidden_system: bool` と `scan` の組を受ける関数がある。`rg "show_hidden_system: bool" snotra-core/src/indexer` の `cache.rs` 8 か所（`scan_and_sort_timed`:425、`try_load_with_stats_in`、`load_or_scan_with_stats_in`、`load_cache_with_stats_in`、`load_cache_with_stats`、`load_or_scan_with_stats`、`load_cached_material`:804、`rebuild_and_save`:828、`load_cached_entries`:328、`scan_identity_hash`:280）と `scan.rs` 3 か所。計画の「LSP とコンパイラで数える」で拾える範囲だが、`path_env.rs` の `show_hidden_system: bool` 引数（`enumerate_path_env`・`scan_path_env`、`indexer.rs:110`）と `folder.rs` の `show_hidden_system` は `scan` と組ではないので、`ScanTarget` へ置き換えない。取り違えを防ぐため、計画に「`ScanTarget` へ置き換える対象は『走査対象の組』だけで、PATH 列挙と `folder.rs` は対象外」と書く。
- `src-tauri/src/indexing.rs` の `drain_index` にはソーステキスト検査が 3 本ある（`drain_index_appends_start_before_the_scan`・`drain_index_invalidates_the_icon_cache_before_the_scan`・`drain_index_loads_the_cache_only_through_the_scan_check`）。綴りは `load_cached_material(`・`indexer::rebuild_and_save(`・`scan_log::begin_in(`・`material_without_scan(&drain,` を「ちょうど 1 回」で数え、本体に `"` を禁じる。
  - `inputs.scan_target()` を呼ぶ形でも、この綴りを変えず、`"` を入れなければ通る。逆に `scan_identity_hash(` の呼び出しを別関数へ括り出すと、検査は気づかないまま緑のままになりうる（綴りの数ではなく `begin_in` との順序だけを見る）。
  - 計画はこの 3 本に触れていない。`drain_index` を触る手順に「3 本が緑のままであること」を入れる。
- 実 `index.bin` を読み書きするテスト（`snotra-core/tests/match_cost.rs:173`・`memory_footprint.rs:277,505`・`path_query_cost.rs:134,184,320,437,568`・`search_allocations.rs:508`）は、除外を渡し忘れると、開発機の実設定に除外があるとき hash が合わず全走査が起き、除外なしの内容で実 `index.bin` を上書きする（本体は次の起動で再走査する）。
  - 計画は「実設定の除外を渡す」と書くが、渡し忘れを型で防げない。`ScanTarget::from_config(&Config)` のような入口を 1 つ置き、テストと本体はその入口を使う（`IndexInputs::scan_target()` も内部でこれを使う）。手組みの `ScanTarget { exclude: &[] }` はテスト専用に限る。
- 計画のテスト `load_cached_material_in` は `config_hash: u64` を取る（`cache.rs:810`）。`ScanTarget` を渡すものではない。検知器の書き方は「除外だけが違う 2 つの `ScanTarget` から `compute_config_hash` の値が異なること + 一方の値で保存した `index.bin` を、他方の値で `load_cached_material_in` が `None` にすること」へ直す。

### M4. 再構築経路の確認結果（観点 1-a, 1-b）
- 除外だけを変えて保存した場合: `config_watcher.rs:102` の `IndexInputs` 差分 → `begin_index_drain` は `must_scan` が偽 → `drain_index` の `load_cached_material` が `config_hash` の不一致で `None` → 走査。古い `index.bin` が使われる経路は、`compute_config_hash` を通る 5 か所（`cache.rs:281,331,529,806,842`）にすべて除外が入る限り、見当たらない。起動時（`main.rs:261` の `load_cache_with_stats`）も同じ。
- 除外が空: `Vec` が空なら `index.bin` の `config_hash` は不変。`config_watcher` の `IndexInputs` 差分も出ない。`PartialEq` に `exclude` が加わるが、`Vec::new()` 同士は等しい。
- 除外が空の `config.toml` の往復: `toml` 1.2.3 で `[[paths.scan]]` の後ろの配列値フィールドが、並び替えられて正しく書かれ・読めることを、使い捨ての crate で実測した（出力は `[paths] exclude = [...]` が `[[paths.scan]]` の前に出る。往復も通る。`skip_serializing_if = "Vec::is_empty"` で空のとき書かれない）。計画の往復テストはこの前提のまま足りる。
- 登録した根・スタートメニューの根が消える経路（観点 1-c）: `path:` が根と同じ・祖先を指すと根の走査には当てない、という計画の規則で守られる。ただし R2 の綴りのずれがあると、守る側の判定（根の祖先かどうか）も外れ、逆に根の中身へ当たるのではなく「当たるべき除外が無視される」方向に倒れる。消える方向には倒れない。`name:` が根の名前に当たらない規則は、根のループが根の直下の名前だけを見るので成り立つ。
- 入れ子の根: 外側の根が除外した入れ子の内側の根は、内側の根の走査で入る。重複排除の `root_roles` は根の文字列だけで決まるので、除外の影響を受けない。変更なしで正しい。

### M5. 性能の補足（観点 1-d）
- `name:` の判定は、リテラルだけの名前を `HashSet` に、`*`/`?` を含むものだけを別の列にする。リテラルの名前を毎回線形に比べるより、候補のプリセット 11 件で既に差が出る。ASCII の名前は確保せずに引く、という計画の方針はそのままでよい。
- 除外したフォルダは `Item::Dir` として並列の `par_iter` に載せない（`path` を `Option` にするか、`Item` に「降りない」変種を足す）。載せると、`read_dir` を呼ばなくても rayon のタスクを 1 つずつ作る。
- `dirs` を加算しない（計画のとおり）と、進捗の分母の記録（`scan-log.jsonl`）と整合する。`scan_identity_hash` は `compute_config_hash` と同じなので、除外を変えると分母は出ない（表示がフォルダ数だけになる。無害）。この副作用を `scan_identity_hash` の doc に書く。

### M6. 受け入れ条件とテストの対応漏れ
- 条件 3: 「`C:\Temp` は `C:\Temp2` に当たらない」「末尾 `\` の有無」「大文字小文字」のテストが、`scan.rs` の項目の列挙（「`name:` / `path:` / …」）に名指しされていない。足す。
- 条件 9（モーダルの不正値で保存できず理由が出る）: kittest 1 本は候補ボタンだけを見る。モーダルの Save が不正値で閉じないことは、UI の配線でしか確かめられない（設定側の `snotra-settings/CLAUDE.md` の kittest の方針に合う）。検証手段を計画に 1 行書く（kittest 追加か、視覚スモークか）。
- 条件 10: 一部だけ登録済みの候補（`name:Cache` だけ登録済み）を押したとき、未登録の分だけを足し、重複を足さないことを書く（計画は「すべて登録済みなら無効」とだけ書く）。モーダルの手入力でも、`match_key` が同じ除外を重複して足さない。足すと `config_hash` が変わるだけで挙動は同じなので害は小さいが、一覧が散らかる。
- 条件 11（フォルダ展開は除外の影響を受けない）: 実装は要らないが、検知する手段が無い。`folder.rs::read_dir_entries` が `ScanTarget` / 除外を受けない型であること自体がその保証になる。計画に「型で保証。テストは置かない」と書く。
- 条件 5 の「`path:` が根と同じ」: ドライブ根（`path:C:\`）を除外しても、どの根にも当たらず黙って無効になる。設定画面は何も言わない。モーダルの説明文に「根として登録したフォルダとその上は、除外の対象外」と 1 行書く。
- `ExcludeRuleError` の `Display` は `serde::de::Error::custom` へ渡るため、core が文言を持つことになる。`snotra-core/CLAUDE.md`「開発ルール」（UI 表示文字列を持たない）に触れる。設定の読み込みの失敗はログと通知に出るだけなので許容してよいが、`//!` に「この `Display` は読み込みのログ専用で、UI は `i18n.rs` が別に組む」と書く。

### M7. 設定画面の補足
- `SECTION_TABLE`（`app.rs:129`）の `Index` 行は `d.paths != s.paths` なので、`PathsConfig::exclude` は自動で拾う。`field_mutations()` の `paths` は `scan` を変える 1 本だけで足りる（`exclude` の変更を見る必要はない）。変更は要らない。
- 保存フロー（`normalize_scan_paths` → `validate`）に除外は参加しない。`ExcludeRule` は不正な値を持てない型なので `validate` に足すものは無い。`import`（`from_toml_str`）は不正な除外の入った TOML を、全体の読み込みエラーとして中止する（R3 と同じ根）。

## 未検証

- ⚠️ `GetLongPathNameW` はネットワークパス（UNC）の除外で、到達できないサーバーへの問い合わせで数秒ブロックしうる。根ごとに走査のたびに呼ぶ計画なので、到達不能な `path:\\server\...` が 1 件あると、走査の開始が遅れうる。再現はしていない。`path:` の値が UNC のときは `long_path` を呼ばない・または根の外で 1 回だけ解決する、という案がある。
- ⚠️ `\\?\` 接頭辞の `path:` の値（`PathNotAbsolute` の判定は通る）は、走査側の綴り（接頭辞なし）と一致しないため、黙って効かない。確かめていない。parse で弾くか、接頭辞を落とす。
- ⚠️ `name:*` / `name:**` は、すべてのフォルダに当たる。parse は受理する。意図的な使い方（根の直下のファイルだけを索引する）として有効なので禁止しなくてよいが、モーダルの説明に書くかどうか。
- ⚠️ `name:` のグロブで `?` が NFC 後の 1 スカラー値に当たる計画は、`İ`（小文字化で 2 スカラーになる）のような字で、利用者の予想とずれる。実害は無いと見るが、`name_glob_matches` のテストに 1 件入れるとよい。
- 設定画面の `i18n.rs` の言語ごとの網羅（`TrKey` の追加が全言語に入るか）の検査があるかは確かめていない。`TrKey` を足す変更なので、既存の網羅テストの有無を実装時に見る。
- `config/io/tests.rs` の `GOLDEN_CONFIG_TOML` と `FROZEN_CONFIG_TOMLS` が「手を入れずに通る」ことは、除外が空ならキーが出ない設計から導けるが、実際には走らせていない。
- 実機（約 131 万ディレクトリ）の所要への影響は、計画どおり実測するまで判断できない。R1 の費用は私の見積もり（ディレクトリ 1 つあたり確保 + 小文字化）で、測っていない。

## 使い捨ての検証
- `toml` 1.x での `[paths]`（`scan` は `[[paths.scan]]`、`exclude` は文字列配列、空のとき省略）の書き出しと再読込: 使い捨ての crate（scratchpad の `tt`）で通ることを確認した。リポジトリの作業ツリーには何も書いていない。
