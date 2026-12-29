# 調査: #1525 codex ラベルと skip-ci ラベルの要否

## issue の要約

- `codex` ラベルを残すか消すかを決め、`.github/labels.yml` をその決定どおりにする
- `skip-ci` ラベルの要否を決め、要らなければ `labels.yml` と参照箇所から消す

## 事実（2026-12-29 に実測。起点は origin/main 0d46db41）

1. `codex` ラベルは GitHub 上に既に無い（`gh label list`）。`labels.yml` にも無い。残す決定をしない限り、作業は要らない
2. `skip-ci` を貼った PR は 8 件で、最後のマージは 2026-07-18（#585）（`gh pr list --state all --label skip-ci`）
3. `skip-ci` を評価するのは、`.github/workflows/ci.yml` の node-check と rust-check の `if` の 2 か所だけである
4. 2 つの `if` は `github.event_name == 'push' || !contains(…'skip-ci')` で、`ci.yml` のトリガーは push（main）と pull_request（main）だけである。`if` を消した挙動は、ラベルの無い PR と main への push の現状と同じになる
5. `skip-ci` の出現は次の 5 ファイルである（`git grep -i -E 'skip-ci|skip_ci|skipci|skip-safe'`）
   - `.github/labels.yml`（定義）
   - `.github/workflows/ci.yml`（`if` 2 か所、governance-check と formal-check の前のコメント）
   - `docs/build-commands.md`（F 節の 1 行、対応表の 4 行、CI/CD メモの「`skip-ci` ラベルは、ジョブ単位で効く」と「`skip-ci` を貼ってよいのは…」の 2 項目）
   - `scripts/governance/checks/G-module-index.mjs`（doc の括弧書き 1 行）
   - `docs/adr/ADR-claude-code-ra-lsp-plugin-delivery.md`（却下の理由と残余の 2 か所）
6. `ci.yml` の `if` の文字列を読む検査・テストは無い（`scripts/`・`.claude/`・`.githooks/` を `ci\.yml` で grep）。対応表を読む `G-ci-table` は、コマンドと workflow 名を照合する
7. 文書だけの PR では、rust-check が `scripts/ci-rust-scope.mjs` の判定で早く終わる（#1508）。`skip-ci` で追加に省けるのは node-check だけである
8. `labels.yml` を変えて main へ入れると `label-sync.yml` が走り、SSOT に無い `skip-ci` ラベルを GitHub から消す。いまラベルを持つ PR 8 件と issue 4 件（#565・#566・#586・#589）からも外れる

## 敵対的調査の採否（`workspace/adversarial-1525.txt`）

- 採る: 事実 8 に issue 4 件が抜けていた（上へ反映）。事実 2 の「貼った PR」は「いまラベルを持つ PR」の意味である（#592 は貼った後に外した）
- 採る: `codex` は issue の起票後の Label Sync（run 45033190824）が消した。結論は変わらない
- 採る: 「CI は required status check ではない」は、消す項目の中にしか書かれていない。1 項目として残す
- 壊せなかった: 事実 3〜7 と制約 2 項目

## 制約

- ADR は書いた後に更新しない記録である（`AGENTS.md`「ドキュメント参照」）。上の ADR の 2 か所は、当時の判断の記録として残す
- `.github/workflows/**` と `scripts/**` はセーフティネットなので、マージは合意してから行う

## 未解決の疑問

なし。
