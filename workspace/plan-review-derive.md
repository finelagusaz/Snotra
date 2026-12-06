# issue #1601 の独立導出（計画レビュー用）

- 導出者: 独立導出サブエージェント（issue 本文とコードだけから導いた）
- `workspace/` の下のファイルは開いていない（このファイルを書いただけ）。**ただし制約違反が 1 回ある**: リポジトリルートから `grep -rn "#1528\|本体のローカル\|merge:pr" --include=*.md .` を打ち、grep は `workspace/` の下も走査した。出力は `grep -v "^./workspace/"` で除いたので、計画の中身は目にしていない（`.claude/worktrees/` の写しは出力に出たが、本体と同文の写しとして扱い判定には使っていない）
- 基準: ブランチ `chore/merge-pr-return-main`・HEAD `85bccfaa`。git の挙動は scratchpad の一時リポジトリ（`.../scratchpad/derive1601`・`derive1601b`）で実測した。git 2.56.1.windows.1

## 1. 変更するファイルとシンボル

### コード

| ファイル | シンボル | 変更 |
|---|---|---|
| `scripts/merge-pr.mjs` | `fastForwardMain`（:55） | 引数に PR の head（`headRefName`・`headRefOid`）を足し、「本体が head ブランチに居る」分岐を足す。改名するか、別関数（例: `returnToMain`）に分けて `fastForwardMain` を呼ぶかは選択（後述 4-1） |
| 同 | `occupiedPaths`（:116） | 追跡の基準の rev が `HEAD` 固定（:117 `ls-tree ... HEAD`）。切り替えの判定でも HEAD 基準のまま使えるので、引数は変えずに、渡す「追加パス」の集合だけを広げれば足りる（2-S8） |
| 同 | `manualSyncCommand`（:106） | main に居る前提のコマンド。切り替えの前で止まったときの案内には `git -C "<root>" switch main` を前置した版が要る（関数を足すか引数を足す） |
| 同 | `run`（:263）の `deps.syncMain(root, mergeCommit)`（:484） | `pr.headRefName`・`pr.headRefOid` を渡す。`pr` は :282 で既に両方を取っており、gh の追加呼び出しは不要 |
| 同 | `realDeps.syncMain`（:234） | 新関数に差し替えるなら付け替え |
| 同 | 冒頭コメント :26-27、`fastForwardMain` の doc :47-54、`run` 内コメント :481-482 | 「本体が main に居なければ止める」前提の記述を新しい挙動に合わせる |
| 同 | exit 3 の `syncHint`（:465） | 挙動は変えない（issue は exit 0 の後片づけだけ）。文言の「本体が main に居て」は exit 3 では今も正しいので触らない、が既定。触るなら任意 |

### テスト

| ファイル | 変更 |
|---|---|
| `scripts/merge-pr.test.mjs` `fake`（:73-76） | `syncMain` の記録に head の名前と sha を足す |
| 同 :166-170 の `toEqual([{ root, mergeCommit, afterCleanup }])` | 渡す引数が増えるので必ず直す（このテストは完全一致） |
| 同 `ffRepos`（:664） | root に head ブランチ（例 `feat/x`）を作り、その先端（= `headRefOid` 役）を返す口を足す。「main 側に追加されるパス」を作れる `change` はそのまま使える |
| 同 `describe("fastForwardMain ...")`（:687-920） | 既存の 2 引数呼び出し（`fastForwardMain(r.root, r.merge)`）が、head を渡さないとき今と同じに動くこと。新しい条件のテストを足す（3 章） |
| 同 :899-919 の `it.each`（git 失敗のスタブ） | 新しく呼ぶ git（`rev-parse --verify refs/heads/main`・`worktree list`・`switch`・`branch -D` など）を足す。`answers` の `symbolic-ref` を head ブランチにした版が要る |

### 挙動を述べる散文（全件探索の結果）

