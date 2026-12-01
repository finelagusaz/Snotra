# 計画: #1567 列ファイルの書き出しを 1 本の所有バッファへ直接書く（範囲を絞った版）

## 目的と受け入れ条件

issue #1567 の 3 本の柱のうち、裏付けが取れた部分だけを行う（範囲の裁定は下の「未確定」）。

1. `colfile::write` を、目次から全体の大きさを先に求め、8 バイト境界の所有バッファ（`Backing::Owned`）を 1 回だけ
   確保して各列を直接写す形にする。列ごとの一時 `Vec<u8>` と、倍々で伸びる連結バッファをなくす。書いたバッファは
   `Backing` のまま解析へ move し、`Backing::owned_from` の写しもなくす
2. 小さな誤り 2 件を直す: `cache.rs` の doc 2 か所（昇格が `IndexMaterial::derived` を通るという記述）と、
   `assemble_shrinks_parallel_vecs_to_fit` の kana の検査（何も測っていない）

受け入れ条件:

- `index.bin` の線上表現は変わらない（`v11_on_disk_format_is_stable` の golden bytes 2 つが変わらない）
- 走査して保存する経路（`save_cache_sorted_in`）のピークが下がる。実データの corpus（784,020 件）で、
  `colfile::write` の区間の頂が「索引 + バイト列」程度になり、全体のピークが書き出し以外の区間（`derive_columns`）まで
  下がることを、変更の前後の計測で示す（`research.md`「裏付け」の表が変更前）
- kana の検査は、`assemble` から kana の `shrink_to_fit` を外す変異で赤になる

## 変更するファイル

- `snotra-core/src/indexer/colfile.rs`
  - `write`: 戻り値を `Backing`（`Owned`）にする。doc も合わせる。各列を `[&[u8]; 2]`（本体と末尾）か小さな所有の値（`Bits::to_words` の語・
    メタの節）で表し、目次を先に計算して 1 本の `Vec<u64>` へ直接写す
  - `assemble`（バイト列を連結する内部関数）・`pad8`・列ごとの一時 `Vec<u8>` を作る `cat` / `str_cat` /
    `optional_arena_bytes` を、上の形に置き換える
- `snotra-core/src/columns.rs` — 変えない見込み（`Backing::Owned { words, len }` は crate の内側から直接作れる。口を足すなら `words.len() * 8 >= len` を確かめる）。`owned_from` は
  残る呼び手（ファイルを読んで写す経路・テスト）のために残す
- `snotra-core/src/indexer/cache.rs`
  - `save_columns_in`: `write` が返す `Backing` の `bytes()` で保存し、保存かマップか解析に失敗したときは同じ `Backing` を
    解析する（`owned_from` で写さない）
  - doc の訂正 2 か所（`LoadCacheResult.material` と `upgrade_legacy_cache_in`）。あわせて `save_cache_sorted_in` と `save_columns_in` の
    doc の「所有バッファへ写して」（写さなくなる）を直す
- `snotra-core/src/search/build.rs` — `into_column_file_form` は `write` の `Backing` をそのまま解析する
- `snotra-core/src/search/tests/build.rs` — `assemble_shrinks_parallel_vecs_to_fit` の kana の検査を、組んだ列を列ファイルへ
  写さない口（`SearchEngine::new_from_tree`。kana は `compute_wave1` の伸長で組まれる）で測る形にする
- テストの呼び手（戻り値の型が変わる）: `snotra-core/src/indexer/colfile/tests.rs`（`write_engine`）・
  `snotra-core/src/indexer/cache/tests.rs`・`snotra-core/src/indexer/cache/tests/v11.rs`（golden の生成）
- `PERFORMANCE.md` — 「採用: 索引の列を `index.bin` のメモリマップで持つ（v11 の列ファイル・#1563）」の下へ、書き出しの
  ピークの前後を記録する節を足す。同じ #1563 の「測っていないもの」の「走査する再構築の一時のピーク」を、測った節を
  指す形に直す（走査そのもののピークは測っていないまま残す）

`SPEC.md` は変えない（挙動を変えない）。

## 実装の順序

1. 小さな誤り: kana の検査を直し、`assemble` の kana の `shrink_to_fit` を外す変異で赤になることを確かめる（Red は検知器の
   効き目の確認。今の実装では緑）。doc 2 か所を直す
2. `Backing` の口を足し、`colfile::write` を 1 本のバッファへ直接書く形にする。golden bytes のテストと colfile の
   壊れた入力のテストが通ることを確かめる
