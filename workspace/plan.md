# 計画: #1658 ASCII 名のエントリには migemo の kana を持たせない

## 目的と受け入れ条件

照合用に正規化した名前が ASCII だけのエントリは、kana を空にする。ローマ字検索の対象から外す（SPEC §4.1「カタカナ名対応」に揃える仕様変更）。この変更で、kana のマスクは棄却を一度も左右しなくなる。そのため、kana のマスクの列（`kana_char_masks`）と前段フィルタの kana の腕も、同じ版上げで撤去する。

- AC1: migemo 有効で `pake` を検索しても、`workspace` は当たらない。`fuxi` でも `Program Files` は当たらない（Prefix・Substring・Fuzzy の 3 モード）
- AC2: かなの名前（`ドキュメント`・NFD・全角空白・半角カナ）への一致は、今と変わらない（`search/tests/migemo.rs` の既存のテストが緑のまま。kana のマスクを名指すテストは除く）
- AC3: 生の名前が非 ASCII で、正規化後に ASCII になる名前（例: `Café`）も kana を持たない
- AC4: v12 の列ファイルは、全走査せずに読める。kana 以外の列はそのまま使い、kana は捨てて新規則で導き直す。`Write` のときは v13 として書き戻す。`Skip` のときは書き戻さない
- AC5: 全件 ASCII で migemo 有効の索引を書いて読み直したとき、kana を「持たない」と読まない（起動のたびに書き戻さない）
- AC6: 容量の減り方は、kana の連結バイト列の分と、kana のマスクの列の分（8 B × 件数）の和である。kana のオフセットの列は残る。実 `index.bin` のコピーを v12 として読ませ、v13 として書き戻して、計測コードの内訳で比べる
- AC7: 前段フィルタから kana の腕を外しても、kana で当たるべき候補を棄却しない。根拠は「kana が空でないエントリは、正規化した名前が非 ASCII なので、ラテン文字のマスクが `u64::MAX` になる」ことである。これをテストで固定する

## 変更するファイル

- `SPEC.md`
  - §4.1 のローマ字検索の行（「エントリのかな正規化名に中間部分一致」）に、「照合用に正規化した名前が ASCII だけのエントリはかな正規化名を持たず、ローマ字検索では当たらない」と足す
  - ローマ字検索時の追加処理の段落（「エントリのかな正規化名に中間部分一致する」）は、§4.1 を参照する形にして規則を写さない
  - 通常起動の「旧形式だったときは…書き戻す（索引の中身は変えない）」を、「かなの列の規則が変わった旧形式では、書き戻すときにかなの列を作り直す」と直す
- `snotra-core/src/search/build.rs`
  - `entry_kana`: 生の名前が ASCII なら `String::new()` を返す。それ以外は正規化し、正規化後が ASCII なら空を返す。それ以外は今どおり `to_kana`。doc に規則と SPEC への参照を書く
  - `kana_char_masks` を持つ箇所をすべて外す: `compute_kana_char_masks`、`assemble` の kana の引数と長さの検証（kana は `kana_lower_names` 1 本で {0, entries.len()}）、`new_with_migemo` / `new_from_tree` / `new_with_cached_masks` / `from_columns` / `set_kana` / `extend_with_path_entries`・`kana_for_cached` の組み立て、`shrink_to_fit`。`//!` の「kana 系 2 本」の記述を 1 本へ直す
- `snotra-core/src/search.rs`
  - `kana_char_masks` のフィールドと `kana_char_mask` 関数を消す
  - `kana_lower_names` の doc（「katakana→hiragana、ASCII はそのまま」）を、照合用に正規化した名前が ASCII のエントリは空、に直す
