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
- 中身を失う削除をしない: `-D` は先端が `headRefOid` と同じか、その祖先のときだけ（R1-M1 で広げた）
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
  - (h) `git switch` と `git branch -D` の失敗は、`exec` を差し替えて起こす（R1-M3。先端の不一致の (d) では覆えない）
- `run` の配線: exit 0 で片づけの後・`syncMain` の前に呼ぶ、渡す引数、投げても exit 0、exit 1・2・3・dry-run では呼ばない、`realDeps.returnToMain === returnToMain`
- 変異注入: `/implement` の委譲先が行う（検知器 `merge-pr.test.mjs` を足すので該当あり）
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」の E（`npm test`）と F（`governance:check`）。Rust・UI・smoke は触らない

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 不要（開発ツールの挙動で、製品の仕様ではない）
- `docs/build-commands.md`・`SKILL.md`: 要（上の変更ファイル）
- ADR: 不要（`ADR-squash-merge-issue-autoclose` は凍結。今回の判断は #1528 の延長で、否定の知識は PR 本文に残す）

## 作業項目

### Phase 1 — returnToMain

- [x] `returnToMain` を no-op で置き、実 git テスト (a)〜(g) を書いて落ちることを確かめる
- [x] `returnToMain` を実装し、テストを通す

### Phase 2 — 配線と文書

- [x] `run` の配線・`realDeps`・`fake()`・配線のテスト
- [x] `merge-pr.mjs` の冒頭コメントと `fastForwardMain` の doc
- [x] `SKILL.md` の exit 0 の行
- [x] `docs/build-commands.md` の書き込みの箇条
- [x] 変更後の検証（E・F）を実行する — verify:tree `3730795a`: E（`npm test`）・F（`governance:check`）green

Step 3 ラウンド 1: アンカー `9f380cc7` / verify:tree green（E・F） / 委譲レビュー High 2・Medium 3・Low 4・⚠️ 5 / 直したもの: H2（main を進める前に止めたときの案内を `fetch origin main:main && switch main` にし、案内を逐語で打つ実 git テストを足す）・H1（造語を `occupiedPaths` の判定に）・M1（先端が PR の head の祖先なら消す。`rev-parse` の失敗を別の理由にする）・M2（`origin/<head>` を prune した構成のテスト）・M3（switch と `-D` の失敗を `exec` の差し替えで起こすテスト）・L2（関係のない未追跡ファイルを持ち越すテスト）・L4（計画の食い違い） / 直さないもの: L1・L3（言い回し・精度） / 変異注入 22 件: 赤 15・等価で生存 3（symbolic-ref の status 比較・`--no-guess`・diff の基準を origin/main に）・テストの穴で生存 4（M2・L2・M3 ×2、上で検知器を足した） / 実地の確かめ: 一時リポジトリで upstream 付きの head・リモートの head 削除・古いローカル main の構成（`origin/<head>` 残り・prune 済み・`fetch.prune=true`）で成功の経路を打ち、主張どおり。案内どおりに打つと古い main へ切り替わる害を実測（H2）

Step 3 ラウンド 2: アンカー `72e1b8aa` / verify:tree green（E・F） / 委譲レビュー Medium 2・Low 2・⚠️ 3。R1 の H1・H2・M1・M2・M3・L2・L4 は見つけた枠組み（案内の逐語の実地・変異）で解消 / 直したもの: M4（PR の head が手元に無く祖先判定が 128 のときにブランチを残すテスト）・M5（fetch の失敗と状態を読めないときの案内の逐語テスト）・L5（先端を読めないときのテスト） / 直さないもの: L6（`returnToMain` 単体での headRefOid の形の検証。呼び出し元の `run` が検証済み） / 変異注入 13 件: 赤 9・生存 4（M4・M5 ×2・L5。上で検知器を足した） / 実地の確かめ: 案内を cmd と pwsh で逐語に打ち、無視されたファイルが残ることを確認。headRefOid が手元に無い単体呼び出しは「判定できない」で残す側に倒れた

Step 3 ラウンド 3: アンカー `5d8964af` / verify:tree green（E・F） / 委譲レビュー 新しい指摘 0・⚠️ 2（switch の途中失敗の作業ツリー・fork の同名ブランチは未測定） / R2 の生存 4 件はすべて赤（rev-parse の分岐は素の変異が製品の TypeError で落ちたので、`-D` まで進む強い形を足して assert で赤を確認） / 実地の確かめ: 該当なし（テストだけの差分）