探し方（実際に打った範囲）: (1) `fastForwardMain|main に居な|main へ戻|#1528|fast-forward|merge --ff-only|ローカルブランチ|git switch main|branch -D` を `.claude/`（hooks・skills・rules・agents・worktrees を含む）に、(2) `fastForwardMain|main に居な|#1528|fast-forward|merge:pr` を `docs/` に、(3) `switch main|checkout main|ブランチを削除|ブランチは消|ブランチを残|本体の main|本体のローカル` を `.claude/skills` に、(4) `本体の main|本体のローカル|merge-pr|merge:pr` を `scripts/` の `*.{md,mjs,json}` に、(5) 上記 1 章冒頭の制約違反のルート grep（`*.md`、`workspace/` を出力から除外）、(6) 概念語 `マージ後|マージの後|マージしたら|マージ済みのブランチ|ローカルブランチ|ブランチがもう無` を `.claude/{skills,agents,rules}/**/*.md` と `docs/`（0 件／挙動の記述なし）。

| 場所 | 要否 |
|---|---|
| `.claude/skills/merge-pr/SKILL.md:38`（exit 0 の行。「意味」と「次の一手」の両列） | **要**（受け入れ条件）。意味の列に「head ブランチに居れば main へ切り替え、先端が head と一致すればブランチを消す」を足す。次の一手の列に「ブランチを残した」と出たときの手（理由を読み、要らなければ人が `git branch -D`）を足す |
| `.claude/skills/merge-pr/SKILL.md:59`（exit 3 の案内） | 不要（exit 3 の挙動は変わらない） |
| `docs/build-commands.md:261`「`merge:pr` は書き込み（マージと、exit 0 の後の本体のローカル `main` の fast-forward）を伴う」 | **要**。書き込みに「切り替え」と「ローカルの head ブランチの削除」が加わり、括弧内の列挙が偽になる（列挙をやめて `scripts/merge-pr.mjs` を指す形も可） |
| `docs/adr/ADR-squash-merge-issue-autoclose.md:32` | 不要（凍結。後片づけの記述なし） |
| `.claude/skills/implement/SKILL.md:194`（全文を読んだ） | 不要と判断（⚠️）。「マージの後は `merge:pr` が消す」は要約の話で不変。ロックで残った委譲先 worktree を「同じブランチの上で同じ `remove --delegate-tree` を打ち直して消す」「マージでブランチがもう無ければ…」は、新挙動で本体が main へ移り head ブランチが消える場合が日常になるが、後者の分岐が既にその状況を扱っているので偽にはならない。ただし「同じブランチの上で打ち直す」経路が日常では使えなくなる（本体はもう main に居る）ことを計画で 1 行確かめるとよい |
| `.claude/skills/implement/SKILL.md:42`（全文を読んだ） | 不要（`gh pr merge` の手打ち禁止の話） |
| `.claude/skills/deps-update/SKILL.md:27` | 不要（作業開始前の main 更新） |
| `RETROSPECTIVE.md:33` | 不要（歴史の記述） |
| `scripts/verify-tree.mjs:343`（`discardBranchArtifacts` の doc） | 不要 |
| `CLAUDE.md:16,51` | 不要（挙動の記述なし）。規範文書なので触らないのが望ましい |

`.claude/rules/safety-nets.md` のフロントマターの `paths` に `scripts/**` と `.claude/skills/**` がある（読んで確かめた）。よって `scripts/merge-pr.mjs`・テスト・`/merge-pr` の SKILL はセーフティネットの変更で、PR 本文冒頭に「マージは合意してから」が要る（ルート `CLAUDE.md`「最重要ルール」2）。`docs/build-commands.md` は対象外。

## 2. 判定の順序と止める条件

原則: **読みをすべて終えてから書く**（`run` 自身がマージ前に同じ原則を持つ。`scripts/merge-pr.mjs:275`）。切り替え（書き込み 1）の前に、fast-forward（書き込み 2）で止まる理由も全部確かめる。そうすれば「切り替えたが進めなかった」中途の状態は、git 自身の想定外の失敗だけに縮む。

issue の順序（1 切り替え → 2 ff → 3 削除）は書き込みの順序として守り、判定は前へ寄せる。

