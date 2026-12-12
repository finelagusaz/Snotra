# 調査: #1658 ASCII 名のエントリには migemo の kana を持たせない

## issue の要約

- kana 列は全エントリについて `to_kana(normalize_for_match(name))` を持つ。`to_kana` はローマ字もかなへ変換するので、ASCII の名前からは意味のないかなができる（`workspace` → `をrksぱけ`）。そのため `pake` で `workspace`、`fuxi` で `Program Files` が当たる。
- 実 `index.bin`（v12・1,696,676 件）では、kana の連結バイト列 29.61 MiB の 99.8% が ASCII の名前から来ている（生の名前で分類。正規化後に ASCII になる名前も足すと、割合は同じか増える）。
- 裁定（会話で確定）: 選択肢 1「ASCII 名は kana を持たない」。ユーザーは、ローマ字の名前を綴りを変えて検索しないと答えた。
- やること: `entry_kana` を ASCII で空にする。v13 へ版を上げ、v12 は kana だけ導き直して書き戻す。SPEC §4.1 の文言を直す。

## 関連するファイル・シンボル（grep で実在を確かめた）

- `snotra-core/src/search/build.rs`
  - `entry_kana`（196 行）: kana 列の 1 件の導出は、doc のとおりここだけである。呼び出し元は次の 3 つ。
    - `compute_wave1` の migemo 分岐（144 行）
    - `kana_arena_par`（214 行。`set_kana` と `new_with_cached_masks` から呼ばれる）
    - `extend_with_path_entries`（703 行）
  - `set_kana`（645 行）: 件数が揃っていると何もしない（早期 return）。v12 の旧 kana を捨ててから呼ばないと、旧い意味のまま残る。
  - `from_material`: 列ファイルの材料に対して `set_kana(migemo_enabled)` を呼ぶ。
- `snotra-core/src/indexer/cache.rs`
  - `INDEX_CACHE_VERSION = 12`（56 行）、`INDEX_V11 = 11`（60 行）。
  - `load_cache_in_with`（1113 行）の現行版の分岐は、`peek_version == INDEX_CACHE_VERSION` のときだけ `colfile::parse` を通る。v12 を読む分岐を足す場所はここである。
  - `write_back_engine_in`（1015 行）: 導き直した索引を `save_columns_in` で書く。返す `version` は「読めた版」を入れる。
  - `LegacyUpgrade::{Write, Skip}`（938 行）。
- `snotra-core/src/indexer/colfile.rs`
  - `parse`（386 行）: 版が `INDEX_CACHE_VERSION` と一致しないと `None` を返す。v12 を読むには、受け付ける版を引数にする必要がある。
  - `kana_of`（482 行）: 3 列とも長さ 0 のときだけ「持たない」と読む。全件が ASCII で migemo 有効のとき、連結バイト列は 0 だが、オフセット（(n+1)×4）とマスク（n×8）は 0 でない。そのため「持つ」と読まれる。n=0 は 3 列とも 0 なので「持たない」と読まれ、今と同じである。
  - `write`: ヘッダーに `INDEX_CACHE_VERSION` を書く（212 行）。
- `snotra-core/src/indexer/cache/breakdown.rs:145`: 計測コードが読む版を `INDEX_CACHE_VERSION || INDEX_V11` で絞っている。v12 を足す必要がある。
- `snotra-core/src/search/scoring.rs`
  - `score_one_entry` の kana 前段フィルタ（611 行）: マスクが 0 なら、空でないクエリマスクは通らない。
  - `kana_substring_score`（351 行）: `Finder::find("")` は空でない needle に対して `None` を返す。`has_path_sep` のときは前段フィルタを通らないので、こちらが空の kana を落とす。
- `snotra-core/src/query.rs`: `normalize_for_match`（361 行）は、ASCII の入力に `fold_once` だけを当てる（trim・空白の畳み込み・小文字化）。ASCII は ASCII のまま返る。非 ASCII でも、正規化後に ASCII になるものがある（例: `café` → `cafe`）。
- `snotra-core/src/indexer/columns.rs:153`: `lower_name = normalize_for_match(&entry.name)`。`char_mask = name_char_mask(lower_name)` は、非 ASCII のとき `u64::MAX` になる。
- テスト
  - `snotra-core/src/indexer/cache/tests/v11.rs` の `v11_on_disk_format_is_stable`: kana ありの golden（`GOLDEN_V11_KANA`）は、fixture の名前が ASCII なら版の差し替えでは一致しなくなる。凍結を v12 として撮り直す必要がある（fixture の名前は未確認）。
  - `snotra-core/src/indexer/cache/tests.rs`: `INDEX_CACHE_VERSION + 1` を将来の版として使うテスト（2043 行）、`load_cache_in_reports_the_version_it_actually_read`。
  - `snotra-core/src/search/tests/migemo.rs`: `kana_search_no_false_positive_for_ascii_entry`（188 行）は今も通る（`dokyu` は `Documents` のかなに当たらない）。ASCII のエントリにかなで当たることを期待するテストがあるかは、実装の Red 段で測る。
  - `snotra-core/src/indexer/cache/tests/rederive_cost.rs`: #1638 の計測の足場。撤去の条件は「派生の列の導き直しを製品に入れる PR、または入れないと決めて記録する PR で消す」。
