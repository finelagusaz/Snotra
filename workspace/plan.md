# 計画: #1007 runner の hotkey_register の外れ値を CI の全実行で突き止め、記録して閉じる

## 目的と受け入れ条件

CI の smoke の過去の全実行（`workspace/research.md`「一次データ」）から、runner の秒単位の外れ値がどこに住んでいたかを記録し、偽になった記述を直して #1007 を閉じる。製品の挙動は変えない。

受け入れ条件（issue 本文の 3 項目への答え。根拠は `workspace/research.md`「受け入れ条件への当てはめ」）:

1. `PERFORMANCE.md` の末尾に、独立した H2 として次を記録する（出所: 期間・runner・版の分類方法・実行数・標本数・抽出方法）
   - bench-startup の `post_main` / `hotkey_register` を #1454 を含む版と含まない版に分けた表と、外れ値が反復番号に散らばること（cold は無い）。#1454 後の 0 件は区間の外へ出ただけで裾が消えた証拠ではないこと、max は打ち切りのため下限であること
   - bench の 1 起動の壁時計（`Run k/7` 行の時刻差）を #1454 前・#1454 後 #1540 前・#1540 後の 3 群に分けた表
   - smoke-startup の `first_trace_ms` を #1540 を含む版と含まない版に分けた表と、境目を切る同日の 5 実行（PR の merge ref による群分けの混入の注を添える）
   - 住む区間の結論（`RegisterHotKey` 単体・Win32 初期化・配送待ちではなく、trace の書き込み〔1 行目に限らない〕。#1540 で消えた）と、測っていないもの（秒単位まで裾が伸びた機序・#1540 後に残る最大 511 ms の裾・`post_main` と `first_trace_ms` の約 4 倍の差の内訳）
   - smoke-egui の「起動→hotkey:registered 観測」は #1540 の後も外れ値が同じ頻度で残り、この記録では説明されないこと（`workspace/research.md`「C.」の表）
2. 起票時の「（#1007 で追う）」と、#1007 が答えた問いを未解決として書いている箇所を、新しい H2 を指す形へ直す
3. #1454 で偽になった「`hotkey_register` は送信後の setup の残りを含む」の現在形の記述を直す
4. PR 本文に `Closes #1007` を書く

## 変更するファイル

- `PERFORMANCE.md`:
  - 末尾へ H2「runner の起動の外れ値は trace の書き込みに住んでいた — smoke の全実行の集計（#1007）」（仮題）を足す。中身は受け入れ条件 1
  - 「1 回の 7 標本を運用点の記述として読まない（2 回の実行で像が変わった）」の末尾「（#1007 で追う）」を、新しい H2 を指す一文に替える（issue コメント 2 の指示）
  - 「runner での内訳 — 分散は `RegisterHotKey` に集中していた（2026-08-09・CI 実測・7 標本）」冒頭の blockquote（「後の実測（#1454）で…」）に、節の中の 2 つの現在形の読み（「`first_trace_ms` が測っていたのは起動ではなくホットキー登録だった」・「閾値を置くなら `hotkey_register` に対してだが」）も後の実測で外れたことを足し、新しい H2 を指す（独立導出 A6・A7。本文は当時の読みのまま残す）
  - 「計測コードが計測コードの欠陥を暴いた（配置ミス・実測で発覚）」の「代償として `hotkey_register` は『純粋な登録待ち』ではない」段落の末尾に、#1454 で区間の終端が platform スレッドの `RegisterHotKey` 直後になり、この代償は解けたことを一文で添える（段落は当時の記録として残す）
  - 「runner でも、区間の中身は trace の書き込みだった（2026-11-16・CI 実測・各 1 回・7 標本）」の「説明できないものも残る」の項に、新しい H2 で答えが出たことを一文で添える
- `src-tauri/src/main.rs` の `setup_hotkey_listener`: `startup::mark(startup::Phase::SetupRest)` の直前のコメントのうち「代償は受け入れる。…独立した anchor が要る」の段落を、今の事実へ書き直す（区間の終端は platform スレッドが `RegisterHotKey` から戻った時刻〔`startup::finish_at`〕なので、送信後の main スレッドの残りは区間の時間に入らず並走するだけ。その残りはどの区間でも測られない）。「マークは送信より前でなければならない」の段落は真なので残す
- `scripts/smoke-startup.ps1`: `first_trace_ms` のコメント「**起動レイテンシの分散はまだ原因未解明**であり」を、分散の出どころ（最初の trace 行の書き込み・#1540 で縮んだ）と `PERFORMANCE.md` の新しい H2 を指す形へ直す。数字を出し続ける理由（予算に触れる前に悪化を読む）は残す
- `scripts/bench-startup.ps1`: `.NOTES` の「このハーネスが答えるべき問いは…『`smoke-startup.ps1` が記録した 0.6〜8s の分散がどの区間に住むか』」を、分散そのものを観測対象にする理由は残したまま、その問いには答えが出たこと（新しい H2）が分かる形へ直す（独立導出 A9）
- `docs/build-commands.md`: smoke-startup の項の `first_trace_ms`「（分散の原因が未解明なので、…）」を同じ趣旨に直す
- `.github/workflows/smoke.yml`: "Measure startup timeline" の上のコメントのうち「原因未解明のまま」「まず分散の正体を掴んでから閾値を決めること——今は基準そのものが無い」を、正体が分かったこと（新しい H2）に合わせて直す。`continue-on-error` と、閾値を置くのは別の判断であることは残す

