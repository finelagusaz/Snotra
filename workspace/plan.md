# 計画: #1638 派生の列を列ファイルから導き直す費用を、全走査と並べて測る

## 目的

照合の規則を直すたびに全員が全走査を払う構造（v8・v9・v10・v12）について、現行版の列ファイルから派生の列を導き直す費用を、全走査と同じ条件で測る。導き直しを塞ぐ規則（`snotra-core/CLAUDE.md`「indexer.rs の索引更新の契機」の「ツリーを直に読む版の分岐で、ツリーから作り直して昇格させない」）が、列ファイルでも成り立つかを数字で決める。**製品の挙動は変えない**（計測の足場と記録だけ）。

## 受け入れ条件

- 導き直し 2 方式（S: 逐次組み直し、M: 全件実体化）と全走査（F）の時間とピーク commit が、同じ機体・同じ走査対象・同じ migemo 設定で、`PERFORMANCE.md` の末尾の新しい H2 に並べてある。migemo の有効・無効の両方を測ってある。出所（日付・機体名・件数・版・基準コミット・標本数・ファイルキャッシュの状態）を添える
- S と M が導き直した列が、同じビルドで書いた現行版の列ファイルの列と全件で一致したかが記録してある（不一致なら件数と最初の数件の添字）
- 下の「判定基準」を当てた結論と理由が記録してあり、同じ内容を #1638 にコメントしてある。記録には、今回の S が「次に v12 → v13 と上げる場面」の代理であること（実機に多い v10 は postcard の木で、列ファイルではない）を書く
- 記録に、S が「ツリー専用の導出を書き起こさない」に触れるかの判断が書いてある（フルパスは `raw_path_into`、1 件の導出は `derive_entry_collapsed` で、どちらも既存の 1 つを通るか）
- 計測の足場の `//!` に、撤去条件と撤去対象が書いてある
- 製品ビルドの `windows` の feature が変わっていない（`cargo tree -e features -i windows` の前後で同じ）

## 判定基準（測る前に宣言する）

migemo の有効・無効のそれぞれで、次の 3 つがすべて立てば「導き直しを採るべき」とし、どちらかで 1 つでも落ちれば「採らない」と結論する。

1. S の列が、列ファイルの列と全件で一致する（規則が 1 つのまま導き直せることの実測）
2. S の時間（読み込みを含む）が、F の時間（走査・整列・導出・組み立て）の 1/10 以下
3. S のピーク commit の増分が、F のピーク commit の増分以下

M は判定に使わない。規則が戒めた「全件の複製」の額を、S との差として記録するために測る。

## 変更するファイル

- `snotra-core/src/indexer/cache/tests/rederive_cost.rs`（新設）: `#[ignore]` の計測（準備・S・M・F を migemo の有無で）と、プロセスの commit を読む補助、`ColumnsRef` に `TreeNodes` を実装する薄い器。`//!` に責務・走らせ方・撤去条件と撤去対象
- `snotra-core/src/indexer/cache/tests.rs`: `#[cfg(windows)] mod rederive_cost;` を足す
- `snotra-core/Cargo.toml`: `[target.'cfg(windows)'.dev-dependencies]` に `windows`（`Win32_System_ProcessStatus`・`Win32_System_Threading`）
- `snotra-core/CLAUDE.md`: 「モジュール構成」の `indexer` 行に `indexer/cache/tests/rederive_cost.rs` を足す
- `docs/build-commands.md`: `#[ignore]` 計測のコマンド群に、1 本ずつ別プロセスで走らせる形の行を足す
- `PERFORMANCE.md`: 末尾に新しい H2「列ファイルから派生の列を導き直す費用（#1638）」

## 設計

### 入力と置き場所