3. `save_columns_in` と `into_column_file_form` を、`Backing` をそのまま解析する形にする
4. 変更の前後のピークを測る（一時の計数アロケータの計測・スクラッチ・コミットしない）
5. `PERFORMANCE.md` に記録する

## 不変条件と異常系

- 線上表現は 1 バイトも変えない（ヘッダ・`built_at` の varint・詰め物・件数・目次・各列の位置と 8 バイト境界・メタの節）。
  golden bytes 2 つは「本体が空で末尾だけ」の列・4 件・`built_at` 1 通りしか覆わないので、**変更前の `write` の出力と
  バイト単位で突き合わせる一時の照合**を置く（下の「テスト方針」）
- 新しいバッファは **0 で初期化して確保する**（詰め物の 0 を初期化に任せる。未初期化だと詰め物が運で 0 になって golden を
  すり抜ける）。確保の大きさは目次から求めた総量ちょうど（`capacity == len` の語数）
- 書き込みは `&mut [u8]` への `copy_from_slice`（境界検査つき）で行い、**書き終えた位置が先に求めた総量と一致することを
  `assert_eq!` で確かめる**。大きさの計算と書き込みは、列の記述（各列の 2 片）を 1 本だけ持って共有する。ずれると
  起動中の `expect` で panic する経路（`save_columns_in`・`into_column_file_form`）なので、書いた直後の assert で落とす
- 保存に失敗したとき・マップか解析に失敗したときも、索引は書こうとした中身から組む（今と同じ）。そのとき写しを作らない
- `Bits::to_words` は語の列を所有で返す（本体を持たないときは末尾の語の複製）。大きさは件数 / 64 語で、ピークには効かない

## テスト方針と検証コマンド

- `cargo test -p snotra-core`（golden bytes・colfile の往復と壊れた入力・cache の保存と昇格・kana の検査）
- **変更前との一致の照合（一時・コミットしない）**: 変更前（origin/main）の `write` で、colfile/tests.rs の fixture（6,144 件・
  migemo の有無）・空の索引・解析し直した本体形の索引（本体と末尾が両方非空になる形を含む・PATH の末尾を足したもの）・
  件数 64 超のビット列・`built_at` を数通り（詰め物が 0 バイトになる varint 8 バイトを含む）のバイト列をスクラッチへ書き出し、
  変更後の `write` の出力と 1 バイトずつ比べる。撤去: PR を作る前にスクラッチごと消す
- 変異注入（委譲先）: 列の位置を 1 つずらす・詰め物を落とす・目次と本体の順を入れ替える → golden か往復のテストが赤。
  kana の `shrink_to_fit` を外す → kana の検査が赤
- ピークの前後は一時の計測（スクラッチ・コミットしない。PR を作る前に消す）。計数アロケータの計測を作り直し、
  変更前（origin/main）と変更後を同じ環境・同じ corpus（実 `index.bin` の**写し**を一時ディレクトリへ置いて読む。実ファイルは
  v10 で、起動すると昇格するので触らない）で測る。計数アロケータはマップを数えないので、マップできるボリューム（NTFS）で測る。
  **目標の数値**: `colfile::write` の区間の頂を +140.9 MiB から +25 MiB 前後（索引 77 + 正確な確保 77.19 − 入力 131）へ、
  全体のピークを `derive_columns` の頂（+60.5 MiB）へ
- 保存に失敗した経路の索引が、保存できた経路と同じ列のバイト列になることを確かめるテストを 1 本足す
- verify:tree のカテゴリは A と C（起動と走査の経路が `save_columns_in` を通る）

## SPEC.md・関連文書の更新

- `SPEC.md`: 変えない
- `PERFORMANCE.md`: 上のとおり
- `snotra-core/CLAUDE.md`: 変えない見込み（「IndexCache バージョン変更チェックリスト」の `write` の記述は役割の名指しで、
  戻り値の型に触れない）。実装の段で `prose:sweep` の結果を見て判断する

## 作業項目

- [x] kana の検査を直し、変異で赤になることを確かめる
- [x] `cache.rs` の doc を直す（`derived` の 2 か所と「所有バッファへ写して」の 2 か所）
- [x] 変更前の `write` の出力をスクラッチへ書き出す（一致の照合の材料）
- [x] `colfile::write` を 1 本のバッファへ直接書く形にし、変更前の出力と 1 バイトずつ一致することを確かめる
- [x] `save_columns_in` と `into_column_file_form` を `Backing` をそのまま解析する形にする
- [x] テストの呼び手を新しい戻り値に合わせ、保存に失敗した経路のテストを足す
- [x] 変更の前後のピークを測る
- [x] `PERFORMANCE.md` に記録する

