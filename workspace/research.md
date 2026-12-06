# research — #1601 merge:pr がマージしたブランチから本体を main へ戻し、ローカルブランチを消す

## issue の要約

`merge:pr` は exit 0 の後に本体のローカル `main` を fast-forward する（#1528）が、本体が `main` に居なければ止まって案内するだけである。本体で作業したブランチをそのまま `/merge-pr` する日常の経路（PR #1600）では毎回止まる。マージした PR の head ブランチに本体が居るときだけ `main` へ切り替え、fast-forward し、ローカルの先端が PR の `headRefOid` と一致するときだけそのブランチを消す。

## 関連するファイル・シンボル

- `scripts/merge-pr.mjs`
  - `run`: マージ前に `gh pr view --json ...headRefName,headRefOid...` で `pr` を取る。exit 0 の後に `deps.cleanup(root, pr.headRefName)` → `deps.syncMain(root, mergeCommit)` の順で呼ぶ。どちらの失敗・例外も終了コードを変えない
  - `fastForwardMain(root, mergeCommit, exec = gitExec)`: 判定の順は symbolic-ref（detached／main 以外で止める）→ 追跡ファイルの変更 → `fetch origin main`（`FETCH_TIMEOUT_MS`）→ マージ commit が `origin/main` に含まれるか → 先行 → `occupiedPaths` → `merge --ff-only`。`{ ok, notes }` を返し投げない
  - `occupiedPaths(root, added, exec)`（非 export）: 新たに追跡されるパスと祖先を `lstat` で見て、HEAD で追跡していないもので塞がれていれば返す
  - `manualSyncCommand(root)`・`gitExec`・`realDeps`（`syncMain: fastForwardMain`）
  - 冒頭のコメント「構造で消している落とし穴」に #1528 の項がある
- `scripts/merge-pr.test.mjs`: `fake()` による `run` の配線テスト（`describe("run — マージ後に本体のローカル main を進める（#1528）")`、`f.syncs` に `{ root, mergeCommit, afterCleanup }` を記録）と、`ffRepos()`（bare の origin・seed・本体の clone）による `fastForwardMain` の実 git テスト
- `scripts/delete-merged-branch.mjs` の `deleteMergedBranch`: `-d` → `origin/main` の祖先なら `-D`。squash マージのブランチは祖先にならないので、今回の削除には使えない（理由を書いて別の判定を置く）
- `.claude/skills/merge-pr/SKILL.md`: 「3. 終了コードで次の一手が決まる」の exit 0 の行（片づけ・本体の main を進める・「本体の main を進めなかった」の扱い）
- `docs/build-commands.md`: `merge:pr` の書き込みの箇条（「マージと、exit 0 の後の本体のローカル `main` の fast-forward」）
- `docs/adr/ADR-squash-merge-issue-autoclose.md`: 凍結。触らない

## 再利用できる既存のパターン

- `fastForwardMain` の「止めたら理由と解消の操作を notes に返し、投げない」形と、`exec` 差し替えの口
- `occupiedPaths` の塞がれ判定（切り替えの前に、`HEAD` → ローカル `main` で新たに追跡されるパスへ当てる）
- `ffRepos()` の一時リポジトリ。head ブランチを作って push し、seed 側で squash 相当のコミットを main へ積めば再現できる
- `run` の片づけと同じく「失敗しても exit 0 のまま、notes を出す」

## 技術的な制約

- squash マージなので、head ブランチは `origin/main` の祖先にならない。`git branch -d` が通るかは upstream の追跡 ref（`origin/<head>`）が残っているかで日によって変わり（敵対的調査 4）、`deleteMergedBranch` も頼れない。そこで `-d` の成否に依らず、中身が失われないことは「ローカルの先端 == PR の `headRefOid`（GitHub がマージした sha）」で判定して `-D` する
- `git switch main` は、`main` が別の worktree で checkout されていれば拒む。ローカルの `main` が無いと、既定の DWIM で `origin/main` から作る。予測できる形にするため `--no-guess` を付け、無ければ止める
- `git switch` は未追跡・無視されたファイルを持ち越す。切り替え先で追跡されるパスを塞いでいれば、未追跡なら git が拒み、無視されたものは黙って上書きする（#1528 で `merge --ff-only` について実測した性質。`switch` も同じ checkout 機構）
- 追跡ファイルに変更があれば切り替えない（#1528 の「作業中の本体に触らない」）。`git switch` は重ならない変更なら持ち越して成功してしまうので、事前に止める
- 本体が別のブランチ・detached なら触らない（別のセッションの作業でありうる）。今の `fastForwardMain` の判定と案内をそのまま残す
- `git branch -D` は、どこかの worktree で checkout されているブランチを拒む（安全側）
- リモートの head ブランチはリポジトリ設定 `delete_branch_on_merge: true` でマージ後に消える。ローカルの upstream 追跡は消えたブランチを指したままでも、`-D` に支障はない
- 本体で走っているセッションのスキル・hook は、切り替えで `main` の版に変わる。#1528 の狙いと同じ向きである

