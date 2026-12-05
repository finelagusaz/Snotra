# 計画: issue #1596 — 文字検索の打鍵ごとの最悪の場合を実 index.bin で測る

## 目的と受け入れ条件

文字検索の打鍵 1 回の最悪の場合を、実運用点のデータ（実 config・実 history を写した使い捨てのプロファイルで
建てた v12 の `index.bin`）で測る。最悪の場合がどのモード・クエリ・区間かを特定し、目標の候補を出す。

この PR の範囲は、計測・記録・目標の候補までである（裁定は下の未確定欄）。目標は、値を見た利用者が PR か issue で
決める。**この PR は #1596 を閉じない**（PR 本文は `Refs #1596` にする）。目標に届かないと決まったら、索引の案の比較は
別の issue にする。

受け入れ条件:

- `PERFORMANCE.md` に新しい節があり、日付・機体・規模（実際に読み込んだ件数）・版・標本数・コミットを添えた次の値を持つ
  - 層 1: `Engine::search` の正味（全件走査の打鍵）。モード 3 つ × クエリの種類（ASCII・かな・漢字・パス・migemo の
    ローマ字・ヒット 0 件）× PATH マージあり・なし。min・p50・p95・max
  - 層 1 の migemo 無効の対照（migemo 無効で建てたプロファイル）
  - 層 2: 実アプリで打鍵を注入したときの `egui_search:settled` の `since_key_us` と、`since_dispatch_us`。60 Hz と
    144 Hz の 1 フレームとの比
  - 最悪の場合（モード・クエリ・区間）と、目標の候補（60 Hz・144 Hz の両方）
- `snotra-core/tests/match_cost.rs` がかな・漢字・migemo のローマ字・ヒット 0 件のクエリを持ち、p95 と max を出す
- 実 `%APPDATA%\Snotra\index.bin` のハッシュが、作業の前後で変わらない

## 変更するファイル

- `snotra-core/tests/match_cost.rs`
  - `REAL_QUERIES` の**末尾に**足す（既存 12 本の順は保つ。過去の表と行を並べられるように）:
    `co`（kana「こ」が初めて生じる打鍵）・`kana`（「かな」）・`dokyu`（「どきゅ」）・`せってい`・`ドキュメント`・`設定`・
    `qqqq`（ヒット 0 件＝事前フィルタと走査の床）
  - `sample` の戻り値と `report` の出力に p95 と max を足す
  - `//!`「測らないもの」の kana の行を、今の実運用点（migemo 有効）に合わせて直す。足したクエリの種類と、kana クエリが
    生じるのはどのクエリか（ASCII が残るローマ字は生じない）を書く
  - `//!` に「使い捨てのプロファイルで測る手順」（`SNOTRA_CONFIG_DIR`・最初の実行は cache-miss で止まる）を 1 行足す
- `PERFORMANCE.md`: 新しい節「文字検索の打鍵ごとの最悪の場合（#1596・2026-12-05 計測・HAL9000）」
- `docs/build-commands.md`: `match_cost` を使い捨てのプロファイルで回す形をコマンドの節に足す（既にあれば足さない。
  実装時に該当の節を読んで決める）

## 実装の順序

### Phase 1 — 計測コード

- [x] `match_cost.rs` にクエリと p95・max を足し、`//!` を直す
- [x] `cargo build -p snotra-core --all-targets --release` と `cargo clippy -p snotra-core --all-targets` が通る

### Phase 2 — プロファイルの準備（実プロファイルに触らない）

- [x] 実 `%APPDATA%\Snotra\index.bin`・`config.toml`・`history.bin` の SHA-256 を記録する
- [x] scratchpad に `prof-on`（実 `config.toml` と `history.bin` の写し）と `prof-off`（同じ写しで
      `migemo_enabled = false` だけ変えたもの）を作る。ホットキーは実アプリと衝突しないもの（Alt+F12）へ替え、
      `auto_update` を切る
- [x] 各プロファイルで、空でない絶対パスの `SNOTRA_CONFIG_DIR` を渡して `match_cost` を 1 回回し、v12 を建てる
      （cache-miss の assert で止まるのは想定どおり）。2 回目が cache-hit になること、建った `index.bin` の先頭が
      `INDX` + 版 12 であることを確かめる。読み込んだ件数（PATH マージなし・あり）を記録する
