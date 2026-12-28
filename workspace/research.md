# 調査: issue #1696 拡張子ルールのパス条件にネットワークパスを入れると正しく効かない

## 要約

`ext:<拡張子>:<パス>` のパスが `\\server\share` のとき、ルールがどこでも効かないか、カンマ区切りの一部の拡張子がパス条件なしで効く。`SPEC.md` 18.2 は「指定パス配下の指定拡張子ファイルのみにマッチ」と定めるので、仕様に合わせるバグ修正である。

## 事実

1. 原因は `snotra-core/src/opener.rs` の `split_ext_and_path` で、`:` の直後が「英字 + `:` / `\` / `/`」のときだけパス条件の始まりと見なす。`\\srv`・`//srv` はこの形に当たらない
2. `split_ext_and_path` の呼び手は `extract_path_condition` と `normalize_opener_target` の 2 つである。`extract_ext_part` は `extract_path_condition` を通し、返ったパスの長さから拡張子の範囲を逆算する
3. 正規化（`normalize_opener_target`）は、パスと認識できなかった部分も拡張子として扱い、カンマで分けて並べ替える。`ext:txt,md:\\srv\share` は `ext:.md:\\srv\share,.txt` になる
4. Windows のファイル名に `:` は使えないので、正しい拡張子には現れない（打ち間違いの入力には現れうる）。最初の `:` が拡張子とパスの境目になる
5. フォルダのルール（`folder:`）は、`folder:` の後ろをすべてパスとして扱うので、ネットワークパスでも正しく効く
6. 正規化は読み込み時（`Config::apply_migrations` → `normalize_openers`）と、設定画面の保存時（`snotra-settings/src/app.rs`）に走る。読み込みで変わったときは `config.toml` に書き戻る
7. `target` を分解する製品コードは `opener.rs` のほかに、`snotra-settings/src/tabs/opener.rs`（`OpenerFields::from_rule_tool`・`format_target_label`）があり、どちらも `extract_path_condition` と `extract_ext_part` を通す
8. 保存された設定のうち、並べ替えで崩れておらず、パスにカンマも無いもの（`ext:.md:\\srv\share`）は、修正後に読むだけで正しく効く。`ext:.md:\\srv\share,.txt` は、パス条件が `\\srv\share,.txt` と読まれ、直らない
9. `config.toml` に形式の版は無い

## 再利用できるパターン

- `normalize_opener_target` の `split_once(':')`（種別と残りを分ける箇所）
- 保存済みの旧い綴りを `toml::from_str` → `apply_migrations` で読むテスト: `config/migrate/tests.rs` の `normalize_openers_composes_and_merges_rules_saved_before_composition`

## 技術的な制約

- `normalize_scan_path_key` は分離プロファイルの鍵と共有なので、触らない
- `snotra-settings` はロジックを持たない方針なので、修正とテストは `snotra-core` に置く

## 未解決の疑問

- なし（崩れた設定の扱いは、フィーネの裁定で決まった。計画の「未確定」を参照）

## 敵対的調査の所見と採否

- 採用 B1: パスにカンマがあると、保存の時点でパスが切れる（`\\srv\a,b` → `ext:.b,.md:\\srv\a`）。事実 8 を直し、計画に書いた。崩れた設定は移行しないという裁定の範囲で扱う
- 採用 B2: 拡張子の側に `:` のある打ち間違いは挙動が変わる。計画に書いた（保たない）
- 採用 B3・B4: パスが空・区切りだけの形が条件なしになる。フォルダのルールと同じ扱いとし、計画とテストに足した
- 採用 B5: テスト方針の「いまの扱いを固定する」の誤りを直した
- 壊せなかった項目: 事実 1・2・3・5・6・7・9、再利用のパターン、技術的な制約、`SPEC.md` の変更が不要であること、起動経路が同じ関数を通ること
- 範囲外: 割り当てドライブと `\\?\UNC\` の形のパスは、書かれた綴りのまま照合される（この変更の前後で同じ）