## 敵対的調査（3b）の所見と採否

出力: `workspace/adversarial-1601.txt`（git 2.56.1.windows.1、使い捨てリポジトリで実測）。

- 壊せなかった: 1（無視されたファイルは `switch` が黙って上書きし、未追跡は拒む）・2（重ならない追跡ファイルの変更は持ち越して成功する。CRLF だけ・ステージ済みも同じで、`status --porcelain --untracked-files=no` がすべて拾う）・3（`--no-guess` は main が無ければ rc=128、main が別の worktree なら rc=128）・5（checkout 中のブランチへの `-D` は拒まれる）
- 壊せた 4（採る）: `-d` は `origin/<head>` が残っていれば通る。前提の文言を直した。計画の「先端 == headRefOid なら `-D`」は `-d` に依らないので変えない
- 壊せた 6（採る）: 本体の main の挙動を述べる散文の漏れ — `merge-pr.mjs` の冒頭コメント・`fastForwardMain` の doc・`syncHint`、`SKILL.md` の exit 3 の箇条、`merge-pr.test.mjs` の describe 見出しと `fake()` の既定値。計画の変更ファイルへ足す。`verify-tree.mjs` の `remove` と `clean-worktrees.mjs` は委譲先・孤児のブランチの片づけで、責務が違うので触らない
- A（採る）: 実運用の本体には古いローカル main がある。切り替えは「head → 古いローカル main」なので、`occupiedPaths` を `HEAD`→`origin/main` に当てても、古い main だけが追跡するパスを塞ぐ無視されたファイルを見逃す（E1f で上書きを実測）。→ 切り替えの前に `git fetch origin main:main` でローカル main を `origin/main` へ進める（head を checkout 中でも ff で成功し、先行していれば non-fast-forward で止まる・E8）。そのうえで塞がれ判定を `HEAD`→`main` に当てる
- B（採る・A で消える）: 切り替え後に ff が止まり古い main に残る経路は、fetch を切り替えの前に置くので無くなる。未解決 2 はこれで解消
- D（採らない・記録だけ）: head だけが持つディレクトリを cwd にするプロセスがあっても `switch` は成功し、空のディレクトリが残る。害は小さい
- E（記録）: `.githooks` に post-checkout は無い
- F（採る・既に計画の守り）: 大文字小文字を区別しない FS では `feat`/`Feat` が衝突しうる。fork の PR の headRefName が `main` でもありうる。先端 == headRefOid の一致と、headRefName が `main` なら何もしない判定で守る
- H（記録）: dirty の事前判定は持ち越しの形をすべて拾う

## 未解決の疑問（解消）

- 本体が既に main に居てローカルの head ブランチが残っているときに消すか → 範囲に入れない（issue の範囲は「マージしたブランチから戻る」経路。harness の worktree の経路ではブランチが worktree で checkout 中で、`-D` が拒むだけになる）
- ff が止まったときブランチを消すか → A で切り替えの前に main を進めるので、切り替えが済んだときは ff 済み。削除は切り替えの後、先端の一致だけで決める
- 関数の置き方 → 別の関数（`returnToMain`）にし、`run` が `syncMain` の前に呼ぶ。`fastForwardMain` の判定と案内は変えない（切り替えなかったときの経路をそのまま守る）

## 未解決の疑問（調査時点）

- 本体が既に `main` に居て、ローカルの head ブランチが残っている（harness の worktree で作業した、手で戻した）ときも消すか。判定（先端 == `headRefOid`、checkout 中なら git が拒む）は同じなので、範囲に入れるかだけの問題
- 切り替えは済んだが fast-forward が止まったとき（fetch の失敗など）でも、ブランチを消すか。消すかどうかはローカルの先端と `headRefOid` の一致だけで決まり、fast-forward の成否とは独立
- 関数を `fastForwardMain` の中へ足すか、別の関数（`returnToMain` など）にして `run` から順に呼ぶか