- [x] 実 `%APPDATA%\Snotra` の 3 ファイルのハッシュが変わっていないことを確かめる

### Phase 3 — 層 1（`Engine::search` の正味）

- [x] `prof-on` で `match_cost` の `measure_match_cost_over_real_index` を 2 回、`prof-off` で 2 回、交互に回す
      （release・`--nocapture`。`verify:tree` と委譲を走らせていない間に回す）
- [x] `prof-on` で `path_query_cost` の `measure_path_query_frame_cost_at_operating_point` を 1 回回す
      （パスクエリの p99・max を `match_cost` の値と突き合わせる。区切りを含まない行は incremental になるので、
      最悪の場合には使わない）

### Phase 4 — 層 2（実アプリの打鍵 → 採り込み）

- [x] release の Snotra を `prof-on` と `SNOTRA_TRACE=1` で起動し、ホットキーで表示して、打鍵を注入する。間隔は
      孤立した打鍵（200 ms 以上）と、続けた打鍵（30 ms）の 2 通り。並びは `c`→`o`→`d`→`e`・BackSpace 2 回・
      `c`→`:`→`\`・Escape。各 10 巡
      - 注入と trace の読み取りは scratchpad の使い捨てのスクリプトで行い、`scripts/lib/SnotraSmoke.psm1` の
        `Start-SnotraProcess`・`Read-SnotraTraceEvents` を使う。**スクリプトはコミットしない**（撤去条件:
        計測を終えた時点で scratchpad ごと捨てる。手順は `PERFORMANCE.md` の節に書く）
- [x] `since_key_us`・`since_dispatch_us` の p50・p95・max を打鍵ごとに出し、層 1 の正味との差（worker の往復と
      フレームの待ち）を出す

### Phase 5 — 記録

- [x] `PERFORMANCE.md` に節を書く: 測定条件・層 1 の表・migemo の対照・層 2 の表・最悪の場合・目標の候補
      （60 Hz と 144 Hz の両方で「最悪の打鍵の `since_key_us` が N フレーム以内」の形）・測っていないもの
      （冷えた状態と hide 後は #1565 の記録を引く・フォルダの絞り込み・4〜8 コアの機体・描画と vsync の分）
- [x] 「100 倍」の要望への見立てを節に書く: 層 2 がフレームで量子化されるので、正味を縮めて減る見える遅れの上限
- [x] 必要なら `docs/build-commands.md` を直す — 直さない（`match_cost` の行と「別プロファイルで起動するための env ハッチ（`SNOTRA_CONFIG_DIR`）」が既にある）
- [x] `npm run governance:check` が通る

## 不変条件と異常系

- 実 `%APPDATA%\Snotra` のファイルを書き換えない。`SNOTRA_CONFIG_DIR` が空だと既定へ落ちるので、毎回、空でない
  絶対パスを渡し、ハッシュで前後を確かめる。変わっていたら、入っている v0.20.0 が全走査するだけで失うデータは
  無いが、作業を止めて利用者に報告する
- 実アプリの計測は前景の入力を注入するので、他の計測（`verify:tree` の smoke・委譲）と並走させない
- 出力にパスの原文を出さない（`match_cost` はダイジェストだけ）。`PERFORMANCE.md` にも利用者のファイル名を書かない
- 日をまたいで比べない。層 1 と層 2 は同日に取る

## テスト方針と検証コマンド

- `match_cost.rs` は `#[ignore]` の計測コードで、検知器ではない。変更後に build・clippy が通ること、`prof-on` で
  回して足したクエリの行と p95・max の列が出ることで確かめる
- 変更後の検証は `docs/build-commands.md`「変更後の検証チェックリスト」から A（Rust）と E・F（文書）を回す
- 変異注入は該当なしの見込み（足すのは計測コードと記録で、実行できる検知器に触れない）。委譲先に根拠を書かせる

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 変えない（挙動を変えない）
- `PERFORMANCE.md`: 節を足す
- `docs/build-commands.md`: 実装時に判断（上）

## 未確定（実装前に潰す）

