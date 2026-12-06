# plan — #1601 merge:pr がマージしたブランチから本体を main へ戻し、ローカルブランチを消す

## 目的と受け入れ条件

`merge:pr` の exit 0 の後に、本体がマージした PR の head ブランチに居れば、本体を `main` へ戻して `origin/main` まで進め、ローカルの head ブランチを中身が失われないときだけ消す。それ以外の状態では、本体に触らない（今の `fastForwardMain` の判定と案内のまま）。

- AC1: 本体が head ブランチに居て、追跡ファイルに変更が無く、ローカルの先端が `headRefOid` と一致する → 本体は `main` に居て `origin/main` と一致し、ローカルの head ブランチは消えている
- AC2: 本体が別のブランチ・detached → 本体の HEAD・ブランチ・ローカル main は変わらない（`fastForwardMain` の今の案内）
- AC3: 追跡ファイルに変更がある → 切り替えない（ローカル main も進めない）
- AC4: ローカルの先端が `headRefOid` と違う → 切り替えと ff は行い、ブランチは残して理由を出す
- AC5: 切り替えで、無視されたファイル・未追跡のファイルが `main` の追跡パスを塞ぐ → 切り替えない
- AC6: ローカル main を `origin/main` へ進められない（fetch の失敗・ローカル main の先行・main が別の worktree で checkout 中）→ 切り替えない
- AC7: どの経路でも終了コードは 0 のまま。止めたら理由と解消の操作を出す
- AC8: `/merge-pr` と `docs/build-commands.md` が新しい挙動を述べる

## 変更するファイル

- `scripts/merge-pr.mjs`
  - 新設 `returnToMain(root, headRefName, headRefOid, mergeCommit, exec = gitExec)`: `{ ok, notes, switched }` を返し、投げない
  - `run`: exit 0 の片づけの後、`deps.returnToMain(root, pr.headRefName, pr.headRefOid, mergeCommit)` → `deps.syncMain(root, mergeCommit)` の順に呼ぶ。`returnToMain` の失敗・例外は終了コードを変えない
  - `realDeps` に `returnToMain` を足す
  - 冒頭のコメント「構造で消している落とし穴」に #1601 の項を足す。`fastForwardMain` の doc は、切り替えは `returnToMain` が先に行うことを一言足す
  - `syncHint`（exit 3 の案内）: 変えない（exit 3 では切り替えもしない。文は真のまま）
- `scripts/merge-pr.test.mjs`
  - `fake()` に `returnToMain` の既定（何もしない `{ ok: true, notes: [], switched: false }`）と呼び出しの記録を足す
  - `run` の配線のテスト（`describe("run — マージ後に本体を main へ戻す（#1601）")`）
  - `returnToMain` の実 git テスト（`ffRepos()` を head ブランチ付きに広げる）
- `.claude/skills/merge-pr/SKILL.md`: 「3. 終了コードで次の一手が決まる」の exit 0 の行（切り替えとブランチの削除、「戻さなかった」「ブランチを残した」と出たときの次の一手）（exit 3 の箇条は真のままなので触らない）
- `docs/build-commands.md`: `merge:pr` の書き込みの箇条に、本体の切り替えとローカルブランチの削除を足す

## returnToMain の判定の順序

1. `headRefName` が `main` なら何もしない（fork の PR など。`switched: false`、notes なし）
2. `symbolic-ref --quiet --short HEAD` が `headRefName` でなければ何もしない（notes なし。後の `fastForwardMain` が今の案内を出す）。読めなければ同じく何もしない
3. `status --porcelain --untracked-files=no` が空でなければ止める: 「本体の追跡ファイルに変更がある——main へ戻さなかった」。解消の操作「変更をコミットか退避してから `git switch main`」
4. `git fetch origin main:main`（`FETCH_TIMEOUT_MS`）。失敗なら止める（理由に stderr。ローカル main の先行は non-fast-forward、別の worktree の checkout も git が拒む）
5. `merge-base --is-ancestor <mergeCommit> refs/heads/main`。`mergeCommit` が無い・含まれない・判定できないなら止める（`fastForwardMain` の同じ判定と同じ文言の型）
6. 塞がれ判定: `diff --no-renames --name-only -z --diff-filter=A HEAD refs/heads/main` に `occupiedPaths` を当てる。塞がれていれば止める（名指したファイルを退避してから）
7. `git switch --no-guess main`。失敗なら止める（stderr）
8. ここで `switched: true`。`rev-parse refs/heads/<headRefName>` が `headRefOid` と一致すれば `git branch -D <headRefName>`。一致しなければ残して「ローカルにだけあるコミットがある」と出す。`-D` の失敗も残して stderr を出す。どちらも `ok` は true のまま（切り替えは済んだ）