- `snotra-core/src/search/query_plan.rs` — `kana_query_mask` のフィールドと、その計算と import を消す
- `snotra-core/src/search/scoring.rs` — `score_one_entry` の前段フィルタから kana の腕を外し、`!latin_match` なら棄却する形にする。コメントに AC7 の根拠（`entry_kana` と `name_char_mask` が同じ `normalize_for_match` の出力を見ること）を書く。`latin_mask_passes` 本体は変えない（`formal/` の指紋は動かない）
- `snotra-core/src/search/footprint.rs` — `kana_char_masks` の行と合計から外す。kana の空のアリーナの番兵の注記（「`kana_char_masks` の 2 本だけである」）を直す
- `snotra-core/src/indexer/colfile.rs`
  - kana のマスクの列の位置（`col::KANA_MASKS`）は、目次の位置を保つために残す。名前を `RETIRED_KANA_MASKS` へ変え、v13 では長さ 0 で書く。`col::COUNT` は 16 のまま（v12 と同じ目次の形なので、`header_layout` を共有できる）
  - `write`: kana のマスクを受け取らず、その位置を長さ 0 で書く
  - `parse` を、受け付ける版を引数に取る内部関数へ分ける（`parse_version(backing, version)`）。`parse` は `parse_version(backing, INDEX_CACHE_VERSION)` を呼ぶ。v13 はその位置が長さ 0 でなければ壊れたファイルとして `None`。v12 はその位置の長さが 0 か 8 × n であることだけを確かめ、中身は読まない
  - `kana_of`: 「持たない」の判定を、連結バイト列とオフセットの 2 列がともに長さ 0、にする
  - `ColumnsRef` / 解析結果の `kana` を `NameArena` 1 本にする
  - 内訳のラベル（`LABELS`）は位置を保ち、廃止した列であることが分かる名前にする
  - `//!` の「kana の 3 列」を直す
- `snotra-core/src/indexer/cache.rs`
  - `INDEX_CACHE_VERSION` を 13 に上げる。`INDEX_V12: u32 = 12` を足す。両方の doc を直す
  - `load_cache_in_with`: 現行版の分岐の直後に v12 の分岐を足す。`colfile::parse_version(backing, INDEX_V12)` で解析する。config_hash が違えば `None`。`SearchEngine::from_columns` の後に `set_kana(false)`（旧い kana を捨てる。新しい関数は足さない）、続けて `set_kana(migemo_enabled)` を当てる。`Write` なら、migemo の有無と件数によらず `write_back_engine_in(..., INDEX_V12, built_at)` で v13 として書き戻す（既存の kana の補完の条件 `migemo_enabled && lacks_kana && len > 0` とは違う）。`any_name_has_path_sep` は触らない（旧い kana を測って真に残っても、照合を飛ばさない向きなので結果は正しい。書き戻した v13 を次に読むときに測り直される）。`Skip` なら材料として返す（`version: INDEX_V12`）
  - 旧版の分岐のコメント（v7〜v11 を読まない理由の段落）へ、v12 は kana だけ意味が違うので導き直して読むことを足す
  - `//!` の「旧版を読んだ起動は中身を変えないまま現行版で書き直す」と、`write_back_engine_in` の doc（用途に kana の補完だけを挙げている）に、v12 の kana の作り直しを足す
- `snotra-core/src/indexer/cache/breakdown.rs` — 読む版の絞り込みに `INDEX_V12` を足す（チェックリスト 7(a)）
- `snotra-core/src/indexer/cache/tests/v11.rs`
  - `v11_on_disk_format_is_stable`
    - kana なしの golden: kana のマスクの位置はもとから長さ 0 なので、版の差し替えで一致する見込みである。一致しなければ撮り直す
    - kana ありの golden: 一致しなくなるので、v13 の凍結バイト列 `GOLDEN_V13_KANA` を新しく撮る。`golden_fixture` は全件 ASCII なので、そのままでは kana の連結バイト列が長さ 0 になり、空でない kana の符号化を凍結しない。そこで `GOLDEN_V13_KANA` は、`golden_fixture` にカタカナ名のエントリを 1 件足した fixture から撮る（`golden_fixture` 自体は変えない。凍結済みの v11 の golden が依っている）
    - コメントの「v12 は…」に v13 の理由を足す
  - v12 の読み込みテスト（新規）
    - 入力: `with_version(GOLDEN_V11_KANA, INDEX_V11, INDEX_V12)` を、凍結した v12（旧い意味の kana と kana のマスクを持つ）として `load_cache_in_with` に読ませる
    - (i) `Write`・migemo 有効: v13 で書き戻され、書き戻した列ファイルの kana の連結バイト列とマスクの位置が長さ 0 で、`version == 12` が報告される
    - (ii) `Skip`: 書き戻さず、索引の kana が新規則である
    - (iii) migemo 無効の `Write`: v13 へ書き戻され、kana の節を持たない
    - (iv) kana 以外を作り直していないこと: 書き戻した v13 の kana 以外の列の中身が、入力の v12 と一致する。比べるのは目次で切り出したバイト列で、kana の 3 つの位置を除く。META は config_hash などを運ぶので含める
    - (v) 末尾を切り詰めた v12 は `None`（cache-miss）になり、panic せず、ファイルを書き換えない
    - (vi) 書き戻した v13 をもう一度 `Write` で読むと、書き戻さない
  - `breakdown_still_reads_the_frozen_v11` に並べて、v12 の凍結も計測コードが読めることを確かめる（7(a)）
