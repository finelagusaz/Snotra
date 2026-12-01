# 計画: issue #1570 フォルダ展開でディレクトリを指すリンクをフォルダにする

## 目的と受け入れ条件

- フォルダ展開の列挙（`read_dir_entries`）で、ディレクトリを指すジャンクションとシンボリックリンクが `is_folder = true` になる
- 壊れたシンボリックリンクは `is_folder = false` のまま
- 実ディレクトリ・ファイルの判定は変わらない（既存テストが通る）
- コメントが std の事実（`DirEntry::metadata()` は列挙データから作られリンクを辿らない）に合う
- 検知器: `read_dir_entries_treats_junction_to_dir_as_folder`（CI でジャンクションを作れなければ落ちる）と `read_dir_entries_follows_dir_symlinks`（作れなければ抜ける）が Green。修正を外すと Red に戻る

## 変更するファイル

- `snotra-core/src/folder.rs` — `read_dir_entries` の `is_folder` の式とコメント、`mod tests` に検知器 2 本

## 実装の順序

1. 検知器 2 本（Red 確認済み）
2. `is_folder` を `meta` があれば `file_type().is_symlink()` のとき `path.is_dir()`、それ以外は `file_type().is_dir()`。`meta` が無ければ `path.is_dir()`（現行どおり）
3. コメントを書き直す（#1569 の `PERFORMANCE.md` の節は main に無いので指さない）

## 不変条件と異常系

- hidden/system の判定はリンク自身の属性のまま（変えない）
- 辿れないジャンクション（アクセス拒否の互換ジャンクションなど）は `path.is_dir()` の結果に従う。フォルダになり展開に失敗しても `SPEC.md` §6.6 のエラー行で受ける
- `is_folder` の値が変わる下流（1 段たどった）: `folder_entry_cmp` / `build_sort_keys`（フォルダ優先・展開回数）、`folder_nav.rs` の → のゲート、`activation.rs` の `resolve_tools(&path, is_folder)`（Enter / Shift+Enter のツール）と Shift+Enter の `enter_tool(path, is_folder, tools)`（`target_is_folder`）、`results_view.rs` の色。いずれもリンクを実フォルダと同じに扱う方向で、意図に合う

## テスト方針と検証コマンド

- `cargo test -p snotra-core --lib read_dir_entries_`（Red → Green）
- 修正を外して Red に戻ることを確かめる（変異は委譲先が行う）
- `docs/build-commands.md`「変更後の検証チェックリスト」カテゴリ A
- 画面: dev ビルドでジャンクションを → で展開できるかを見る。見られなければ PR に「未確認」と書く

## SPEC.md・関連文書

- `SPEC.md` は変えない（バグ修正。§6.1 の「フォルダ」にディレクトリを指すリンクが含まれるのは自然で、#115 の意図とも一致）
- `snotra-core/CLAUDE.md` のモジュール構成はファイルを足さないので変えない

## 作業項目

- [x] Phase 1: 検知器 2 本を `folder.rs` の `mod tests` に置き Red を確かめる
- [x] Phase 2: `read_dir_entries` の式とコメントを直し Green を確かめる
- [x] Phase 3: カテゴリ A の検証と、画面での確認（または未確認の明記）— A は R1・R2 とも green。画面は未確認（PR 本文に明記。→ のゲートが `is_folder` だけを読むことはコードで追跡済み）

### ラウンド記録

- R1 6518e59b: verify:tree green（A/E/F）/ 指摘 4（Medium⚠️ 1・Low 3）/ 直した 3（先の無いジャンクションの断言・ファイルへのシンボリックリンクの断言・`回帰テスト:` ラベル）、残した 1（assert 失敗時に temp が残る: 既存テストと同じ形で挙動に影響しない）/ 変異 8 本中 生存 2（M3 全部 `path.is_dir()` は意味論同一で想定どおり、M6 リンクなら `path.exists()` は今回の修正で検知へ）/ 実地の確かめ: 該当なし（差分は判定式とテストのみで手順・挙動を述べない）
- R2 06d9b7c5: verify:tree green（A/E/F）/ R1 の 3 件の解消を変異で確認（M4・M4b はジャンクションのテスト単独で検知、M6 は symlink テストで検知）/ 新しい指摘 1（Low⚠️: M6 を検知するのは symlink テストだけで CI で作れなければ抜ける。ジャンクションはファイルを指せないので移せず、修正の分岐はディレクトリへのリンクと同じ式なので残した）/ 生存 1（M3、意味論同一）/ 実地の確かめ: 該当なし
- 軸の違うレビュー: 該当なし（(1) 委譲の所見を主の独自裁定で退けていない（残した 2 件は委譲先も受容） (2) 安全機構・回復機構を足していない (3) 規範・ADR の前提を変えていない）

## 未確定（実装前に潰す）

- [x] `scan.rs` の同じパターンをこの issue で直すか — 直さない。索引は再帰するので辿ると循環・重複がありうり、事情が違う。issue #1570 本文に別件として記録済み

## 承認

- [x] 自己承認 — 2026-12-01 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない / 戻せない変更: なし — 永続形式・キー形式に触れない / 人の裁定: なし

## セルフレビュー

- リスク: 通常
- plan-review: 該当なし（通常リスク）
- エージェント数: 1（3b の敵対的調査）
- 要対処: 1 件（Shift+Enter の `target_is_folder` を下流の一覧へ足した）
- 未検証: 画面での確認は実装後
- check スキル: なし（値の出所の変更は下流 1 段の書き出しで代えた）
- 散文の全件列挙: 該当なし（通常リスク）