止めたときは `switched: false` で、本体の HEAD・ブランチ・ローカル main を変えない（4 で fetch が成功して 5 以降で止まったときはローカル main だけ進んでいる。ff 相当で、`fastForwardMain` が行うのと同じ変化なので許す）。

## 不変条件と異常系

- 本体が head ブランチでないときは、`returnToMain` は git の書き込みを 1 つも打たない（2 で返る）
- 切り替えより前に止めたら、本体のブランチと作業ツリーは変わらない
- 中身を失う削除をしない: `-D` は先端 == `headRefOid` のときだけ
- 例外は `run` の try で受け、exit 0 のまま理由を出す

## 実装の順序

1. `returnToMain` をシグネチャだけ置き（no-op）、実 git テストを書いて落とす（Red）
2. 中身を書いて通す（Green）
3. `run` の配線と `fake()`、配線のテスト
4. コメント・`SKILL.md`・`docs/build-commands.md`

## テスト方針と検証コマンド

- 実 git（`ffRepos` を広げ、本体で head ブランチを作って push し、seed 側で squash 相当のコミットを main へ積む）で、AC ごとに理由（notes の文言）まで assert する（`.claude/rules/safety-nets.md`「テストも条件ごとに書く」）
  - (a) AC1: main に居て `origin/main` と一致、head ブランチが無い
  - (b) AC2: 別のブランチ・detached・`headRefName` が `main` → HEAD とすべての refs が不変、notes が空
  - (c) AC3: 追跡ファイルの変更 → ブランチと refs/heads/main が不変
  - (d) AC4: ローカルに余分なコミット → main に居るが head ブランチは残り、理由が出る
  - (e) AC5: `origin/main` が新たに追跡するパスを無視されたファイルが塞ぐ／ディレクトリがファイルに変わり、中に無視されたファイルがある／古いローカル main だけが追跡し `origin/main` が消したパスを無視されたファイルが占める（fetch で main を進めるので塞がれない＝切り替わってファイルが残る） → 前 2 つは切り替えず中身が不変、3 つ目は切り替わり中身が不変
  - (f) AC6: fetch の失敗（origin の URL を壊す）・ローカル main の先行・main が別の worktree で checkout 中 → 切り替えず、それぞれの理由
  - (g) mergeCommit が null・含まれない → 切り替えず理由
  - (h) 切り替え後の `-D` が通らない（head ブランチが別の worktree で checkout 中は 2 で弾かれるので、先端の不一致で代える）は (d) が覆う
- `run` の配線: exit 0 で片づけの後・`syncMain` の前に呼ぶ、渡す引数、投げても exit 0、exit 1・2・3・dry-run では呼ばない、`realDeps.returnToMain === returnToMain`
- 変異注入: `/implement` の委譲先が行う（検知器 `merge-pr.test.mjs` を足すので該当あり）
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」の E（`npm test`）と F（`governance:check`）。Rust・UI・smoke は触らない

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 不要（開発ツールの挙動で、製品の仕様ではない）
- `docs/build-commands.md`・`SKILL.md`: 要（上の変更ファイル）
- ADR: 不要（`ADR-squash-merge-issue-autoclose` は凍結。今回の判断は #1528 の延長で、否定の知識は PR 本文に残す）

## 作業項目

### Phase 1 — returnToMain

- [ ] `returnToMain` を no-op で置き、実 git テスト (a)〜(g) を書いて落ちることを確かめる
- [ ] `returnToMain` を実装し、テストを通す

### Phase 2 — 配線と文書