- `snotra-core/src/indexer/cache/tests.rs` — `load_cache_in_reports_the_version_it_actually_read` に v12 の分岐を足す（7(b)）
- `snotra-core/src/indexer/colfile/tests.rs`
  - 壊れた入力のテストの `col::KANA_MASKS` を新しい名前へ直す。v13 でその位置が長さ 0 でないファイルが `None` になる場合を足す（チェックリスト 5）
  - AC5: 全件 ASCII・kana ありで書いて `parse` したとき、`kana.is_some()` である
- `snotra-core/src/search/tests/migemo.rs`
  - 新しいテスト: AC1（3 モード）、AC3（`Café`）、空の kana が `has_path_sep` のクエリでも当たらないこと、`extend_with_path_entries` で足した ASCII の PATH エントリが kana を持たないこと
  - AC7: migemo のテストの fixture すべて（ASCII・カタカナ・NFD・全角空白・半角カナ・混在名・PATH エントリ）で、「kana が空でない ⇒ `char_masks[i] == u64::MAX`」を確かめるテスト
  - `kana_match_skips_latin_bitmask_prefilter_in_every_mode` を消す。守っていた kana の腕が無くなるからである。`kana_char_masks` を名指す 2 か所（migemo 無効で空・有効で全件分）は、`kana_lower_names` の確認だけにする
- `snotra-core/src/search/tests/build.rs` — 並列の列の長さの一覧・A/B 突き合わせ・tail_capacity の一覧から `kana_char_masks` を外す
- `snotra-core/tests/memory_footprint.rs` — 「kana_lower_names + kana_char_masks を追加構築」のコメントを直す
- `formal/Snotra/Search/Prefilter.lean` — `/-! … -/` の「モデルの外に置くもの」の「kana のマスクでも通す形」を消す（`-- 対応:` の行と証明は変えない）
- `snotra-core/CLAUDE.md`
  - 並列の列の一覧と「kana 2 列」の行から `kana_char_masks` を外す
  - 「IndexCache バージョン変更チェックリスト」の導き直しの段落（「データの意味だけを変えて版を上げるときも…」）を、作った経路に合わせて直す。kana だけ意味が変わる版は v12 の分岐の形で導き直すこと、一般の導き直しは引き続き #1640 であることを書く。列を廃止するときは目次の位置を長さ 0 で残せることも書く
- `PERFORMANCE.md`
  - AC6 の容量の実測（v12 と v13 の内訳の比較）を、同文書「この文書へ記録するときの規約」に従って節として足す
  - 消すテスト `kana_match_skips_latin_bitmask_prefilter_in_every_mode` を名指す記述の扱いを、同規約に従って決める（歴史として残すか、注記を足すか）

## 実装の順序

1. Red: `search/tests/migemo.rs` に AC1・AC3・空の kana・PATH のテストを足し、落ちることを確かめる
2. `entry_kana` を直す → 1 が緑。既存のテストで落ちるものを数え、期待が「ASCII の名前にかなで当たる」ことに依っているものだけ扱う（それ以外で落ちたら止まって原因を調べる）
3. AC7 のテストを足す（緑であることを確かめる。ここが緑でなければ、kana の腕の撤去へ進まない）
4. kana のマスクの列と kana の腕を撤去する（`search.rs`・`build.rs`・`query_plan.rs`・`scoring.rs`・`footprint.rs`・テスト）。新しい形と呼び出し元の移行は 1 つにまとめる
5. Red: v12 の読み込みテストと AC5 のテストを足す
6. `colfile.rs`（廃止した位置・`parse_version`・`kana_of`）・`INDEX_V12`・版の 13 への引き上げ・`load_cache_in_with` の v12 の分岐 → 5 が緑
7. golden（`GOLDEN_V13_KANA`）を撮り、`v11_on_disk_format_is_stable` を直す。breakdown と 7(b)(c)・壊れた入力のテストを数え直す
8. SPEC.md・`snotra-core/CLAUDE.md`・`Prefilter.lean` の doc・版を書いた doc を直す
9. AC6 を測る（実 `index.bin` のコピーを一時ディレクトリに置いて読む。実 `%APPDATA%\Snotra` には書かない）