- [x] （裁定）この PR の範囲 — AskUserQuestion「#1596 の範囲を決めたいです。…この PR をどこまでにしますか？」に
      「計測と目標の候補まで (推奨)」と回答。目標は値を見てから決める。索引の比較は届かなければ別の issue。
      この PR は #1596 を閉じない
- [x] （裁定）目標の基準の画面 — AskUserQuestion「利用者に見える遅れの目標は、どの画面を基準にしますか？」に
      「両方を記録」と回答。60 Hz と 144 Hz の両方で候補を出す
- [x] 区間の内訳を製品の計装で取るか — 取らない。代理で取る: ヒット 0 件のクエリ（走査の床）・migemo 無効の対照・
      `since_key_us` − 正味（worker とフレーム）。製品のコードに一時の計装を足すと撤去の作業が要り、目標の候補を
      出すにはこの粒度で足りる
- [x] `since_key_us` を利用者に見える指標と呼べるか — 呼べない（始点は打鍵を処理したフレーム、終点は描画の前）。
      「見える遅れの下限の代理」と書く（敵対的調査の所見）
- [x] 規模 — 784,020 件とは書かず、使い捨てのプロファイルで実際に読み込んだ件数を書く

## セルフレビュー

- リスク: 通常（計測コードと記録だけ。製品のコード・永続形式・`SPEC.md` に触れない）
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（3b の敵対的調査）
- 要対処: 敵対的調査の採った所見 9 件を計画へ反映（クエリの追加・p95/max・プロファイルの準備・migemo の対照の
  建て方・実プロファイルの保護・件数の記録・`since_key_us` の位置づけ・`path_query_cost` の使い方・
  `search_frame_cost` を最悪の測定に使わない）
- 未検証: 足すかな・漢字のクエリが実データで何件当たるか（Phase 3 で出る。0 件でも走査の費用は測れる）
- check スキル: なし（条件別チェックのトリガーのうち当たるのはガバナンス文書の変更だけで、`governance:check` を作業項目に置いた）
- 散文の全件列挙: 該当なし（通常リスク）

## 承認

- [x] 承認済み — 2026-12-05 / 問い: "計画は `C:\workspace\Snotra\workspace\plan.md` にございます。注釈を書き込んでいただくか、このまま承認をくださいませ。" / 回答: "承認する、実装に進んで"

## 実行記録

- ラウンド 1: アンカー fc396eca / verify:tree green（A・E・F）/ 指摘 11（High 2・Medium 4・Low 5）。挙動（読み手の判断）を変える 9 件を直した（kana クエリの列挙・`\bin\` の機序・目標の候補の範囲・残り 7 ms の機序の主張を弱めた・p95 の列・基準の sha・最悪の言い方・`SAMPLES` の doc・フォルダの引用）。訳語の「床」「最近傍順位」も直した。Low-2（フレームの数え方）は該当の文ごと消えた / 変異注入: 該当なし（`match_cost` は `#[ignore]` の計測コードで、値で赤にならない）/ 実地の確かめ: 19 本のクエリに `to_kana` を当てて kana クエリの有無を確かめた（`.exe`・`\bin\` にも生じる）
- ラウンド 2: アンカー bd3ebd97 / verify:tree green（A・E・F）/ ラウンド 1 の 11 件の解消を確認。新規 Low 7（⚠️ 4）。読み手の判断を変える 3 件を直した（kana クエリの条件に ASCII を足した・続けた打鍵の差を元データで 0〜4 ms に数え直した・7 ms の残りが減らないという断定を条件の形にした）。言い回しだけの 4 件（skips_name_match の条件の省略・見出しの範囲・Fuzzy の語・「下限」の 2 義）は直さない / 変異注入: 該当なし / 実地の確かめ: ラウンド 1 の to_kana の判定を新しい条件へ当て直した
- ラウンド 3: アンカー 1a93e8de / verify:tree green（A・E・F）/ 3 件の解消を確認・新規 0（⚠️ 1: 0〜4 ms の下端が系列で −0.4 ms。言い回しのみで直さない）/ 変異注入: 該当なし / 軸の違うレビュー: 該当なし（(1) 委譲の所見で退けたのは言い回しだけのもので、規則どおり捨てた (2) 安全機構・回復機構を足していない (3) 規範・ADR の前提を変えていない）