- 実 config を読むだけで（`Config::load` は書かない入口を使う。`search/tests/common.rs` の `read_real_config_read_only` に当たるもの）、`scan` と `show_hidden_system` を得る。`migemo_enabled` は実 config ではなく、テストごとに有効・無効を固定する
- 一時ディレクトリ（`std::env::temp_dir()` の下、migemo の有無で 2 つ。名前に #1638 と migemo を含める）に現行版の列ファイルを置く。**実 `%APPDATA%\Snotra\index.bin` は読みも書きもしない**
- 準備のテストが、走査して `save_cache_sorted_in(dir, entries, compute_config_hash(..), ..)` で書く。S・M はそこを `load_cached_material_in(dir, hash)` で読む。ファイルが無い・版が違うときは、理由を出してスキップする

### F: 全走査（準備を兼ねる）

- 1 回目は空走させ、ファイルキャッシュを温める（時間は出すが表には使わない）
- 区間: `scan_and_sort_timed`（走査・整列）→ `derive_columns` → `SearchEngine::new_with_cached_masks(tree, masks, migemo)`（組み立てと、migemo 有効なら kana）。各区間の時間と、区間の終わりのピーク commit の増分を出す
- 測り終えてから（ピークを読んだ後で）、同じ走査結果で準備（`save_cache_sorted_in`）をする。書き出しと検証は S・M・F に共通なので、どれの区間にも入れない

### 読み込み（S・M 共通）

- `load_cached_material_in` → `SearchEngine::from_material(material, false)`。PATH はマージしない。区間として時間と commit の増分を出す（F は払わないので、別に見えるようにする）

### S: 逐次組み直し

- `columns_ref()` から借りた `entries`・`names`・`table` に、足場の中で `TreeNodes` を実装した器をかぶせ、`raw_path_into` で 1 件ずつフルパスを組む。名前・フルパス・`is_folder` から一時の `AppEntry` を作り、`derive_entry_collapsed` に渡す。結果は `derive_columns` と同じ型の列（`LowerNameColumn` / `LowerFileColumn` / マスク 2 本）へ積む
- migemo 有効のテストでは、続けて `set_kana(true)` を当てて kana を建てる（製品が列ファイルの kana を補う経路）
- 逐次で測る（F の `derive_columns` も逐次なので、条件を揃える）

### M: 全件実体化

- 全件の `AppEntry` を同じ器と `raw_path_into` で作って `Vec` に集め、`derive_columns` に渡す（`IndexTree::build` を含む）。migemo 有効のテストでは、S と同じく `set_kana(true)` を当てる

### 検算（S・M）

- 件数が一致することを確かめてから、導き直したマスク 2 本と派生文字列 2 本を、読み込んだ索引の列（`columns_ref()`）と全件で比べる。migemo 有効のテストでは、kana 2 列を、migemo 有効で書いたファイルの kana 列と比べる。不一致の件数と最初の数件の添字を出す

### 出力

- 1 行ずつ、方式・migemo・件数・区間ごとの時間（ms）・`PrivateUsage` の増分・`PeakPagefileUsage` の増分（MiB）を出す。生の出力（実パスを含みうる）はコミットしない。`PERFORMANCE.md` には派生の表だけを書く

## 実装の順序

1. 補助（commit を読む）と `TreeNodes` の器を書き、合成のエントリを一時ディレクトリに保存して、S と M の検算が全件一致することを確かめる（足場が正しく導き直せるかの確認。**実装時に変更**: `KANA_CHUNK` は `search::build` の pub(super) で `indexer` から見えず、この検算は塊の併合を確かめるものでもないので、跨ぐ件数にはしない。塊の併合は `kana_column_survives_chunked_parallel_merge` が守る）
2. 実データの準備と F を書く
3. この機体で、F（migemo 有無）→ S・M（migemo 有無）を 1 本ずつ別プロセスで、各 3 回以上走らせる
4. 記録と判定、#1638 へのコメント

## 不変条件と異常系