## 不変条件と異常系

- kana 列の 1 件の導出は `entry_kana` だけにする（走査・補完・PATH の追記が同じ規則になる）
- kana が空でないエントリは、`char_masks` が `u64::MAX` である（AC7。前段フィルタの kana の腕を外せる根拠）
- v12 の分岐は、旧い kana を索引に残さない（`set_kana` の早期 return を、先に捨てることで避ける）
- v12 の書き戻しに失敗しても、ロードは成功させる（`write_back_engine_in` の既存の性質）
- 版の判定は、ヘッダーの版だけで決める（v11 以下は今どおり cache-miss）
- v13 の列ファイルで、廃止した位置が長さ 0 でなければ壊れたファイルとして扱う

## テスト方針と検証コマンド

- 上の新規テストと、既存の `snotra-core` のテスト一式
- `docs/build-commands.md`「変更後の検証チェックリスト」から当てはまるカテゴリをすべて実行する（core の変更・永続形式・SPEC の変更・`formal/` の doc）
- `npm run governance:check`
- 実 `index.bin` を読むテスト・計測（`search/tests/common.rs` の `real_index_entries`、`tests/path_query_cost.rs`、`tests/memory_footprint.rs`）は、実 `index.bin` が v12 のあいだ「旧版で読めない」としてスキップする。読むだけの入口（`load_cached_entries`）なので、実ファイルは書き換わらない。スキップは失敗として扱わない。v12 の分岐を通すテストは一時ディレクトリだけを使う
- Phase 1 で落ちた既存のテストと、緑のまま kana を見なくなったテスト（ASCII の fixture の A/B 突き合わせ）を分けて PR 本文に記録する

## SPEC.md・関連文書の更新

- SPEC.md（上の 3 か所）。SPEC.md の「かなの列を持たない `index.bin` を読んだら足して書き戻す」規則は変えない
- `snotra-core/CLAUDE.md`・`formal/Snotra/Search/Prefilter.lean` の doc・`PERFORMANCE.md`（上の通り）

## 作業項目

### Phase 1: 照合の規則

- [x] migemo.rs に AC1・AC3・空の kana・PATH 追記のテストを足し、Red を確かめる
- [x] `entry_kana` を直し、Green にする。落ちた既存のテストを分類して記録する
- [x] AC7 のテストを足し、緑を確かめる

### Phase 2: kana のマスクの撤去

- [x] `kana_char_masks`・`kana_char_mask`・`kana_query_mask`・前段フィルタの kana の腕を撤去し、呼び出し元とテストを移す
- [x] `kana_match_skips_latin_bitmask_prefilter_in_every_mode` を消し、`kana_char_masks` を名指すテストを直す

### Phase 3: 版上げと v12 の導き直し

- [x] v12 の読み込みテスト（i〜vi）と AC5 のテストを足し、Red を確かめる
- [x] `colfile.rs` の廃止した位置・`parse_version`・`kana_of`、`INDEX_V12`、`INDEX_CACHE_VERSION = 13`、v12 の分岐を実装し、Green にする
- [x] 壊れた入力のテスト（廃止した位置が長さ 0 でない v13）を足す
- [x] `GOLDEN_V13_KANA` を撮り、`v11_on_disk_format_is_stable` を直す
- [x] breakdown の v12・`load_cache_in_reports_the_version_it_actually_read` の v12 を足す
- [x] `git grep -n "v12\|v11\|INDEX_CACHE_VERSION\|INDEX_V11\|kana_char_mask\|kana 2 列\|kana の 3 列"` で、古くなる doc・コメントを数え直す。とくに `INDEX_CACHE_VERSION` / `INDEX_V11` の doc、`load_cache_in_with` の「v7〜v11 は読まない」コメント、`classify_cache_miss` / `CachedEntriesMiss::Older` の doc。歴史として真の記述は残す

### Phase 4: 文書と計測

- [x] SPEC.md を直す
- [x] `snotra-core/CLAUDE.md` と `Prefilter.lean` の doc を直す
- [x] AC6 を実 `index.bin` のコピーで測り、`PERFORMANCE.md` に記録する
- [x] 変更後の検証チェックリストを実行する

## 未確定（実装前に潰す）