変えないもの（理由つき・照合の節ではない）は「不変条件と異常系」に書く。

## 実装の順序

1. 集計の数値を最終確認する（research.md の表と、scratchpad の集計を突き合わせる。`PERFORMANCE.md` へ写す値はここで確定）
2. `PERFORMANCE.md` の新しい H2 を書く
3. 既存の 3 か所（`PERFORMANCE.md`）を直す
4. `main.rs` のコメント、`smoke-startup.ps1`、`docs/build-commands.md`、`smoke.yml` を直す
5. 検証

## 不変条件と異常系

- 製品の挙動・スクリプトの挙動を変えない（コメントと文書だけ）。`git diff origin/main...HEAD` の Rust と PowerShell と YAML の差分がコメント行だけであることを目で確かめる
- 「歴史を述べて真のままの記述」は残す（`.claude/rules/governance-docs.md`「条項を足す・消す・移すとき」）。直すのは現在形で偽になった記述だけ
- 見出しを他の文書から参照している箇所を壊さない（既存の見出しは改名しない）
- `scripts/smoke-egui.ps1` の「この二極の原因は未解明」と `docs/build-commands.md` の `-StartupObserveTimeoutMs` の項は触らない。smoke-egui の外れ値は #1540 の後も残っており、この記録では答えが出ていない（`workspace/research.md`「C.」）
- 新しい H2 は文書の末尾に置く（`PERFORMANCE.md`「この文書へ記録するときの規約」・#1619）。open の PR #1620（節の並べ替え）と衝突しうる。実装の前に `git fetch` し、#1620 がマージ済みなら main を merge してから、見出し名で対象の節を引き直して書く。未マージなら、そのまま書く（後から入る側が衝突を解く）
- `scripts/` と `.github/workflows/` はセーフティネットなので、PR 本文の冒頭に「マージは合意してから」と書く（ルート `CLAUDE.md` 最重要ルール 2）

## テスト方針と検証コマンド

- コード・スクリプトの挙動は変えないので、新しいテストは書かない
- `docs/build-commands.md`「変更後の検証チェックリスト」のうち、文書とコメントの変更に当たるもの（`governance:check` など）を実行する。Rust はコメントだけの変更だが、`cargo fmt --check` と `cargo clippy`（`src-tauri`）を打つ
- 偽になった記述の残りを数える: `git grep -n "未解明"`・`git grep -n "純粋な登録待ち"`・`git grep -n "#1007"`・`git grep -n "first_trace_ms"` の全出現を読み、現在形で偽のものが残っていないことを確かめる

## `SPEC.md`・関連文書の更新

- `SPEC.md`: 変更しない（挙動を変えない）
- `docs/architecture.md`: 起動の計測に触れていないことを `git grep -n "hotkey_register\|first_trace_ms" docs/` で確かめる（研究時点で出現なし）

## 作業項目

### Phase 1 — 記録

- [x] smoke-egui の「起動→hotkey:registered 観測」の外れ値を追う issue を起票する（中身は `workspace/research.md`「C.」の表と、smoke-startup の `first_trace_ms` との対比。機序は未測定と書く）
- [x] 集計の数値を最終確認する
- [x] `PERFORMANCE.md` の末尾に新しい H2 を書く
- [x] `PERFORMANCE.md` の既存 4 か所に、新しい H2 への一文を添える

### Phase 2 — 偽になった記述

- [x] `src-tauri/src/main.rs` の `SetupRest` マーク直前のコメントを直す
- [x] `scripts/smoke-startup.ps1` の `first_trace_ms` のコメントを直す
- [x] `scripts/bench-startup.ps1` の `.NOTES` を直す
- [x] `docs/build-commands.md` の `first_trace_ms` の説明を直す
- [x] `.github/workflows/smoke.yml` の "Measure startup timeline" のコメントを直す

### Phase 3 — 検証

