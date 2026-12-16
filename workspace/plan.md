# 計画: #1640 旧版の列ファイルから派生の列を導き直して昇格させる

## 目的と受け入れ条件

派生の列の意味だけが変わった旧版の列ファイルを読んだら、全走査せずに今の規則で導き直し、`Write` なら現行版として書き戻す。導き直してよい版と、どの列を導き直すかを 1 か所で宣言し、次の版上げではそこを直すだけで済む形にする。v11（照合用の名前・マスク・kana が旧い規則）と v12（kana だけが旧い規則）をこの形に載せる。#1638 の計測の足場を撤去する。

1. v11 の列ファイル（kana の節の有無の 2 形）を `Write` で読むと、照合用の名前 2 本・マスク 2 本・`entries` の bit1（`FLAG_FILE_NAME_IS_LOWER_NAME`）・kana を今の規則で導き直し、現行版として書き戻す。書き戻した列は、同じエントリを今のコードで走査・保存した列と一致する（kana は migemo の設定に従う）。`built_at` と `config_hash` は持ち越し、`LoadCacheResult.version` は 11、`upgrade_save` は `Some`。もう一度読むと現行版で、書かない
2. `Skip` で読んでも同じ導き直しをした索引を返し、`index.bin` は書き換えない
3. 旧い規則の派生の列（照合用の名前・マスク・bit1 が今の規則と食い違う）を持つ v11 を読むと、導き直した列は今の規則の列と全件一致する。導き直しを外すと赤になる（変異で確かめる）
4. v12 は従来どおり kana だけを建て直す（照合用の名前・マスクはファイルのまま）。既存の `frozen_v12_is_read_with_its_kana_rebuilt` が緑のまま
5. 壊れた v11・`config_hash` の違う v11 は cache-miss で、ファイルを書き換えない
6. v10 以前の扱いは変わらない（v7〜v10 は cache-miss、v2〜v6 は従来の昇格）
7. `colfile::parse_version` は v11 を受け付ける（廃止した kana のマスクの列は長さ 0 か件数 × 8）
8. #1638 の足場（`rederive_cost.rs` の `//!` が挙げる撤去対象）が残っていない

## 変更するファイル