- [x] （裁定）ASCII 名の kana をどう扱うか — 会話で 3 案（持たない・名前側にも英字残りの規則・現状維持）を示し、「ローマ字の名前を綴りを変えて検索することはあるか」と問うた。回答は「ない、1 で進めて」。ASCII 名は kana を持たない
- [x] 版を上げるか、読み手が ASCII 名の kana を無視する形にして上げないか — `snotra-core/CLAUDE.md` の「データの意味を変えるときは版をバンプ」と、golden のテストの失敗文言に従い、上げる
- [x] 導き直しの範囲 — v12 → v13 で意味が変わるのは kana だけである。照合用の名前・マスクは v12（#1593）と同じ規則なので、kana だけを捨てて建て直す。一般の導き直し（`raw_path_into` + `derive_entry_collapsed`）は作らない
- [x] #1640 との関係 — この PR は kana だけの導き直しを入れる。一般の導き直しは作らないので、#1640 は閉じない（PR 本文で refs）。`rederive_cost.rs` の撤去の条件は「派生の列の導き直しを製品に入れる PR」であり、一般の導き直しを指すと読む。この PR では撤去しない
- [x] golden の fixture の名前 — `indexer/cache/tests.rs` の `golden_fixture` は 4 件とも ASCII である。kana ありの golden は一致しなくなるので撮り直す。凍結した v11 の kana あり（旧い意味の kana を持つ）は、版を 12 に差し替えて v12 の読み込みテストの入力に使える
- [x] v12 の旧い kana を解析の出口で落とすか、解析してから捨てるか — 解析してから `set_kana(false)` で捨てる。`parse` を版の引数だけで再利用でき、kana を読まない入口を別に書かずに済む。旧い kana が壊れていれば v12 全体が cache-miss になるが、全走査で回復するので安全側である。`any_name_has_path_sep` が旧い kana で真に残るのは、照合を飛ばさない向きで結果は正しい
- [x] `formal/` の指紋 — `-- 対応:` が名指す関数（`latin_mask_passes`・`skips_kana_match`・`kana_substring_score`・`kana_matcher_inputs`・`name_char_mask` ほか）は、どれも本体を変えない。`score_one_entry` と `entry_kana` は名指しされていない。`Prefilter.lean` の doc の「kana のマスクでも通す形」だけが偽になるので直す
- [x] 設定 UI の文言 — `snotra-settings/src/i18n.rs` の「ローマ字入力で日本語名ファイルを検索する」は新しい規則と合うので変えない
- [x] 混在名（例: `workspaceメモ`）— 正規化した名前が非 ASCII なので kana を持ち、ASCII の部分からローマ字由来のかなができて `pake` に当たり続ける。issue の範囲（ASCII だけの名前）の外であり、この PR では扱わない。PR 本文に後続の候補として書く
- [x] （裁定）kana のマスクの列（`kana_char_masks`）をこの PR で撤去するか — 変更後、kana が空でないエントリは正規化した名前が非 ASCII で、ラテン文字のマスクが `u64::MAX` になるため、前段フィルタを必ず通り、kana の腕は棄却を左右しなくなる。問い「kana マスクの列の撤去をこの PR に含めますか、別の PR にしますか？」に、回答「含めて承認」。この PR で撤去する
- [x] 列の撤去で目次の形を変えるか — 変えない。廃止した位置を長さ 0 で残し、`col::COUNT` を 16 に保つ。v12 と v13 が同じ `header_layout` を共有でき、v12 の解析を別に持たずに済む。費用は目次の 16 バイトだけである

## 承認

- [x] 承認済み — 2026-12-12 / 問い: "kana マスクの列の撤去をこの PR に含めますか、別の PR にしますか？ どちらかと一緒に計画の承認をいただければ、承認として記録して実装を始めますわ。" / 回答: "含めて承認"

## plan-review 結果

- リスク: 高（永続形式を変更する）
- レビュー方式: 独立導出 1 体（出力 `workspace/plan-review-1658-derive.txt`。計画書類は目にしていないと宣言）
- エージェント数: 1