軸の違うレビュー: 立った条件 (1) L6 を主が退けた (2) 本体を守る判定を足した / 対象 `chore/merge-pr-return-main`（`/code-review high`） / 5 件・直した 4 件・残した 1 件 / 直したもの: fetch の後に止まったとき（マージ commit が無い・main に未反映・確かめられない）の案内も fetch から打たせる・exit 3 の案内と SKILL.md の exit 3 の箇条に head ブランチから戻る手順（fetch から）を足す・名前が同じだけで PR の head と祖先/子孫の関係に無いブランチには触らない（⚠️ fork の同名ブランチもこれで解消）・`returnToMain` が止まったら `fastForwardMain` を飛ばし、fetch を含まない案内を重ねない / 残したもの: マージ commit が手元に無いとき「確かめられない」と出る文言の精度（案内はどちらも時間を置いて打ち直すで同じ）

Step 3 ラウンド 4: アンカー `aa56f7e9` / verify:tree green（E・F） / 委譲レビュー Medium 1・Low 2・⚠️ 3。正常経路 3 通りと fork と同名の無関係な枝（共通の祖先あり）を実地で確認 / 直したもの: M6（分岐したマージ済みブランチは idle になり、続く `fastForwardMain` の「main に居ない」「detached」の案内が fetch を含まなかった → その案内に fetch から戻る手順を添える。本体は動かさない）・L7（マージ commit が取れない・確かめられないときの案内の逐語テスト） / 直さないもの: L8（JSDoc の精度） / 変異注入 10 件: 赤 7・等価で生存 1（`tip0.status` のガード）・テストの穴で生存 2（L7。上で検知器を足した） / 実地の確かめ: 一時リポジトリで正常経路 3 通り・fork と同名の枝・分岐したマージ済みブランチを打った

Step 3 ラウンド 5: アンカー `3730795a` / verify:tree green（E・F） / 委譲レビュー Low 1・⚠️ 2。M6 は分岐したマージ済みブランチで案内を cmd・pwsh で逐語に打ち、無視されたファイルが残ることを確認。L7 の生存 2 件は赤 / 直さないもの: L9（detached の案内だけ戻す変異が生存。今のコードは正しく、挙動を変えない） / 変異注入 5 件: 赤 4・生存 1（L9） / ⚠️ `manualSyncCommand` の `merge --ff-only` を人が手で打つ経路には `occupiedPaths` の判定が無い（#1528 以前からの性質で範囲外）

## セルフレビュー

- リスク: 高（`scripts/` と `.claude/skills/` のセーフティネット。本体の git を書き換える）
- plan-review: 独立レビュー1体（Step 2b の独立導出。issue に無い人の裁定は無いので 2b を選んだ）。委譲先は一度リポジトリルートへ grep を打ったが、`workspace/` の行は出力から除いて読んでいないと申告した
- エージェント数: 1（ほかに 3b の敵対的調査 1 体）
- 要対処: 1 件 — 導出との突き合わせ:
  - 導出 ∖ plan: 塞がれ判定を `HEAD`→`main` と `HEAD`→`origin/main` の和集合に当てる（6d・6e）→ 計画は切り替えの前に `fetch origin main:main` でローカル main を `origin/main` と同じにするので、和集合は `HEAD`→`main` 1 つに一致する。反映不要。ただしテスト (e) に「古いローカル main だけが追跡し `origin/main` が消したパス」の形も足す（fetch を外す変異で赤になる検知器として）
  - 導出 ∖ plan: 既存の `syncMain` の引数を変える案 → 別関数 `returnToMain` にするので既存の呼び出しと `toEqual` は変わらない。`fake()` の `returnToMain` の記録と配線のテストは計画にある
  - 導出 ∖ plan: 案内の文字列が hook に拒まれないか → 計画の案内は `git switch main` と退避の指示だけで、`pull` を含めない。hook のテストは `git switch main` を対象外と明示している（`pre-bash.test.mjs`）。反映不要
  - 判断の不一致: rev-parse と `-D` の間の窓を、期待値付きの `update-ref -d` で閉じる案 → 採らない。`update-ref -d` は `branch.<name>.*` の設定を残し、checkout 中の保護も通らない。窓はマージ直後の数ミリ秒で、本体の head ブランチは切り替え済み
  - 判断の不一致: 導出は SKILL.md の exit 3 の箇条を直さないと判断 → 合わせて計画から外した（軸の違うレビューの所見で、exit 3 の箇条にも戻る手順を足した）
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