- `snotra-core/src/indexer/cache.rs`: 宣言 `NAME_RULES_SINCE`・`KANA_RULES_SINCE`・`fn rederive_plan`・`struct Rederive`（新設）、`INDEX_V11`（`pub(crate)` へ・doc）・`INDEX_V12` の doc（「`load_cache_in_with` は kana だけを建て直して読む」を宣言の側へ寄せる）・`CachedEntriesMiss::Older` の doc・`load_cache_in_with` の「v7〜v11 は読まない」のコメント（v11 は読むので v7〜v10 へ）、`load_cache_in_with`（v12 の分岐を、宣言を引く旧版の列ファイルの分岐へ置き換える）、`//!`、`write_back_engine_in`・`upgrade_legacy_cache_in`・`BuiltAt`・`LoadCacheResult`・`LegacyRead` の doc（旧版の列ファイルの書き戻しを足す・偽になる記述を直す）
- `snotra-core/src/indexer/cache/breakdown.rs`: v11 の行のコメント（「製品は読まない」が偽になる）
- `snotra-core/src/indexer/colfile.rs`: `parse_version` の `retired_ok`（版の大小で決める形へ: kana のマスクの列を廃止した版〈新設の定数 `RETIRED_KANA_MASKS_SINCE = 13`〉より前は 0 か件数 × 8、以後は 0。版を列挙しない）、`parse_version` の doc（「現行版と v12 だけ」）、`impl TreeNodes for EngineColumns`（新設・フルパスの組み直しのため）、`//!`
- `snotra-core/src/index_tree.rs`: `TreeNodes` の実装を数えた散文（`//!` と `TreeNodes` の doc 付近）に `EngineColumns` を足すか、数えない形へ直す
- `snotra-core/src/indexer/columns.rs`: `DerivedColumnsBuilder`（新設・4 列の積み方の 1 本化）、`derive_columns`（それを使う）、`rederive_derived_columns`（新設）
- `snotra-core/src/indexer.rs`: re-export（`INDEX_V11` など要るものだけ）
- `snotra-core/src/search/path_store.rs`: `CompactEntry::with_file_name_is_lower_name`（新設・bit1 を立てる/落とした値を返す）
- `snotra-core/src/indexer/cache/tests/v11.rs`: `frozen_v10_and_v11_are_cache_misses_and_are_not_rewritten` を v10 だけにする、新テスト `frozen_v11_is_rederived_and_written_back`・`stale_derived_columns_are_rederived_from_an_old_column_file`、合成データ `synthetic_entries`（`rederive_cost.rs` から移す）、`//!`
- `snotra-core/src/indexer/cache/tests.rs`: `load_cache_in_reports_the_version_it_actually_read` の v11（cache-miss → 読む）とその前後のコメント、v11 を cache-miss と書いたほかのコメント（`with_version` 付近）、`mod v11;` の doc、`mod rederive_cost;` の削除
- `snotra-core/src/indexer/columns.rs` のテスト（同ファイルの `tests` か既存のテストモジュール）: `rederive_derived_columns` の `any_name_has_path_sep` を直接確かめるテスト
- `snotra-core/src/indexer/colfile/tests.rs`: v11 の `parse_version` の受理・拒否
- `snotra-core/src/indexer/cache/tests/rederive_cost.rs`: 削除
- `snotra-core/Cargo.toml`: `[target.'cfg(windows)'.dev-dependencies]` の `windows`（計測専用）を削除
- `snotra-core/CLAUDE.md`: モジュール構成の `rederive_cost.rs` の記載、「IndexCache バージョン変更チェックリスト」末尾の段落（宣言の場所・照合用の名前とマスクの経路ができたこと）、「postcard の旧版…」の段落の「製品は v7〜v11 を読まない」
- `docs/build-commands.md`: 計測の 2 行を削除
- `PERFORMANCE.md`: #1638 の節の「製品への実装は…次の版上げの PR で行う」の後に、#1640 で入れたことと、製品の経路が計測の S と違う点（bit1 の導き直しと `entries` の所有への写し、書き戻し）を 1 段落で足す

`SPEC.md` は変えない（88 行目がすでに「旧形式のときから導く規則が変わった列は、今の規則で導き直して書く」と書いている）。`.claude/skills/persistence-check/SKILL.md` も変えない（裁定コメントが挙げた文言は現行の SKILL.md に無く、46〜47 行目は導き直しと矛盾しない）。

## 設計

### 宣言（`cache.rs`）

```rust
/// 照合用の名前 2 本・マスク 2 本・bit1 を今の規則で書き始めた版（#1593）。
const NAME_RULES_SINCE: u32 = 12;
/// kana を今の規則で書き始めた版（#1658）。
const KANA_RULES_SINCE: u32 = 13;

struct Rederive { names: bool, kana: bool }

/// 旧版の列ファイルを導き直して読めるか、読めるならどの列を導き直すか。
fn rederive_plan(version: u32) -> Option<Rederive> {
    (INDEX_V11..INDEX_CACHE_VERSION).contains(&version).then(|| Rederive {
        names: version < NAME_RULES_SINCE,
        kana: version < KANA_RULES_SINCE,
    })
}
```