- 実 `%APPDATA%\Snotra` の `index.bin` に触れない。書く経路（`rebuild_and_save`・`load_or_scan_with_stats`・`LegacyUpgrade::Write`）を呼ばない。`SNOTRA_CONFIG_DIR` を使わない（dir を注入する入口だけを使う）
- 1 プロセスで複数の方式を走らせると、`PeakPagefileUsage` が前の方式のピークを持ち越す。`//!` と `docs/build-commands.md` の行は、`--exact` で 1 本ずつ走らせる形にする
- 計測のテストは CI で走らない（`#[ignore]`）。`cfg(windows)` の外ではモジュールごとコンパイルしない
- 一時ディレクトリは計測の後も残す（S・M が読む）。`//!` に場所と消し方を書く

## テスト方針と検証コマンド

- 足場の正しさ: 実装の順序 1 の合成データで、検算が全件一致する。1 件の導出をずらす変異（委譲先が行う）で、検算が不一致を出すことを確かめる
- 製品ビルドの依存が変わらない: `cargo tree -p snotra -e features -i windows` を変更の前後で比べる
- 変更後の検証: `docs/build-commands.md`「変更後の検証チェックリスト」から当てはまるもの（`cargo build -p snotra-core --all-targets`、`cargo test -p snotra-core`、clippy、`cargo doc`、`npm run governance:check`）

## SPEC.md・関連文書の更新

- `SPEC.md`: 変えない（製品の挙動を変えない）
- `snotra-core/CLAUDE.md`: モジュール構成に 1 ファイル足すだけ。規則「ツリーから作り直して昇格させない」は、この issue では変えない（採ると結論した場合も、書き換えは後続の issue）
- `PERFORMANCE.md`・`docs/build-commands.md`: 上のとおり

## 作業項目

### フェーズ 1: 足場

- [x] 変更前の `cargo tree -p snotra -e features -i windows` を控える
- [x] `snotra-core/Cargo.toml` の dev-dependencies に `windows` の feature を足す
- [x] `rederive_cost.rs` を新設し、`//!`（責務・走らせ方・一時ディレクトリの場所・撤去条件と撤去対象）を書く
- [x] 補助（`PrivateUsage` / `PeakPagefileUsage` を読む）と `TreeNodes` の器を書く
- [x] S・M と検算を書き、合成データで全件一致を確かめる
- [x] 準備と F を書く
- [x] `indexer/cache/tests.rs` に `mod` を足し、`snotra-core/CLAUDE.md` のモジュール構成と `docs/build-commands.md` に足す

### フェーズ 2: 計測と記録

- [x] この機体で F（migemo 有無）を走らせ、続けて S・M（migemo 有無）を 1 本ずつ別プロセスで、各 3 回以上走らせる
- [x] `PERFORMANCE.md` の末尾に H2 を足し、出所・表・検算・判定基準を当てた結論・代理であることを書く
- [x] 同じ結論を #1638 にコメントする
- [x] 変更後の検証を走らせ、`cargo tree` の前後を比べる