## 未確定（実装前に潰す）

- [x] （裁定）範囲 — issue の 3 本の柱のうち、裏付けの取れた「書き出しのコピーを減らす」と小さな誤り 2 件だけを行う。
      問い: 「#1567 をこの 2 点（書き出しの改善と小さな誤りの修正）に絞って計画しますか？」 回答: 「2 点に絞って計画」。
      材料を 1 つの形にしない理由（製品の頻度で利得が小さく、旧版の分岐の観測点と追記の独立した検算役を失う）と、
      書き出して読み直す流れをやめない理由（「本体だけを読むほうが速い」に裏付けが無く、理由は表現の統一）は、
      PR 本文と issue に記録する
- [x] ピークの所在 — 測った（`research.md`「裏付け」）。全体のピークは `colfile::write` の区間（入力からの頂 +140.9 MiB）で、
      `derive_columns`（+60.5 MiB）より 80 MiB 高い
- [x] 書いたバイト列の再検証を省くか — 省かない。自分で書いたバイト列にも `colfile::parse` の全件検証を通す今の形を保つ
      （ピークには効かず、省くと「信頼済みの口」という新しい入口が要る）

## 承認

- [x] 承認済み — 2026-12-01 / 問い: "この計画で承認して実装へ進みますか？" / 回答: "承認して実装へ"

## セルフレビュー

- リスク: 高（`colfile::write` の戻り値を変える＝複数モジュール間のインターフェースの変更・永続化の書き出しに触れる）
- plan-review: 計画準拠の独立レビュー 1 体（範囲が人の裁定で決まっているので、計画を読ませる形）
- エージェント数: 1（3b の敵対的調査 1 体は別）
- 要対処: 5 件（新しいバッファを 0 で初期化・書き込みは境界検査つきで書き終えた位置を assert・golden だけでは同一性を保証できないので変更前の出力と突き合わせる一時の照合・ピークの目標を数値で書き変更前後を同じ環境で測る・「所有バッファへ写して」の doc 2 か所を足す）。すべて計画へ反映した
- 未検証: 変更前との一致とピークの予測値は実装の段で測る
- check スキル: /persistence-check の観点を独立レビューに渡した（版のバンプは不要＝線上表現を変えない。旧形式の読込は v10 の凍結バイト列のテストが既に守る。デコード失敗時の保全は変えない）
- 散文の全件列挙: 語 5 / 総件数 27 行 / ★未掲載 1（`snotra-core/src/columns/tests.rs` の `owned_from`＝残す口の呼び手で、変えない）/ ☆行未掲載 0
- R1 40a22801: verify:tree green（A・C・E・F）/ 委譲の所見 Low 5 件・Critical High なし。直したのは 3 件（本体と末尾の順を入れ替える変異 M5 が生き残った＝混在形の往復テストを足し、M5 で赤になることを確かめた〈赤の理由は解析の検証が拒むこと〉・unsafe を columns.rs の口〈`Backing::zeroed` / `bytes_mut`〉へ寄せて寿命を借用に結んだ・`LoadCacheResult.material` の doc の偽 2 件）。直さないもの 2 件（PERFORMANCE.md の表の精度・保存できた経路で所有バッファがマップの検証の間まで生きる〈変更前と同じで退行ではない〉）/ 変異 11 件のうち生存は M5 だけ → 上のテストで赤 / 実地の確かめは該当なし（打てる手順を述べない）
- R2 c1d999ea: verify:tree green（A・C・E・F）/ L1〜L3 は解消（M5 は新しいテストで赤〈解析の検証が拒む〉、マスクの列だけ入れ替える変異は同じテストの assert で赤）/ 新しい所見 Low 4 件: 直したのは 2 件（新しいテストの入力が本体と末尾の両方を持つことを assert・doc の「どの列も 2 片」の誤り）、言い回しの 2 件は直さない
- R3 4f9928aa: verify:tree green（A・E・F）/ N2・N3 は解消、入力の assert は末尾を足さない変異・本体を持たない形の変異のどちらでも自身の文面で赤 / 新しい所見は言い回しの 1 件（migemo 無効の周で kana の列は 2 片を持たない）で直さない
- 軸の違うレビュー: 該当なし — (1) 挙動を変える所見はすべて採った（退けたのは言い回しと精度、変更前と同じ寿命の件だけ）(2) 安全機構・回復機構を足していない (3) 規範・ADR の前提を変えていない