| 段 | 判定 | 止める条件と結果 | 根拠 |
|---|---|---|---|
| S1 | `symbolic-ref --quiet --short HEAD` | rc=1 → detached で止める／rc≠0,1 → 読めないで止める（既存 :63-65 のまま） | 既存 |
| S2 | 分岐: `cur === "main"` → 既存の ff 経路。`headRefName` が与えられ、`cur === headRefName` かつ `headRefName !== "main"` → 切り替え経路。それ以外 → 今と同じ「main に居ない」で止める | 別ブランチ（別セッションの作業でありうる）・head 未指定は今と同じ | issue 1。`headRefName === "main"`（フォークの main からの PR）で main を消さないガードが要る |
| S3 | `status --porcelain --untracked-files=no` が空 | 空でなければ止める（切り替えない）。stage だけの変更も拾う（実測 f: `M  a.txt`） | **重要**: `git switch` は重ならない追跡ファイルの変更を黙って持ち越して成功する（実測 g: rc=0 で main へ移り ` M a.txt` が付いてくる）。git の拒否には頼れない |
| S4 | （切り替え経路）`rev-parse --verify --quiet refs/heads/main` が在る | 無ければ止める | 実測 d: 素の `git switch main` は local main が無いと `origin/main` から黙って作る（DWIM）。`--no-guess` なら rc=128 で失敗。作ってよいかは判断点（4-4） |
| S5 | （切り替え経路）main が別の worktree で checkout されていない（`worktree list --porcelain` の `branch refs/heads/main`） | されていれば止める | 実測 c: `git switch main` は rc=128 `'main' is already used by worktree` で拒み、HEAD は変わらない。git の拒否でも安全だが、案内のために先に判定する方が良い |
| S6 | `fetch origin main`（timeout 付き） | 失敗で止める（切り替え前） | 既存 :72-73 を切り替えより前に置く |
| S7 | `mergeCommit` が `origin/main` の祖先 | null・祖先でない・判定不能で止める（切り替え前） | 既存 :75-78 |
| S8 | ローカル main と `origin/main` の関係。ff 経路は既存の「先行」判定（:80-84、HEAD 基準）。切り替え経路は `merge-base --is-ancestor refs/heads/main refs/remotes/origin/main` が rc=0 | 先行・分岐なら止める（切り替え前）。古い（祖先）なら通す——古い main は ff で進めるのが本旨 | 既存の判定は HEAD 基準なので、切り替え前は `main` を名指す必要がある。分岐は既存では `merge --ff-only` の失敗（:95-96）で拾っていたが、切り替え後にしか起きないので前へ寄せる |
| S9 | 塞がれるパス。追跡の基準は今の HEAD（head ブランチ）・ディスクは今の状態のまま、追加パスを `diff --name-only -z --no-renames --diff-filter=A HEAD main` ∪ `... HEAD origin/main` にして `occupiedPaths` に掛ける | 1 件でもあれば止める（切り替えない） | 実測 a: `git switch main` は main 側の追跡パスにある**無視された**ファイルを黙って上書きする（`mine` → `m`、rc=0）。未追跡（無視なし）なら git が拒む（実測 b）。実測（derive1601b）: head ブランチでディレクトリ `d/`、main でファイル `d` のとき、`d/` の中の無視されたファイル `d/cache` を switch が黙って消す——`occupiedPaths` は `d` を「ディレクトリが在る」として塞がれ扱いにするので拾える。和集合の理由: main にだけあり origin/main で消えるパスは、switch で一度書かれてから ff で消える（HEAD→origin/main だけ見ると漏れる）。origin/main で初めて足されるパスは HEAD→main だけ見ると漏れる |
| W1 | `git switch --no-guess main`（書き込み 1） | rc≠0 → 止める。失敗後に `symbolic-ref` と `status --porcelain` を読み直し、実際の状態（どのブランチに居るか・作業ツリーが中途か）を報告する | 事前の拒否（実測 b・c）では HEAD は変わらなかった。書き出し途中の失敗（Windows でファイルが掴まれているなど）は測っていないので、「変わっていない」とは断定しない |
| S10 | 切り替え後に `symbolic-ref` が `main` | 違えば止める | 防御 |
| W2 | `merge --ff-only origin/main`（書き込み 2、既存 :95） | 失敗 → 止める（このときは main に居る。案内は既存の `manualSyncCommand` で足りる）。削除へ進まない | issue「どこかで止まったら、その先は案内だけ」 |
| S11 | （切り替え経路・ff 成功後）`rev-parse --verify refs/heads/<head>` が `headRefOid` と一致 | 不一致 → 残し、理由（ローカルの先端と PR の head の sha 両方）を出す。読めない → 残して理由 | issue 3 |
| W3 | `git branch -D <head>`（書き込み 3） | 失敗 → 残し、git の stderr を出す | squash では `origin/main` の祖先にならない。ただし `-d` は upstream を基準にも使うので、upstream（`refs/remotes/origin/<head>`）が手元に残り先端と一致すれば通る（実測 derive1601c: `warning: ... merged to 'refs/remotes/origin/feat/x', but not yet merged to HEAD` で rc=0）。`deleteMergedBranch`（`scripts/delete-merged-branch.mjs:26`）は `-d` → `origin/main` の祖先なら `-D` なので、結果は upstream の残り方（fetch の prune の有無）次第になり、`headRefOid` との一致という issue の基準と一致しない（4-5） |