- 計測の記録: 2026-12-10 GPDWINMini / 386,118 件 / 3 基準すべて成立（S の時間は F の 1/19〜1/40、ピーク約 14 / 62 MiB 対 F 約 151〜154 MiB、検算は全件一致）。#1638 へコメント済み。実 index.bin（v10・mtime 11-18）は不変。cargo tree -p snotra -e features -i windows は前後で同一
- **実装時に変更（F の手順）**: 「空走で温め、測った後に同じ走査で準備する」に代えて、準備を別テスト（`prepare_real_column_files`）にした。準備の走査が直前の空走を兼ねる。F の区間に準備の保存が混ざらない
- ラウンド 1: アンカー fea40303 / verify:tree green（A・E・F）/ 委譲の指摘 Low 9 件（挙動を変える 6 件を直した: L1 フルパスと原文の比較を足し記録の文言を合わせた・L2 ピークの括弧書き・L3 撤去時に PERFORMANCE.md の現在形の文を直すと //! に追記・L5 config の解析失敗の理由を出す・L7 kana のピークの内訳・L8 約 13 → 約 14。L4 後続 issue 未起票は PR 本文と最後の報告で利用者へ。L6・L9 は挙動を変えないので捨てた）/ 変異 12 本すべて assert で赤・生き残り 0 / 実地: build-commands の行が 1 本だけ選ぶことを確かめた / cargo tree は前後同一に加え、enabler の帰属が dev-dependencies だけで、`-e features,no-dev` では 0 行（委譲の確認）
- ラウンド 2: アンカー c3ce9756 / verify:tree green（A・E・F）/ 前回の L1・L2・L3・L5・L7・L8 は委譲が同じ方法で測り直して解消（L1 は M1b が新しい assert で赤）/ 新規 Low ⚠️ 1 件（R2-1: フルパスの検算が S の確保の使い回しを見ていない。製品の raw_path_into から buf.clear() を外す変異 M6 が生き残った）を直した: 検算を S と同じ使い回しで組む / 参考 1 件（取り直しの 1 標本が表の範囲を少し外れる。判定は動かない）は捨てた / 実地: measure_streaming_migemo_on を --exact で 1 本選び全件一致、実 index.bin の sha256 不変
- ラウンド 3: アンカー 09ad29ff / verify:tree green（A・E・F・warnings なし）/ 指摘 0 件 / 変異 M6・M1b とも assert で赤・生き残り 0 / 実地: 該当なし（この回の差分はテストの組み方だけで、手順・コマンドを変えない）/ 軸の違うレビュー: 条件不成立（委譲の所見を独自の裁定で退けていない。L4・L6・L9・R2-2 は挙動を変えない、または外向きの操作なので利用者へ回した。安全機構の追加も規範の反転もない。CLAUDE.md の規則は書き換えず、結論は別 issue へ送る）

## 未確定（実装前に潰す）

- [x] 足場の置き場所 — `indexer/cache/tests/` に置く。`scan_and_sort_timed`・`save_cache_sorted_in`・`load_cached_material_in` が `indexer::cache` の private で、子のテストからだけ呼べる。ほかに要る `derive_entry_collapsed`・`derive_columns`・`raw_path_into`・`TreeNodes`・`columns_ref`・`set_kana`・`new_with_cached_masks` は pub(crate) で、可視性を広げずに済む（grep で確かめた）
- [x] 撤去条件 — 「派生の列の導き直しを製品に入れる PR、または入れないと決めて記録する PR（ADR か後続 issue のクローズの PR）で、この足場の数字が `PERFORMANCE.md` にあることを確かめてから消す」と `//!` に書く。どちらも撤去より前に起きる事象である
- [x] 読むメモリの値 — commit（`PrivateUsage` / `PeakPagefileUsage`）。`PERFORMANCE.md` の常駐の比較が PrivComm で書かれているため（敵対的調査 F6）
- [x] （裁定）計測の運用点 — 問い: 「この機体（GPDWINMini、実 index.bin は v10・約 31 万件・migemo 無効）で測るか、HAL9000（160 万件級）で測るか、両方か」。回答: 「この機体で測る（推奨）」。migemo は有効・無効の両方を測る

## 承認

- [x] 承認済み — 2026-12-10 / 問い: "この計画で承認いただけますか？" / 回答: "承認します implementに進んでください"

## セルフレビュー

- リスク: 通常（製品の挙動・永続形式・並行性に触れない。足すのは `#[ignore]` の計測と記録だけ）
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（3b の敵対的調査）
- 要対処: 3 件を反映（実 `index.bin` が v10 → 一時ディレクトリに現行版を建てる／実 config が migemo 無効 → 有無の両方を測る／読み込みの区間を別に出し、`cargo tree` の前後を検証に足す）
- 未検証: 足場の正しさは実装の順序 1 の合成データと変異で確かめる。160 万件級（HAL9000）は裁定により範囲外
- check スキル: なし（永続形式・状態遷移・対称ペアを変えない。`.rs` の追加は `//!` とモジュール構成で受ける）
- 散文の全件列挙: 該当なし（通常リスク）
