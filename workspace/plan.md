# 計画: #1712 `/` を含むパスでもアイコンを出す

調査は `workspace/research.md`。

## 目的と受け入れ条件

`SHGetFileInfoW` が `/` を含むパスを受け付けないので、渡す前に区切りを `\` へそろえる。

1. `/` だけのパスと、`/` と `\` が混ざったパスで、`\` だけのパスと同じアイコンが取れる（ファイルとフォルダの両方）
2. 走査の根だけでなく、インスタントコマンドの `exe`・ツール選択の `exe`・ユーザーの `PATH`・フォルダ展開から来たパスにも効く（すべて `extract_icon_once` を通る）
3. `config.toml` の表記・`index.bin`・`icons.bin` の形式・アイコンのキーは変わらない

## 変更するファイル

- `src-tauri/src/icon.rs`
  - `resolve_to_full_path`: 区切りかドライブレターを含むパスを返す分岐で、`/` を `\` へ置き換えて返す。doc の「そのまま返す」を、区切りをそろえて返すことと理由（`SHGetFileInfoW` は `/` を含むパスで失敗する・#1712）へ書き換える
  - `mod tests`: `slash_separated_paths_are_passed_with_backslashes` と `slash_separated_paths_get_the_same_icon` を足す
  - `icon_extract_cost_probe`: 「バックスラッシュを要求する（indexer 由来の実パスと同形）」のコメント行を消す。根の綴りに `/` が残るので括弧の中は偽で、`extract_png` は変更後に `/` を受け付ける

`resolve_to_full_path` の呼び手は `extract_icon_once` だけである。関数は新設しない。既存の同じ置き換え（`compute_parent_dir`・`may_look_generic`・`normalize_scan_path_key` など）は小文字化や末尾の扱いが用途ごとに違うため、束ねない。

## 採らない案

- 設定を読むときにそろえる: `exe` と `PATH` を覆わず、`/` で書いている利用者に全走査 1 回と `config.toml` の書き換えを起こす。`compute_parent_dir` の前提（設定のパスは原表記を保持する）は、そのまま残る
- `std::path::absolute` を通す: `\` の重複や `..` も直るが、issue が求めない挙動まで変える

## 実装の順序

- [x] テスト 2 本を足し、どちらも assert で赤くなることを確かめる
- [x] `resolve_to_full_path` を直し、緑にする
- [x] `icon_extract_cost_probe` の偽になるコメント行を消す
- [x] 検証コマンドを通す

## 不変条件と異常系

- キーは変えない。置き換えた文字列を `extract_icon_once` の外へ出さない
- 裸の exe 名は、今までどおり `SearchPathW` で解決する。`/` を含むパスは今もこの解決へ回らず、判定は変わらない
- 実在しないパスは、今までどおり `ShellQueryFailed` で、再試行しない
- `\` の重複・`..` を含むパスの失敗は残る（範囲外）

## テスト方針

- `slash_separated_paths_are_passed_with_backslashes`: `resolve_to_full_path` の戻り値を比べる。シェルに依らないので CI でも検出する。入力は `C:/a/b.exe`・`C:/a\b.exe`・`//srv/share/b.exe`・`C:\a\b.exe`（変わらない）
- `slash_separated_paths_get_the_same_icon`（`#[ignore]` にしない）: 先に 1 回抽出して初回の取りこぼしを済ませ（`prime_icon_shell()` は `GENERIC_FOLDER` を埋めて隣のテストと競合するので呼ばない）、`std::env::current_exe()` のファイル（すべて `/`・最後の区切りだけ `\`）と親フォルダ（すべて `/`）で、`extract_png(<変えた綴り>).ok()` が `extract_png(<元の綴り>).ok()` と等しいことを assert する。シェルが絵を返さない環境（CI の runner に記録がある・#872）では両辺が `None` になり、何も検出しない。その分は上のテストが守る。ローカルでは Red で赤くなることが、絵が返っている証拠になる

| 境界 | 検証 |
|---|---|
| `/` だけ・混在 | 両方のテスト |
| フォルダ | 2 本目 |
| UNC を `/` で書く・`\` だけ | 1 本目 |

検証コマンド: `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A（`npm run verify:tree`）。

## 文書の更新

- 仕様: 不要。「3.4 アイコン」の記述に合わせるバグ修正で、区切りの制限は書かれていない
- `docs/`・`CLAUDE.md`: 不要

## 未確定（実装前に潰す）

- [x] 敵対的調査の所見 — 裁定済み。採否は `workspace/research.md`。CI で空振りしうる指摘を受け、置き換えの位置を `resolve_to_full_path` へ移し、文字列のテストを足した

## 承認

- [x] 自己承認 — 2027-01-02 / 仕様変更: なし — 仕様書を変更ファイルに含まない / 戻せない変更: なし — 永続形式とキーを変えない / 人の裁定: なし

## セルフレビュー

- リスク: 通常
- plan-review: 該当なし（通常リスク）
- エージェント数: 0
- 要対処: 0
- 未検証: CI の `cargo test` でシェルが絵を返すか（テスト方針に織り込み済み）
- check スキル: なし
- 散文の全件列挙: 該当なし（通常リスク）

## 検証の記録

- ラウンド 1: `8889e575` / `verify:tree` A・E・F 緑 / 指摘 Medium 1・Low 2（Critical・High 0）、直した 0 / 当てた変異 5 本のうち、規則と結線を壊す 4 本は検出、抽出が常に失敗する 1 本は 2 本とも緑（doc に書いた残余）/ 実地: `shell_icon` を直接呼び、`/` を含む実在の 6 入力が失敗し、修正後の `extract_png` ではすべて成功
- 残した所見: `SnotraSmoke.psm1` の「CI の runner では ShellQueryFailed(1008)」（#872）は、根を `/` で書いた治具で測ったもので、この不具合を runner の制約と読み違えた疑いがある。runner で `\` だけのパスを測っていないので確定しない。セーフティネットの変更になるため、この PR では直さない