- 下限 `INDEX_V11` は「ツリーと名前の線上表現が現行版と同じ最古の版」。ツリー・名前・表の形を変える版上げでは、下限を新しい版へ上げる
- 派生の列の規則を変える版上げでは、その列の `*_RULES_SINCE` を新しい版にする。版ごとに「導き直す列」を書き並べる形にしないので、規則を変えた版より前の版は自動ですべて導き直しの対象に入る（版ごとの宣言の見直し忘れは起きない。`*_RULES_SINCE` 自体の上げ忘れは下で述べる）
- `const _: () = assert!(INDEX_V11 <= NAME_RULES_SINCE && NAME_RULES_SINCE <= KANA_RULES_SINCE && KANA_RULES_SINCE <= INDEX_CACHE_VERSION);` を置く（宣言が現行版を越える誤りをコンパイルで止める）
- **これで防げるのは「旧い版ごとの宣言の見直し忘れ」だけである。** 規則を変えて `INDEX_CACHE_VERSION` だけを上げ、`*_RULES_SINCE` を直し忘れると、直前の版の旧い列が現行版として書き戻される。チェックリストの段落と宣言の doc に「規則を変えたら `*_RULES_SINCE` を上げる」と書いて忘れにくくする（機構では守れない）
- 宣言の場所と手順は `snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」に 1 文で書き、正本はこの宣言の doc にする

### 分岐（`load_cache_in_with`）

v12 の分岐を次に置き換える（現行版の分岐の直後・postcard の旧版の前）。

1. magic が合い、`peek_version` が `rederive_plan` で `Some(plan)` になる版 `v` なら、`colfile::parse_version(backing, v)?`、`config_hash` が違えば `None`
2. `plan.names` なら `rederive_derived_columns(parsed.columns)`（kana を捨て、bit1 と `any_name_has_path_sep` も導き直した列）
3. `SearchEngine::from_columns`、`plan.kana` なら `set_kana(false)`、`set_kana(migemo_enabled)`
4. `Write` なら `write_back_engine_in(.., v, built_at)`、`Skip` なら書かずに返す（`version: v`、`upgrade_save: None`）

v12 の挙動（kana だけ）は 3 の形のまま変わらない。

### 導き直し（`columns.rs`）

- `DerivedColumnsBuilder { char_masks: Vec<u64>, file_name_char_masks: Vec<u64>, lower_names: LowerNameColumn, lower_file_names: LowerFileColumn }`、`with_capacity(n)`、`push(&AppEntry) -> bool`（`derive_entry_collapsed` を通し、返り値は `SameAsLowerName` か）。`derive_columns` の積み方をこれへ移す（写しを作らない）。`extend_with_path_entries` は積み先が索引の列なので触らない
- `rederive_derived_columns(cols: EngineColumns) -> EngineColumns`: 1 件ずつ `raw_path_into(&cols, &mut path, i)` でフルパスを組み、一時の `AppEntry` を `push` へ渡す（全件の `AppEntry` を同時に持たない・`snotra-core/CLAUDE.md` の規則）。`entries` は所有へ写し、bit1 を `push` の返り値で立て直す（落とすほうも含む。マップの本体は書き換えられない）。`any_name_has_path_sep` は `names_have_path_sep`（kana は空）で測り直す。`kana` は `None`
- `impl TreeNodes for EngineColumns`（`colfile.rs`）: 列を読むだけの器。辿る規則は `raw_path_into` の 1 つ

### 費用

#1638 の S に、`entries` の所有の写し（件数 × 12 B。38 万件で約 4.4 MiB）と `AppEntry.name` の一時確保が乗る。書き戻しの費用（`save_columns_in`）は計測の外で、全走査の保存と同じ。`Skip` で読んだときは、導き直した所有の列がそのまま索引に常駐する（`Write` が保存に失敗した後の再構築だけが通る）。HAL9000 での実測は範囲外（下の未確定で判断を記録）。

## 実装の順序

1. `DerivedColumnsBuilder` を足し、`derive_columns` をそれへ移す（挙動を変えない。既存のテストで守る）
2. `CompactEntry::with_file_name_is_lower_name`・`impl TreeNodes for EngineColumns`・`rederive_derived_columns`
3. テストを先に書く（v11 を読むテスト・旧い規則の列を持つ v11 のテスト・`parse_version` の v11）→ 赤を確かめる
4. 宣言と分岐、`parse_version` の v11 → 緑
5. 足場の撤去と文書

## 不変条件と異常系

- 導き直しはロックの外、書き戻しは `write_back_engine_in` の中で `INDEX_WRITE_LOCK` を取る（既存と同じ）
- 保存に失敗してもロードは成功する（`save_columns_in` が所有バッファを解析する・既存）
- 壊れた旧版は `parse_version` が落とし、cache-miss でファイルを書き換えない
- bit1 と `lower_file_names` の `SameAsLowerName` が一致する（`push` の返り値から立てる。テストは `assert_same_columns_except_kana` が `flags` まで比べる）
- `any_name_has_path_sep` は導き直した列から測る（旧い列を測った真を持ち越さない）

## テスト方針と検証コマンド

- `stale_derived_columns_are_rederived_from_an_old_column_file`: 合成データ（根・ドライブ直下・非 ASCII・NFD・`µ`・全角・大文字の拡張子・名前とファイル名が違うもの・フォルダ）で、今の規則の索引 A と、同じパスで名前だけを変えたエントリから建てた索引 B を作る。B の名前は、A で bit1 が立つ件には接尾辞を付けて落とし、A で bit1 が立たない件の一部はファイル名と同じにして立てる。A の表示名と B のそれ以外の列（`entries`・派生の列・kana）で列ファイルを書き、版を 11 にする。前提として、照合用の名前が A と B で食い違う件、bit1 が A で真・B で偽の件、A で偽・B で真の件がそれぞれ 1 件以上あることを確かめる。`Write` で読んで書き戻したファイル、`Skip` で読んだ索引を `colfile::write` で書いて解析したものの両方が、A と全件一致すること（`assert_same_columns_except_kana` と kana）。A の側も導き直しと同じ `derive_entry_collapsed` を通るので、`µTorrent`・全角の名前・大文字の拡張子の 3 件は照合用の名前を手書きの期待値とも比べる
- `rederive_derived_columns` の単体テスト: B の名前にパスの区切りを含め（`parse` が真と測る）、A の名前は含めない。導き直した列の `any_name_has_path_sep` が偽になること（持ち越せば赤）
- `colfile/tests.rs`: `INDEX_V11..INDEX_CACHE_VERSION` のすべての版で、`rederive_plan` が `Some` を返す版を `parse_version` が受理すること（宣言と解析の受理が食い違うと、次の版上げで静かに cache-miss になる）
- `frozen_v11_is_rederived_and_written_back`: `GOLDEN_V11`・`GOLDEN_V11_KANA` を migemo の有無で `Write`・`Skip` 読み（`Skip` の 1 回は `load_cache_in` 経由・チェックリスト 7 の (c)）。凍結した v11 は全件 ASCII なので、導き直しの有無はこのテストでは検出できない（検出は上のテスト）。`Write` は現行版を書き、列は同じエントリを今保存した列と一致し、`built_at` を持ち越し、2 回目は書かない。`Skip` は書かない。壊れた v11・別の `config_hash` は cache-miss で書き換えない
- `load_cache_in_reports_the_version_it_actually_read`: v11 は 11 を報告する
- `colfile/tests.rs`: v11 の廃止した列が 0・件数 × 8 なら受理、それ以外は拒否
- 変異注入（`/implement` の委譲先）: 導き直しを外す・bit1 を立て直さない・`any_name_has_path_sep` を持ち越す・`rederive_plan` の `names` を常に偽にする、のそれぞれで新テストが赤になること
- 検証: `snotra-core` は Linux でビルドできない（`scan.rs` の `std::os::windows`）。クラウドでは `cargo fmt --all -- --check`・`cargo check`/`cargo clippy --all-targets --target x86_64-pc-windows-gnu -p snotra-core`・`cargo doc` まで。`cargo test -p snotra-core` は PR の CI（rust-check・windows-latest）と、フィーネの機体の `npm run verify:tree`（Remote Control）で行う。`npm run governance:check`

## 用語

新しい語は導入しない（「導き直す」は `snotra-core/CLAUDE.md` と `PERFORMANCE.md` で既に使っている）。

## 作業項目

- [x] `DerivedColumnsBuilder` を足し、`derive_columns` を移す
- [x] `CompactEntry::with_file_name_is_lower_name`・`impl TreeNodes for EngineColumns`・`rederive_derived_columns`
- [x] 新テスト 2 本・既存テストの v11 の期待の変更・`colfile/tests.rs` の v11
- [x] 宣言（`NAME_RULES_SINCE`・`KANA_RULES_SINCE`・`rederive_plan`）と `load_cache_in_with` の分岐・`parse_version` の v11
- [x] `cache.rs`・`colfile.rs` の doc
- [x] 足場の撤去（`rederive_cost.rs`・`mod rederive_cost;`・`Cargo.toml` の dev-dependency・`snotra-core/CLAUDE.md` のモジュール構成・`docs/build-commands.md` の 2 行）
- [x] `snotra-core/CLAUDE.md` のチェックリストの段落と postcard の段落、`PERFORMANCE.md` の追記
- [x] クラウドで回せる検証（fmt・Windows ターゲットの check/clippy・doc・governance:check）

## 未確定（実装前に潰す）

- [x] （裁定）今作るか、どの形か — 2026-12-16 カードで問い「#1640 は 12/13 に『次の版上げまで待つ』と決めましたが、今作るならどの形にしますか」、回答「一般化して v11 も通す」
- [x] 版ごとの宣言の形 — 「版ごとに導き直す列を並べる」形は、次に名前の規則を変えたとき v12 の宣言（kana だけ）の見直しを忘れると旧い意味の列が現行版になる。列ごとに「今の規則で書き始めた版」を持つ形（`*_RULES_SINCE`）にすれば、カードで示した v12 は kana だけ・v11 は全派生列という振る舞いを保ったまま、見直しの漏れが起きない。後者を採る（敵対的調査 C3 の懸念への答え）
- [x] 導き直しを `EngineColumns` の段で行うか `SearchEngine` の段で行うか — `EngineColumns` の段（敵対的調査 A7・C1）。`PathStore` に書き換えの口を開けず、`any_name_has_path_sep` を正本の関数で測り直せる
- [x] HAL9000（約 170 万件）での実測 — 範囲外にする。通る利用者は開発機の v11 だけで、#1638 の S が 1/19〜1/40 なので、写しの約 20 MiB が乗っても全走査（約 150 MiB）を下回る見込みは崩れない。次に名前の規則を変える版上げで v13 の利用者が通るときに測る価値が出る（PR 本文に「測っていない」と書く）

## 承認

- [x] 承認済み — 2026-12-16 / 問い: "フィーネ、計画の承認をお願いいたします。plan.md に注釈を書くか、「承認」とお返事くださいませ。" / 回答: "承認、実装に入ってください"

## セルフレビュー

- リスク: 高（永続形式の読み込み経路・旧版の書き戻し）
- plan-review: 計画準拠レビュー1体（Step 2。カードでの裁定が計画の前提にあるため）
- エージェント数: 2（敵対的調査・計画レビュー）
- 要対処: 敵対的調査の所見 A1〜A8 と、計画レビューの要対処 7 件を反映（下の 2 節）
- 未検証: `cargo test` はクラウドで走らない（CI とフィーネの機体で行う）
- check スキル: /persistence-check（Step 3 の不動点: 凍結した v11 のテストの期待値は今の保存経路で建てた列で、導き直しの経路〈`raw_path_into`〉とは別の経路〈`derive_columns` → `assemble`〉を通る。旧い意味の検出は `stale_derived_columns_are_rederived_from_an_old_column_file` が持つ。Step 4: 壊れた旧版は書き換えない。Step 5: チェックリストの 3・4・7 を当てる〈7 の (a) `cache_byte_breakdown_in` はすでに v11 を読む、(b) 版の報告のテスト、(c) 凍結した v11 を `load_cache_in` 経由で読むテスト〉）、/dry-check（4 列の積み方は `derive_columns` の本体を `DerivedColumnsBuilder` へ移して 1 本にする。`extend_with_path_entries` は索引の列へ積むので別の形のまま残す）
- 散文の全件列挙: 語 6 / 総件数 44 行 / ★未掲載 1（計画へ足した 1: `breakdown.rs`） / ☆行未掲載 0（計画へ足した 0）。`PERFORMANCE.md` 5508 行の「導き直す経路（#1640）を作る必要がある」は #1647 の計測時点の判断の記録なので直さない

## 敵対的調査の採否（`workspace/adversarial-1640.txt`）

- A1（Linux で snotra-core がビルドできない）: 採る。検証方針を Windows ターゲットの check と CI・フィーネの機体へ
- A2（既存の検算は bit1 を見ない）: 採る。新テストは `flags` まで比べる `assert_same_columns_except_kana` を使う
- A3（今の規則で書いたファイルの導き直しは規則の違いを検出しない）: 採る。旧い列を持つファイルを作るテストを足し、変異で赤を確かめる
- A4（検算は Windows CI で走る。撤去で消える）: 採る。新テストが代わりを持つ
- A5（#1638 の S は製品の経路と違う）: 採る。`PERFORMANCE.md` の追記と PR 本文に差を書く。実測は範囲外（未確定の記録）
- A6（bit1 は OR しかできない・マップは書けない）: 採る。所有へ写して立て直す
- A7（`any_name_has_path_sep` の持ち越し）: 採る。測り直す
- A8（v11 を通る利用者はいない）: 承知のうえ。フィーネがカードで v11 を含む形を選んだ

## 計画レビューの採否（`workspace/plan-review-rederive.md`）

- 要対処 1（`retired_ok` が宣言と別に版を列挙している）: 採る。版の大小で決める形にし、範囲内の全版の受理をテストする
- 要対処 2（「経路が無い」は言い過ぎ）: 採る。主張を弱め、`const` の assert を置く
- 要対処 3（`any_name_has_path_sep` の持ち越しは計画のテストで赤にならない）: 採る。単体テストで直接確かめる
- 要対処 4（bit1 を落とす向きしか試さない）: 採る。両向きの件を入れ、件数を前提として確かめる
- 要対処 5（`TreeNodes` の実装を数えた散文）: 採る。`index_tree.rs` を変更ファイルへ
- 要対処 6（偽になる散文の追加分）: 採る。`cache.rs`・`colfile.rs`・`cache/tests.rs` の該当箇所を変更ファイルの各行へ足した。`tests/memory_footprint.rs` の版の判定は `INDEX_CACHE_VERSION` を読むだけで、直す必要はないことを確かめた
- 要対処 7（チェックリスト 7 の (c) は `load_cache_in` 経由）: 採る
- 軽微（A と導き直しが同じ積み方を共有する）: 採る。手書きの期待値を 3 件混ぜる。`Skip` の比較は書いて解析した形で行う

## ラウンドの記録

- ラウンド 1（a85e5df）: verify:tree green（GPDWINMini・A/E/F、warnings なし）、PR CI 全 green。委譲レビュー（code-reviewer・クラウド）: Critical 0 / High 1⚠️ / Medium 5 / Low 7。挙動を変えるものとして H1（造語「器」）・M1（`..cols` で新しい派生の列が黙って持ち越される）・M2（`breakdown.rs` の版の列挙）・M3（チェックリスト 3・4 の矛盾）・M4（版上げの既定が fail-open になった → `INDEX_CACHE_VERSION == 13` の assert で宣言の見直しを強いる）・M5（`read_v11_in` 等の「v11」の誤読しやすい doc）・L1・L3（偽の doc）・L5（1 件ごとの名前の確保）を直した。L2・L4・L6・L7 は挙動を変えないので残さず捨てた。変異注入（GPD・`cargo test -p snotra-core --lib indexer::cache::tests`）: a 導き直しを外す・b bit1 を立て直さない・c `any_name_has_path_sep` を持ち越す・d `names` を常に偽、はすべて assert で赤。e（`retired_ok` を版の列挙へ）は緑（列挙と大小が今は一致するため。次の版上げで `every_rederivable_version_is_accepted_by_the_parser` が赤になる形）。生き残った変異 1（e・見込みどおり）。実地の確かめ: 該当なし（手順・コマンドを述べる差分ではない）