- 文書
  - `SPEC.md:119-120`（§4.1）: 「エントリのかな正規化名に中間部分一致で検索する（カタカナ名対応、漢字名は対象外）」。
  - `SPEC.md:83`: kana を持たない列ファイルを読んだら足して書き戻す規則。
  - `snotra-core/CLAUDE.md:58`: 意味を変えたら版を上げる。
  - `snotra-core/CLAUDE.md:77-88`: 版上げのチェックリスト。88 行目は導き直しの経路を「最初にこの版上げをする PR で作る（#1640）」と定める。
  - `PERFORMANCE.md:5390-5450`: #1638 の計測。「次に v12 → v13 と派生の列の意味を変える場面の代理である」とある。

## 再利用できる既存のパターン

- `load_cache_in_with` の kana の補完（`lacks_kana` のとき `set_kana(true)` → `write_back_engine_in`）。v12 の分岐は同じ形で書ける。違いは、旧 kana を捨ててから `set_kana(migemo_enabled)` を呼ぶことと、`Write` のときは migemo の有無にかかわらず書き戻して版を v13 にすることである。
- 版上げのチェックリスト（`snotra-core/CLAUDE.md:77-88`）。golden の撮り直しと、直前の版を受け取る側 (a)(b)(c) の数え直し。

## 技術的な制約

- v12 から v13 で変わるのは kana の意味だけである。照合用の名前 2 本・マスク 2 本・ツリー・メタは v12 と同じ意味なので、そのまま使える（v12 は #1593 の大文字小文字の畳み込みを入れた版で、今の規則と同じ）。そのため、#1640 の一般の導き直し（`raw_path_into` + `derive_entry_collapsed` で全派生列を作る）はこの版上げでは要らない。kana は名前だけから導くので、フルパスの組み直しも要らない。
- `Skip`（起動後の走査しない再構築）では書き戻さない。v12 を読むたびに kana を導き直す（`Write` の昇格が成功するまで）。
- ASCII の判定は「照合用に正規化した名前が ASCII か」に揃える。生の名前が ASCII なら、正規化後も ASCII である（`fold_once` は ASCII を ASCII に写す）。そのため、生の名前が ASCII なら正規化を飛ばしてよい。
- 減る容量は kana の連結バイト列だけである。オフセット（4 B × (n+1)）とマスク（8 B × n）は全件分残る。

## 敵対的調査（3b）の反映

出力は `workspace/adversarial-1658.txt`。争点 1〜6 は壊れなかった。測定環境も確かめた（実 `index.bin` は v12・kana の節あり、実 config は `migemo_enabled = true`。生の名前が ASCII の件数 1,694,403 と正規化後が ASCII の件数 1,694,408 は、どちらも kana の 99.826%。差は `café` 型の 5 件）。

- 採る: SPEC の更新箇所が足りない。`SPEC.md:139-141`（§4.2 のローマ字検索の追加処理）も「エントリのかな正規化名」と書く。`SPEC.md:81`「旧形式の書き戻しは索引の中身を変えない」は、v12 からの書き戻しで kana を作り直すので偽になる。どちらも計画へ足す
- 採る: 実 `index.bin` を読むテスト・計測（`search/tests/common.rs` の `real_index_entries`、`tests/path_query_cost.rs`、`tests/memory_footprint.rs`）は、走査しない入口 `load_cached_entries` を通す。版を上げると、実 `index.bin` が v13 へ書き戻されるまで「旧版で読めない」としてスキップする。書き込みはしない（入口が読むだけ）。計画の検証で、これらのスキップは失敗として扱わないと書く。v12 の分岐を通すテストは一時ディレクトリだけを使う
- 採る: 古くなる doc の一覧。`INDEX_CACHE_VERSION` / `INDEX_V11` の doc、`load_cache_in_with` の「v7〜v11 は読まない」コメント、`classify_cache_miss` / `CachedEntriesMiss::Older` の doc、`snotra-core/CLAUDE.md` の版を書いている行。計画の作業項目に、`v12`・`INDEX_CACHE_VERSION` の grep で数え直す項目を置く
- 採る: v12 の分岐の書き戻し条件は、既存の kana の補完（`Write && migemo_enabled && lacks_kana && len > 0`）とは違う。`Write` なら migemo の有無と件数によらず書き戻す（n=0 でも v13 にする）
- 採る（⚠️ → 速度だけの所見）: v12 から kana を捨てても、`any_name_has_path_sep` は旧 kana を測ったまま真に残りうる。照合を飛ばさない向きなので結果は正しい。書き戻した v13 を次に読むときに測り直される。計画で、v12 の分岐ではこのフラグを触らないことと、その理由を書く
- 採る（⚠️）: ASCII の fixture を使う A/B 突き合わせのテストは、kana がすべて空になり検知力が落ちうる。実装の Phase 1 で、落ちたテストと緑のまま kana を見なくなったテストを分けて記録する
- 採らない: 実行時の常駐メモリの減り幅の測定。受け入れ条件はファイルの減りで足り、常駐分は mmap した連結バイト列が触られなくなるだけである

## 未解決の疑問

- `GOLDEN_V11_KANA` の fixture の名前が ASCII を含むか（含めば、golden は版の差し替えでは一致しない）。
- ASCII のエントリにかなで当たることを期待しているテストが、ほかにあるか。
- `rederive_cost.rs` を撤去するか。この PR が入れるのは kana だけの導き直しで、#1640 が想定する一般の導き直しではない。撤去の条件に当たるかが問題である。
- #1640 を閉じるか（kana だけの経路で足りるのか、一般の経路が要るのか）。
