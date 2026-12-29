# 計画: #1525 skip-ci ラベルを廃止する

## 目的と受け入れ条件

- `skip-ci` が `labels.yml` と参照箇所から消え、node-check と rust-check が PR と main への push で常に起動する
- `codex` は既に GitHub からも `labels.yml` からも無い。その状態を決定とし、変更しない
- `git grep -i -E 'skip-ci|skip-safe'` の残りが、`docs/adr/ADR-claude-code-ra-lsp-plugin-delivery.md` の 2 行だけになる（ADR は書いた後に更新しない記録なので残す）

## 変更するファイル

- `.github/labels.yml` — `skip-ci` の定義 3 行を消す
- `.github/workflows/ci.yml` — node-check と rust-check の `if` を消す。governance-check の前のコメントは「対象が文書なので `.md` だけの PR でも走らせる。paths フィルタを付けない理由」に、formal-check の前のコメントは「paths フィルタを付けない」に直す
- `docs/build-commands.md`
  - F 節の「skip-ci の対象外・常時実行」を「常時実行」にする
  - 対応表の `npm test`・`test:powershell`・`governance:check`・`formal:check` の行のトリガー列を「PR 自動」にする
  - 「`skip-ci` ラベルは、ジョブ単位で効く」と「`skip-ci` を貼ってよいのは…」の 2 項目を消し、今も真の事実だけを残す: 表の「PR 自動」は main への push を否定しないこと、CI は required status check ではなく、赤でも GitHub はマージを止めないこと
- `scripts/governance/checks/G-module-index.mjs` — doc の「（ただし `skip-ci` ラベルの付いた PR では走らない）」を消す

## 作業項目

- [x] 上の 4 ファイルを直す
- [x] `git grep` で残りが ADR だけであることを確かめる
- [x] `ci.yml` の差分が、`if` とコメントだけであることを確かめる

- [x] （レビューで判明）`docs/build-commands.md` の E 節に、`.claude/settings.json` もこのカテゴリに当たることを足す。消した項目にしか書かれていなかった

### ラウンドの記録

- ラウンド 1: 11007940 / ツール E・F green（警告: 手元の node_modules が lock より古い） / 指摘 3 件（Medium 1・Low 2）、直した 2 件（settings.json・merge:pr が止めること）、残した 1 件は挙動を変えない言い回し / 変異 7 件はすべて assert で赤、生き残り 0 / CI の job の起動は複製で回せない（PR で確かめる）
- ラウンド 2: ba9128b1 / ツール E・F green（警告は同じ） / 指摘 0 件、前回の 2 件は解消 / 変異 8 件はすべて assert で赤、生き残り 0 / 実地: 複製の settings.json と merge-pr.mjs を壊し、新しい 2 文の主張どおり赤になることを確認

## 不変条件と異常系

- ラベルの無い PR と main への push では、起動する job が今と変わらない
- rust-check の step 単位の判定（`steps.scope.outputs.rust`）には触らない
- 廃止後に誰かが `skip-ci` を貼っても（label-sync の前など）、何も省かれない。安全側である

## テスト方針

- `docs/build-commands.md`「変更後の検証チェックリスト」の E と F を実行する
- 新しいロジックは無いので、テストは足さない。`ci.yml` の動作は PR の CI で確かめる。ラベルの無い PR では効果が見えないので、この PR に `skip-ci` を貼った状態で node-check と rust-check が起動することを見る

## SPEC.md の更新

不要（製品の挙動は変わらない）。

## 未確定（実装前に潰す）

- [x] （裁定）`skip-ci` を廃止するか — 問い:「`skip-ci` を廃止する方針で、#1525 に着手してよろしいでしょうか？」（`codex` は消えたままでよければ作業は要らない、と添えた） / 回答:「1525 廃止で」

## セルフレビュー

- リスク: 高（CI とガバナンス文書を変える）
- plan-review: 独立レビュー1体（計画準拠。会話での裁定が前提にあるため Step 2）
- エージェント数: 1
- 要対処: 1 件（required status check の事実を残す。反映済み）。軽微 6 件のうち、コメントの理由・行の数え方・ラベルを貼った確認の 3 件を反映。「6 行」という数は写さない。ラベルが消えることは PR 本文に書く。表から「常時実行」が落ちることは対応しない（推論できる）
- 未検証: 変更後の CI の実挙動（PR で確かめる）
- check スキル: なし
- 散文の全件列挙: 語 3 / 総件数 19 行 / ★未掲載 0（計画へ足した 0） / ☆行未掲載 0（計画へ足した 0）

## 承認

- [x] 承認済み — 2026-12-29 / 問い: "**#1525**：`skip-ci` を `labels.yml`・`ci.yml`・関連文書から消します。CI の変更ですので、PR まで作り、マージは合意をいただいてからにします。（中略）この 2 件を、#1525、#943 の順に別々の PR で進めてよろしいでしょうか？" / 回答: "お願いしまーす"