どの段で止まっても終了コードは 0 のまま（`run` :483-488 の構造をそのまま使う）。

### 本体の作業を失わないために確かめること（問いへの対応）

- **無視されたファイル**: S9。`git switch` も `merge --ff-only` も黙って上書き・削除する（実測 a・derive1601b、ff 側は既存テスト :789）。切り替えと ff の両方の書き込みを、切り替え前に 1 度で判定する
- **追跡ファイルの変更**: S3。git は重ならない変更を持ち越して成功するので（実測 g）、git の拒否に任せない
- **古いローカル main**: S8。祖先なら通す（これが本旨）。先行・分岐は切り替え前に止める。local main が無いときの DWIM 作成（実測 d）は S4 で止めるか `--no-guess` で抑える
- **別の worktree**: (i) main が別 worktree にある → S5（git も拒む・実測 c）。(ii) head ブランチが別 worktree にもある（`--ignore-other-worktrees` で作った場合のみ起こる）→ `branch -D` が rc=1 で拒む（実測 e）ので W3 の失敗として報告で足りる。(iii) ツールの worktree は `--detach`（`scripts/verify-tree.mjs:243,246`）で、しかも `cleanup` が先に消す（:474）ので、削除を妨げない。(iv) `merge:pr` を linked worktree から打っても `root` は本体（`mainRoot`、`scripts/verify-tree.mjs:118`）で、本体のブランチで判定する
- **squash マージでの削除の判定**: S11。基準は「ローカルの先端 === `headRefOid`」の sha の完全一致。`headRefOid` は GitHub がマージした head（`--match-head-commit` で当てた sha、:368）なので、一致すればローカルにしか無いコミットは無い。消した後の到達性（実測 derive1601c）: `branch -D` はそのブランチ自身の reflog（`.git/logs/refs/heads/<b>`）も消す。`HEAD` の reflog には先端が残り（`reflog --all` で 2 件）、`refs/remotes/origin/<b>` も prune されるまで残る。GitHub 側の `refs/pull/<N>/head` はサーバーにあり、手元の ref ではない（取り戻すには fetch が要る）。TOCTOU を消したいなら `git update-ref -d refs/heads/<b> <headRefOid>`（期待値付き削除）が使えるが、`branch.<b>.*` の設定が残る（4-6）

## 3. テストすべき条件

実 git の一時リポジトリ（`ffRepos` を拡張）で、各条件ごとに理由のメッセージまで assert する（`.claude/rules/safety-nets.md`「検出器のカバー範囲は、欠落のパターンごとに検算する」——同じ `ok: false` に複数の理由がある）。止めた条件では「本体の HEAD・現在のブランチ・ローカル main・head ブランチの sha・守るファイルの中身」が変わらないことを assert する。