- [ ] `run` の配線・`realDeps`・`fake()`・配線のテスト
- [ ] `merge-pr.mjs` の冒頭コメントと `fastForwardMain` の doc
- [ ] `SKILL.md` の exit 0 の行と exit 3 の箇条
- [ ] `docs/build-commands.md` の書き込みの箇条
- [ ] 変更後の検証（E・F）を実行する

## セルフレビュー

- リスク: 高（`scripts/` と `.claude/skills/` のセーフティネット。本体の git を書き換える）
- plan-review: 独立レビュー1体（Step 2b の独立導出。issue に無い人の裁定は無いので 2b を選んだ）。委譲先は一度リポジトリルートへ grep を打ったが、`workspace/` の行は出力から除いて読んでいないと申告した
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 1 件 — 導出との突き合わせ:
  - 導出 ∖ plan: 塞がれ判定を `HEAD`→`main` と `HEAD`→`origin/main` の和集合に当てる（6d・6e）→ 計画は切り替えの前に `fetch origin main:main` でローカル main を `origin/main` と同じにするので、和集合は `HEAD`→`main` 1 つに一致する。反映不要。ただしテスト (e) に「古いローカル main だけが追跡し `origin/main` が消したパス」の形も足す（fetch を外す変異で赤になる検知器として）
  - 導出 ∖ plan: 既存の `syncMain` の引数を変える案 → 別関数 `returnToMain` にするので既存の呼び出しと `toEqual` は変わらない。`fake()` の `returnToMain` の記録と配線のテストは計画にある
  - 導出 ∖ plan: 案内の文字列が hook に拒まれないか → 計画の案内は `git switch main` と退避の指示だけで、`pull` を含めない。hook のテストは `git switch main` を対象外と明示している（`pre-bash.test.mjs`）。反映不要
  - 判断の不一致: rev-parse と `-D` の間の窓を、期待値付きの `update-ref -d` で閉じる案 → 採らない。`update-ref -d` は `branch.<name>.*` の設定を残し、checkout 中の保護も通らない。窓はマージ直後の数ミリ秒で、本体の head ブランチは切り替え済み
  - 判断の不一致: 導出は SKILL.md の exit 3 の箇条を直さないと判断 → 合わせて計画から外した
  - plan ∖ 導出: なし（変更ファイルの集合は一致）
- 未検証: 切り替えが途中で失敗したときの作業ツリーの状態（`git switch` は事前判定を通った後に失敗する経路を持つが、再現していない）。失敗したら stderr を出して止める
- check スキル: `/dry-check`（主が照合: 塞がれ判定は `occupiedPaths`、fetch の上限は `FETCH_TIMEOUT_MS`、git の呼び出しは `gitExec` を再利用する。ブランチの削除は `deleteMergedBranch` と目的が違う——squash では祖先判定が通らない——ので共有しない。理由を `returnToMain` の doc に書く）。`/symmetric-check`（切り替えに戻す経路は無いが、止めたときに本体を変えないことをテスト (b)(c)(e)(f)(g) が測る）
- 散文の全件列挙: 語 4 / 総件数 56 行 / ★未掲載 1（計画へ足した 0。`RETROSPECTIVE.md` の 1 行は歴史を述べて真のまま） / ☆行未掲載 0

## 未確定（実装前に潰す）

- [x] 本体が既に main に居てローカルの head ブランチが残る経路も消すか — 範囲に入れない（issue の範囲外。harness の worktree の経路ではブランチが checkout 中で `-D` が拒むだけになる）
- [x] 古いローカル main への切り替えで無視されたファイルが上書きされる（敵対的調査 A）— 切り替えの前に `git fetch origin main:main` でローカル main を進め、塞がれ判定を `HEAD`→`main` に当てる
- [x] `-d` / `deleteMergedBranch` を使うか — 使わない。`-d` の成否は `origin/<head>` の追跡 ref の残りで変わり、squash では祖先判定も通らない。先端 == `headRefOid` で `-D`

## 承認

- [x] 自己承認 — 2026-12-06 / 仕様変更: なし — `SPEC.md` を変更ファイルに含まない（開発ツールの挙動） / 戻せない変更: なし — 永続形式・識別子/キー形式に触れない / 人の裁定: なし