- [x] 検証チェックリストの該当カテゴリと grep による残りの数え上げを実行する
  - ラウンド 1（`0d8adc46`）: verify:tree green（A・E・F・warnings なし）。委譲レビュー High 3・Medium 1・Low 7。変異注入は該当なし（検知器のロジックを変えない。SnotraSmoke.Tests.ps1 が読む述語の一致数は両版で同数）。実地は保存済みの集計の再計算で全セル再現。直した: H1（「代償は #1454 で解けた」は誤り。終端は #1000 から platform の arm にあり、代償は実在しなかった。計画の受け入れ条件 3 の前提も同じ誤り）・H2（#1620・#1622 のマージで `PERFORMANCE.md` が衝突。main の版を採って変更を当て直した）・H3（「住んでいた」は直訳の造語。見出しを「生じていた」へ改名し参照 5 ファイルを直した）・M4（相関の値を消し、中央値の比較だけ残した）・L5〜L10（max の注・分位の方法・smoke-egui の頻度・混入の注・標本数・推定の調子）・L11（main.rs のコメントの列挙をやめた。トレイは platform スレッドで作る）。残した: なし
  - ラウンド 2（`303e2485`）: verify:tree green（A・E・F・warnings なし）。委譲レビューは前回の指摘の全件解消を同じ方法で測った。新規は Low 3（H1 の文に stderr 競合の留保が無い・差分外の `PERFORMANCE.md` に残る「住む」の写し・旧コミットの件名）で、いずれも言い回しなので直さない。変異注入は該当なし（同上）。実地は集計の再計算で全セル再現

## 未確定（実装前に潰す）

- [x] 敵対的調査（`workspace/adversarial-1007.txt`）の所見を research.md と本計画へ反映する — B1〜B6 をすべて採用（`workspace/research.md`「敵対的調査の採否」）。B1 は自分で再計算して同じ値を得た。計画には、壁時計の表・結論の弱め・打ち切りと merge ref の注・main.rs の「測られない」を足した。あわせて自分で smoke-egui の観測値を集計し、#1540 で消えていないことを見つけたので、smoke-egui の記述は触らないと決めた
- [x] （裁定）#1007 を「住む区間が分かった」で閉じるか、smoke-egui の外れ値をどう扱うか — 2026-12-08 の `AskUserQuestion`。問いは承認の行に逐語で引く。回答「承認・smoke-egui は別 issue に」。#1007 は閉じる。smoke-egui の外れ値は新しい issue に起票し、新しい H2 からその番号を指す（作業項目へ足した）

## 承認

- [x] 承認済み — 2026-12-08 / 問い: "#1007 の調査結果: CI の smoke の全実行（390 回）を集計したら、runner の秒単位の外れ値（最大 6.8 秒・起動の何回目かに関係なし＝cold ではない）は RegisterHotKey ではなく trace の書き込みにあり、#1540（trace 1 行を 1 回で書く）を境に消えていました。ただし smoke-egui の「起動→hotkey:registered 観測」の外れ値（最大 15 秒）は #1540 の後も残っており、説明できていません。計画（workspace/plan.md）は『PERFORMANCE.md に記録し、偽になったコメントと文書を 8 ファイルで直して、#1007 を閉じる』です。承認の基準のうち「人の裁定」が立ったため、ご判断をお願いします。この計画で進めますか？" / 回答: "承認・smoke-egui は別 issue に (Recommended)"

## セルフレビュー

- リスク: 高（`.github/workflows/smoke.yml` と `scripts/` のコメントを変える。挙動は変えない）
- plan-review: 独立導出 1 体（Step 2b）。結果は `workspace/plan-review-independent-1007.md`
- エージェント数: 2（3b の敵対的調査 1・独立導出 1）
- 要対処: 4 件を反映した。A6・A7 = 「runner での内訳」節の blockquote に 2 つの読みが外れたことを足す。A9 = `bench-startup.ps1` の `.NOTES` を変更ファイルへ足した。置き場所 = 規約どおり末尾に置き、open の #1620 との衝突の扱いを不変条件に書いた。導出の A1〜A5・A8 は計画と一致（A8 は計画どおり直す。受け入れ 3 は #1454 で満たされており、コメントだけが偽）。C（変えないもの）は計画と一致（smoke-egui・予算の値・日付つきの記録）
- 軽微: smoke-egui の外れ値を追う open issue が無い（#1007 を閉じると追跡先が消える）。裁定の問いに添えて扱いを問う。「未調停の反例」（`PERFORMANCE.md`「計測と受け入れ基準」）は新しい H2 と主題が近いが調停しない。書くときに矛盾しないことだけ見る
- 未検証: なし（「最初の trace 行は `hotkey:registered`」は敵対的調査が smoke のログ〔event_count=2〕で確かめた）
- check スキル: なし（挙動を変えないので `/state-check` などのトリガーに当たらない）
- 散文の全件列挙: 語 6 / 総件数 38 行 / ★未掲載 3（計画へ足した 0。3 件とも区間名の列挙・今も真の doc） / ☆行未掲載 0