受け入れ条件そのもの:
1. head ブランチに居て・きれい・先端 === headRefOid（ローカル main は古い）→ main に居て `HEAD === origin/main === merge`、`refs/heads/<head>` が消えている。notes に切り替え・進めた範囲・削除が出る
2. 別ブランチに居る → HEAD・ブランチ・main は不変、今と同じ「main に居ない」（既存 :706 を head 付きでも）
3. detached（head の sha で detached を含む）→ 不変
4. 追跡ファイルに変更（unstaged）→ 切り替えない・中身を守る。stage だけの変更も別ケース
5. 先端 !== headRefOid（ローカルにだけ 1 コミット多い）→ 切り替えと ff は行い、ブランチは残り先端も不変、理由に両 sha
6. 切り替えで塞がれるパス → 切り替えない:
   - 6a main 側の追跡パスに無視されたファイル（git は黙って上書き・実測 a）
   - 6b 同じ位置に無視されていない未追跡ファイル
   - 6c head ブランチのディレクトリが main ではファイルになり、中に無視されたファイル（git は黙って消す・derive1601b）
   - 6d origin/main で初めて足されるパスに無視されたファイル（切り替えは安全だが ff が上書きする。切り替え前に止まり、本体は head ブランチのまま）
   - 6e main にあり origin/main で消えるパスに無視されたファイル（和集合でしか拾えない）

issue の受け入れ条件の外で、導出から要るもの:
7. ローカル main が origin/main より先行 → 切り替えない
8. ローカル main が分岐 → 切り替えない（既存では ff 失敗で拾っていた）
9. ローカル main が無い → 切り替えず、`refs/heads/main` が作られていない（DWIM の回帰を縛る）
10. main が別の worktree で checkout 済み → 切り替えない
11. fetch 失敗・mergeCommit が null・origin/main に無い・不正 → 切り替えない（今の 4 ケースを切り替え経路でも）
12. `headRefName === "main"` で main に居る → 既存の ff 経路で、main を消さない
13. head を渡さない（既存の 2 引数呼び出し）→ 今と同じ挙動（既存テスト全件が緑のまま）
14. ff が切り替え後に失敗（スタブで `merge` だけ落とす）→ main に居て、ブランチは消さない、案内が出る
14b. `switch` が rc≠0（スタブ）→ 止め、読み直した実際のブランチと作業ツリーの状態を報告する（中途の失敗を「変わっていない」と言わない）
15. `branch -D` 失敗（スタブ、または `--ignore-other-worktrees` で head を別 worktree にも出す・実測 e）→ 残して stderr を出す、ok の扱いは仕様どおり
16. 新しく呼ぶ git の各失敗（`it.each` 拡張）→ 素通りせず止める
17. 止めたときの案内どおりに打てば、main・origin/main・ブランチ削除まで届く（既存 :840 の型）
18. `run` レベル: `syncMain` に `headRefName`・`headRefOid` が渡る（:169 の完全一致を更新）。exit 3・1・2・dry-run では呼ばれない（既存 :192-213 のまま）。どの結果でも exit 0

変異の確認（safety-nets.md「効いていることは、フォールトインジェクションで一度は実測する」）: S3・S4・S5・S8・S9（和集合の片側を落とす）・S11 をそれぞれ外す変異で、対応するテストだけが落ちることを確かめる。とくに S9 の片側（`HEAD main` だけ／`HEAD origin/main` だけ）を落とす変異が 6d・6e で赤になること。

## 4. 判断に迷った点