### 要対処
- `search.rs` の `kana_lower_names` の doc が偽になる — 計画へ足した — `snotra-core/src/search.rs:148`「ASCII はそのまま」で再照合
- `cache.rs` の `//!` と `write_back_engine_in` の doc — 計画へ足した — `cache.rs:9-11`・`cache.rs:1009-1010` で再照合
- `kana_match_skips_latin_bitmask_prefilter_in_every_mode` が赤になり、kana のマスクの腕が棄却を左右しなくなる — 裁定を経て、腕と列の撤去を計画へ足した — `migemo.rs:153` の fixture `tyatto` と `scoring.rs:411-414` の `latin_mask_passes` で再照合
- kana ありの golden が全件 ASCII の fixture では空の連結バイト列しか凍結しない — 計画へ足した（カタカナ名を 1 件足した fixture で撮る）— `indexer/cache/tests.rs:23` の `golden_fixture` で再照合
- 容量の実測の記録先 — `PERFORMANCE.md` を変更ファイルへ足した

### 軽微
- v12 の kana を解析の出口で落とす案（導出側の P2・P3）— 採らない。理由は未確定欄に記録した
- 混在名が `pake` に当たり続ける（P4）— 範囲外として未確定欄に記録した

### 未検証
- `PERFORMANCE.md` の #1638 の節の本文が偽になるか — 歴史の記録として真のままと判断した（「次に v12 → v13 と派生の列の意味を変える場面の代理である」は予測の記述）。実装時に読み直す
- 裁定で足した kana のマスクの撤去の範囲は、独立導出の後に主エージェントが `git grep "kana_char_mask\|kana_query_mask\|KANA_MASKS"` の全件（`PERFORMANCE.md` を除く 11 ファイル）と `formal/` の `-- 対応:` から導いた。独立導出はやり直していない

### 判断
- 実装着手: 可

## セルフレビュー

- リスク: 高
- plan-review: 独立レビュー1体（独立導出）
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 5 件。すべて計画へ反映（うち 1 件は裁定を経て範囲を広げた）
- 未検証: `PERFORMANCE.md` の #1638 の節の本文（実装時に読み直す）。撤去の範囲の独立導出はやり直していない（機械的な母集団 `git grep` の全件から導いた）
- check スキル: /persistence-check（v12 の kana 以外の列の保存と、壊れた v12 の cache-miss のテストを足した）
- 散文の全件列挙: 語 4 / 総件数 76 行 / ★未掲載 12（計画へ足した 0。どれも変更で偽にならない: 規約の一般論・版を定数で読むスキップ文・kana 列の構築の性能の注記）/ ☆行未掲載 2（計画へ足した 2。`SPEC.md:120`・`SPEC.md:141`）

## 検証ラウンド

- ラウンド 1: sha 465c5196 / verify:tree green（A・E・F・G） / レビュー Critical 0・High 1⚠️・Medium 2・Low 5（⚠️4） / 変異 18・生存 3（M11 config_hash 照合 → テストを足して検知を確認、M4 kana_of の片側判定 → 壊れた入力でしか差が出ない、M1a 生の ASCII 判定 → 2 つ目の判定と等価） / 実地: frozen_v12_is_read_with_its_kana_rebuilt を一時ディレクトリで実行（実 %APPDATA% は無変更）。直した: M-1（v12 の hash 不一致テスト）・M-2（kana 系 2 本・kana マスクの記述）・L-3（Prefilter.lean のモデルの外に kana の前提）。残した（挙動を変えない）: H-1 用語「前段フィルタ」「kana の腕」、L-4「件数ぶん」の精度、L-5 将来の版上げで古くなる記述、L-6 frozen v12 の入力が全件 ASCII、L-7 build.rs の期待値の書き方、scoring.rs の latin_mask_passes の doc（指紋の対象）
- ラウンド 2: sha 9528013d / verify:tree green（A・E・F・G） / 委譲レビュー 新しい差分の指摘 0・M-1/M-2/L-3 の解消を確認・R2-M11 検出。scoring.rs の doc を残した理由は「指紋の対象」ではなく「文言だけ」（`///` は指紋に入らない・委譲先の訂正）
- 軸の違うレビュー: 条件 (1)（委譲の所見 H-1・L-4〜L-7 を主が退けた）で /code-review high fix/1658-ascii-names-no-kana を 1 回。件数 4（nit）・直した 3（INDEX_V11 の doc・latin_mask_passes の doc・オフセットの件数の記述。どれもこの変更で偽になった現在形の主張）・残した 1（L-7 build.rs の期待値の書き方。挙動を変えない）
- ラウンド 3: sha 18d0b32c / verify:tree green（A・E・F・G・warnings なし） / /code-review high 2 回目 0 件