1. **関数の切り方**: `fastForwardMain` に分岐を足すか、切り替え用の関数を別に置いて内部で ff を共有するか。読みを全部前に寄せる（2 章）と、fetch・祖先・先行・塞がれ判定を切り替え前に行う必要があり、既存の `fastForwardMain` を「切り替え後にそのまま呼ぶ」形では読みが後ろに残る（切り替え後に止まる中途状態が増える）。共通の読みを関数に括り出し、判定基準の rev（`HEAD` か `refs/heads/main`）を引数にする形が素直と見る
2. **切り替え後に ff の判定をやり直す案**（切り替え前は HEAD→main だけ塞がれ判定し、切り替え後に既存の `fastForwardMain` をそのまま呼ぶ）も成り立つ。その場合 6e のパスは切り替えで一度書かれて上書きされる（ff 側の判定では既に失われている）ので、和集合は切り替え前に要る。issue の「切り替えの前にも…判定する（`occupiedPaths` と同じ考え方）」はこの形を想定しているかもしれないが、6d の扱い（切り替えてから ff で止まる＝本体が古い main に置かれる）が変わる。どちらでもデータは失わないが、6d の期待値が分かれる。計画で明示すべき
3. **削除を ff の成功に条件づけるか**: issue「どこかで止まったら、その先は案内だけ」を素直に読むと、ff で止まったら削除しない（14）。一方、削除の安全性は ff と独立（先端 === headRefOid だけで決まる）。前者を採った
4. **ローカル main が無いとき**: `origin/main` から作れば利便は上がるが、#1528 の「本体に触らない」方針からは止める側が自然。`--no-guess` は必須（実測 d: 付けないと黙って作る）
5. **`deleteMergedBranch` を使わない理由**: 基準が `-d`（HEAD か upstream）と `refs/remotes/origin/main` の祖先（`scripts/delete-merged-branch.mjs:27,33`）で、squash の head は祖先にならない。`-d` は upstream が残っていれば通る（実測）ので、消すかどうかが fetch の prune に左右され、「先端 === headRefOid」で決まらない。DRY 違反に見えるが、削除の基準（祖先 vs PR の head の sha）が別概念で、片方だけが変わる将来が挙がる。`/dry-check` のレビューで指摘されうるので、計画に理由を書いておく
6. **`branch -D` か `update-ref -d <ref> <old>`**: rev-parse と削除の間に別セッションがコミットする TOCTOU は理論上ある。`update-ref -d` は期待値付きで原子的だが、`branch.<b>.remote/merge` の設定を残す。本体が head ブランチに居ても、それが `merge:pr` を打ったセッションの作業だとは限らない（`merge:pr` は linked worktree からも打て、判定は常に本体で行う・2 章 (iv)）。本体で別のセッションが同じブランチにコミットする窓は残余リスクとして残る（窓は S11 の rev-parse から W3 までの数 ms）。`-D` か期待値付き `update-ref -d` かの採否は計画側に委ねる
7. **フォークの PR**: `headRefName` がフォーク側の名前で、ローカルに同名の無関係なブランチがありうる。切り替えは S3 できれいなことを確かめた後なので害は小さく、削除は sha の一致で守られる。`isCrossRepository` を取って切り替え経路から外すかは任意
8. **短縮名 `origin/main`**: 既存コード（:76・:81・:82・:87・:95）は短縮名を使う。同名のローカルブランチ `origin/main` があるとそちらへ解決される（`scripts/delete-merged-branch.mjs:17-18` のコメント）。新しく書く判定では `refs/remotes/origin/main` と `refs/heads/main` を使う方が良い。既存の短縮名を直すかは範囲外でよい
9. **`occupiedPaths` の偽陽性**: 追加パスがディレクトリとしてディスクに在るとき（6c の形）、中身が追跡ファイルだけでも塞がれ扱いになる。安全側の偽陽性で、まれ。現状維持でよい
10. **ok の扱い**: ブランチを残したとき `ok: false`（`deps.err` へ出す）にするか。main は進んだので主目的は達している。残したことに人の判断が要る（ローカルにだけあるコミット）ので err 側に出すのが読み手に親切。notes を分けて返す形も可
12. **案内のコマンドが hook に拒まれないか**: 止めたときの案内に `git -C "<root>" switch main` と `git branch -D <b>` を足す想定。`.claude/hooks/pre-bash.test.mjs` は `git switch main` を `discardsUncommitted` の対象外として明示し（:1267）、`git switch main && git pull` は `pullWithoutFfOnly` で止まる（:1209、`pull` の方が理由）。`pre-bash.mjs` を `branch.*-D|switch main|checkout main` で grep した範囲では `branch -D` を止める判定は無かった（:407 のコメントだけ）。全判定を読んだわけではないので、案内の文字列を hook の判定関数に通すテストを 1 本置くと確実（safety-nets.md「拒否メッセージの復帰手順が適用できない誤爆」）。案内は `pull` ではなく既存どおり `fetch && merge --ff-only` を使うこと
11. **exit 3 の案内（:465）**: 文言は「本体が main に居て」のまま正しい。ただし head ブランチに居る人には `switch main` が要ることを書き足すかは任意（issue の範囲外）
