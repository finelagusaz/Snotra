# 計画: #1612 検索結果の wake を `RepaintScheduler` の gate の外へ出す

## 目的と受け入れ条件

孤立した打鍵で、結果がユーザーに見えるまでの時間を、検索の正味＋描画の分まで縮める。gate の刻み（60 Hz で 16.7 ms）への量子化を除く。

受け入れ条件:

1. 60 Hz・同じ器（`workspace/research.md`「変更前の 60 Hz の基準」）で、名前のクエリ（`o`・`d`・`e`・BS の 3 回目・`:`）の「results 描画」の p50 が 10 ms を下回る（基準は 17.7〜18.7 ms）。`c:\` は 39.2 ms から正味（約 17 ms）＋1 フレーム未満へ縮む
2. 迂回するのは、検索の完了の wake（main）と、snapshot の発行の wake（results）の 2 本だけ。ほかの wake と、ポインタ移動などの入力起因の要求は gate の内側に残る
3. 迂回の dispatch の後も gate を進める（後続の gated 要求は、迂回の時刻から下限間隔をあける）
4. 契約②の文書（`snotra-egui-runtime/CLAUDE.md`「配送の規律」・`repaint.rs` の `//!`）が、迂回を含めて真になる
5. 計測の結果を `PERFORMANCE.md` の #1612 の節に記録する

## 変更するファイル

- `snotra-egui-runtime/src/repaint.rs`:
  - `SchedulerMessage::Request` に `bypass_gate: bool` を足す。`WindowWaker::wake_bypassing_gate`（deadline は `Duration::ZERO` 固定）を新設する
  - worker ループの `pending` と `next_allowed` を、proxy を持たない純粋な状態機械 `DispatchSlot`（仮称）へ切り出す（plan-review R1）。予約は `Option<(Instant, bool)>` の 1 値で持ち、旗の落とし忘れを型で防ぐ（M3）。メソッドは `request(deadline, bypass_gate)`（deadline は早い方、旗は OR）・`target() -> Option<Instant>`（迂回なら deadline、そうでなければ `pace(deadline, next_allowed)`）・`dispatched(now, min_interval)`（予約を空にし、gate を `now + min_interval` へ進める）。worker ループは、この 3 つと proxy の送信だけを呼ぶ
  - `SNOTRA_EGUI_WAKE_SEND` の行に `bypass_gate=<bool>` を足す（plan-review R2。恒久の計測コードの一部として残す。撤去しない）
  - `//!`・`pace` の doc・ループ内のコメント（「Timeout 到達 = gate 通過」「次の dispatch は min_interval 以上あける」・R3-1）を、迂回を含めて真になる形へ直す。主語を「gate を迂回しない要求」に限る（M7）
  - テスト（下の「テスト方針」）
- `src-tauri/src/egui_shell/window_coordinator.rs`: `wake_main_bypassing_gate` と `wake_results_bypassing_gate` を新設する（doc に、迂回してよい条件＝数が入力の洪水に比例しないこと、を書く）
- `src-tauri/src/egui_shell/search_worker.rs`: `SearchMsg::Done` の送信後の `wake_main` を `wake_main_bypassing_gate` へ替える。`//!` の「起床は `wake_main` を使う」を直す（R3-3）
- `src-tauri/src/egui_shell/window_coordinator.rs` の `wake_results` の doc「呼び出しは main の update() 内 2 箇所」を、snapshot 差分の wake が迂回の関数へ移ったことに合わせて直す（R3-2）
- `snotra-egui-runtime/src/monitor.rs`: `//!` の「契約②『配送には下限間隔がある』」は文言の引用なので、狭めた後の文言に合わせる（R3-6）
- `src-tauri/src/egui_shell/view.rs`: `shared.publish(...)` が true のときの `wake_results` を `wake_results_bypassing_gate` へ替える
- `src-tauri/src/egui_shell/mod.rs`: 新設した関数の re-export（`wake_main` と同じ並び）
- `snotra-egui-runtime/CLAUDE.md`: 「配送の規律」の冒頭（保証の宣言）と「`min_interval` の変更は…下限間隔はフレーム上限で…」の項（R3-4）を直す。保証を「下限間隔を迂回しない要求の配送には下限間隔がある」へ狭め、迂回してよい条件（数が打鍵の速さに比例し、ポインタなどの入力の洪水に比例しないこと。前例は契約②の設計書の errata が受容した IME の `InvalidateRect`）と、単一スロットが変わらないことを書く。この文書は「gate」の語を使っていないので、「下限間隔」で書く（M6）
- `docs/architecture.md`: snotra-egui-runtime の段落の「下限間隔＝フレーム上限」に迂回の例外を添える。検索のシーケンス図の `SearchMsg::Done{seq} + wake_main` と `RowsSnapshot 発行 … + wake_results（変化したフレームだけ）` の 2 行を、迂回の関数名へ直す（クリック逆流の `wake_main` の行は gate の内側に残すので直さない）
- `PERFORMANCE.md`: #1612 の節に、60 Hz の基準と迂回の A/B を足す。同節の「60 Hz の機体では…見込みである（測っていない）」の行に実測への参照を添える。#1599 の節の「測っていないもの」の「結果を採り込むフレームは、その下限間隔で遅れうる」は現在形で偽になるので、#1612 の迂回への参照を添える（測った当時の記録は書き換えない）。#737 の節の「`RequestRedraw` の配送は…頭打ちになる」（R3-5）に、迂回の 2 本は除くことを添える（ポインタ移動中の回帰の判定基準は真のまま）。計測コードの一覧の `SNOTRA_EGUI_WAKE_TRACE` の行に `bypass_gate` を足す（R2）。#1612 の節の「測っていないもの」に、迂回の後 1 刻みの内に来る打鍵のフレームの遅れ（M5）を書く
- 直さないと判断したもの（prose:sweep の ★）: `src-tauri/CLAUDE.md` の「別ウィンドウや外部スレッドからは `wake_main` / `wake_results` を通す」（迂回の関数も同じ並びの wake で、規範の主張は真のまま）、`runtime.rs` の契約②のコメント（下限間隔の供給の話で、迂回を足しても真）、`scripts/smoke-egui.ps1` と `scripts/manual-smoke.ps1`（gate の内側に残す wake を指す）

## 実装の順序

1. `repaint.rs` の純粋核（`pace`）とメッセージ・worker ループ・`WindowWaker` を変え、ユニットテストを足す
2. `window_coordinator.rs` に 2 関数を足し、`search_worker.rs` だけを替える（main だけの版）。release ビルドを `bins/M1.exe` に写して 60 Hz で測る（研究の推論 4 の裏取り。作業項目として常に行う）
3. `view.rs` を替える（両方の版）。`bins/M2.exe` を 60 Hz で測る
4. 文書を直す
5. 検証（下記）

## 不変条件と異常系

- `WindowWaker` は mpsc の送信側だけを持つ（停止の不変条件）。迂回の要求も同じチャネルのメッセージなので、`SchedulerInner::drop` の Stop → join は変わらない
- 単一スロット（#711）: 迂回の dispatch も `pending.take()` で予約全体を空にする。迂回の旗も同時に落とす。迂回の要求が pending の後の deadline を飲み込むのは、既存の「より早い要求が割り込むと後の deadline は消える」と同じ
- 迂回の旗は、dispatch までに届いた gated 要求と畳まれても保つ（OR）。落とすのは dispatch のときだけ
- gate は迂回の dispatch でも進める（受け入れ条件 3）
- 迂回の数の上限: main は検索の完了の数（worker は要求を coalesce し、1 回の検索につき 1 回 wake する。追い越された検索も wake する）。results は snapshot（行・選択・世代・`input_idle`）が変わった main のフレームの数。↑↓ のリピート・`input_idle` の反転・Escape などの世代の進みでも出る。どれも打鍵の速さに比例し、ポインタ移動・ホバー・スクロール・キャレットの点滅では出ない（`ResultsShared::publish` の比較）
- gate を進める代償: 迂回の後、下限間隔の内に来た gated の要求（Unicode の打鍵のフレーム・debounce の再要求）は、迂回の時刻から下限間隔まで待つ。進めない場合は、下限間隔より短い間隔のフレームが迂回の数だけ増える。上限を保つ側を選ぶ
- hidden のウィンドウでは、迂回しても `RedrawRequested` は届かない（#697）。挙動は今と同じ
- proxy の送信失敗（イベントループ終了）では worker が抜ける。今と同じ

## テスト方針と検証コマンド

- ユニットテスト（`DispatchSlot`）:
  1. gated の要求だけなら、待ち先は今と同じ `max(deadline, gate)`（既存の `pace` のテストは残す）
  2. 迂回の要求は、gate より前でも deadline を待ち先にする
  3. 迂回の後に gated の要求が届いても旗は保たれる（OR）。gated の後に迂回が届いても迂回になる
  4. dispatch で予約と旗がともに空になり、その後の gated の要求は gate を待つ（旗が残らない）
  5. 迂回の dispatch でも gate は `now + min_interval` へ進む
- `wake_bypassing_gate` が `bypass_gate: true` の `Request` を送り、`wake` が `false` を送ること
- 変異注入（`/implement` の委譲先が行う）: 次の 4 点に 1 つずつ変異を当て、それぞれ対応するテストが assert で赤になること。(a) 待ち先で旗を無視する (b) 畳むときに旗を OR せず上書きする (c) dispatch で旗を落とさない (d) 迂回の dispatch で gate を進めない
- 実測: 60 Hz で基準（origin/main を release ビルドし直したもの。`bins/base.exe`）・M1・M2 を Unicode と VK の両方で 10 巡ずつ回し、`keys_agg3.py` で main 採り込みと results 描画を並べる。gate の上限が保たれていることは、`SNOTRA_EGUI_WAKE_SEND` の間隔のうち下限間隔より短いものを数え、それが迂回の dispatch（`bypass_gate=true` の `WAKE_SEND`）に限られることで確かめる。フレームが増える分（adversarial F3）は、1 打鍵あたりの main と results の `SNOTRA_EGUI_REPAINT` 行の数を基準・M2 で並べて記録する。M1 では、迂回した main のフレームの後に、scheduler を通らない results のフレームが出るか（adversarial F2）も見る
- `docs/build-commands.md`「変更後の検証チェックリスト」から、A（fmt・clippy・test・doc）と C（smoke:egui。表示経路の wake を変えるので）と E/F（`npm test`・`governance:check`）を実行する
- 実装の差分に `/race-check` と `/dry-check` を当てる

## SPEC.md・関連文書の更新

- `SPEC.md`: 不要（下限間隔・フレーム上限・gate は 0 件・adversarial F10）。ただし `SPEC.md` の性能目標「通常検索応答: 30ms未満（キー入力から候補更新）」がある。60 Hz の基準では `c:\` の results 描画が 39.2 ms で、これを超えていた。今回の変更は SPEC の記述へ近づける側であり、SPEC は変えない
- 上の「変更するファイル」の文書 3 つ

## 新しく導入する用語

- 「gate を迂回する wake」（`wake_bypassing_gate`）: gate は repaint.rs の既存の語（契約②の gate）。`docs/comment-guidelines.md`「言語（日英）」の判定で、gate は既存の識別子・コメントで使い続けている語なので (A) として扱い、迂回は標準の日本語なので説明は要らない。ほかのファイルに既にある語ではないので、glossary へは足さない

## 作業項目

### Phase 1 — runtime
- [x] `repaint.rs` の `DispatchSlot` の切り出しと worker ループの差し替え（挙動は gated のみで今と同じ）
- [x] `SchedulerMessage` の旗・`WindowWaker::wake_bypassing_gate`・`WAKE_SEND` の `bypass_gate` とテスト 1〜5

### Phase 2 — 呼び出し点と実測
- [x] `window_coordinator.rs` の 2 関数と `mod.rs` の re-export
- [x] `search_worker.rs` の差し替えと M1 の 60 Hz 実測
- [x] `view.rs` の差し替えと M2 の 60 Hz 実測

### Phase 3 — 文書
- [x] `snotra-egui-runtime/CLAUDE.md`・`repaint.rs` の `//!` とループ内のコメント・`monitor.rs` の `//!`・`search_worker.rs` の `//!`・`wake_results` の doc・`docs/architecture.md`
- [x] `PERFORMANCE.md` の #1612 の節

### Phase 4 — 検証
- [x] カテゴリ A・C・E/F
- [x] `/race-check` と `/dry-check`（race: 境界 3 つすべて安全。dry: 手書きの重複なし。symmetric: フラグの立て/落としと wake の 2 種は対称）

### 検証のラウンド
- ラウンド 1（`3d370f4e`）: verify:tree green（A・C・E・F）。委譲: 指摘 High 1・Low 3・⚠️ 3。変異 5 点（a〜e）はすべて assert で赤（生存 0）、範囲外の (f)（worker ループがフラグを常に false で渡す）は生存。実地: `WAKE_SEND` の行形式とコードが一致。High-1（「旗」→「フラグ」）・Low-1（`pending.take()` を名指す散文 2 か所）・Low-2（view.rs の「畳まれる」の条件）・Low-3（mod.rs の wake の列挙）を直した。⚠️-1（worker ループの配線はテストが無く (f) が生存）は、proxy が要るので単体では閉じず、60 Hz の実測で `bypass_gate=true` の `WAKE_SEND` を観測したことで代えた（PR の残したものへ）。⚠️-2（`*_bypassing_gate` の「だけが使う」）と ⚠️-3（PERFORMANCE の数値の再集計）は挙動を変えないので直さない
- ラウンド 2（`3d254d37`）: verify:tree green（A・C・E・F）。委譲: 前の 4 指摘のうち 3 件解消・Low-3 は一部。新しい指摘 Low 2（Low-A: runtime の CLAUDE.md の既存の「旗」と語が混在、Low-B: mod.rs の doc の「外部からの wake は `wake_results` を通る」が re-export を消したことで偽）。変異注入は該当なし（差分はコメント・doc・assert の文字列だけで、実行される式は変わらない。repaint のテスト 13 passed）。実地は該当なし（手順を述べない）。2 件とも直した
- ラウンド 3（`a9e37d0c`）: verify:tree green（A・C・E・F）。委譲: 指摘 0。変異注入・実地は該当なし（差分は Markdown の 1 語と doc 1 文）
- 軸の違うレビュー（立った条件: (3) 契約②の前提を狭めた。対象 `perf/result-wake-bypass-gate`）: `/code-review high` で nit 3。直した 2: `src-tauri/CLAUDE.md` の「`wake_main` / `wake_results` を通す」（`wake_results` は re-export を外したので、re-export の一覧を指す形へ）・`monitor.rs` の、どこにも無い文言を「」で引いていた引用。残した 1: worker ループのフラグの配線にテストが無い（委譲の ⚠️-1 と同じ。proxy が要り単体では閉じず、60 Hz の実測の `bypass_gate=true` で代えた）
- ラウンド 4（`107fa128`）: verify:tree green（A・C・E・F）。委譲: 指摘 0（直した 2 文はどちらも真、新しく偽になった文なし）。変異注入・実地は該当なし（差分は Markdown 1 文と `//!` 1 行）

## 未確定（実装前に潰す）

- [x] （裁定）gate を緩めるか、どの案で縮めるか — 2026-12-08 の会話。問い:「#1612 の『gate の外へ出す案を採るか』は、あなたの判断待ちです」。回答:「gate の外へ出す案で #1612 を進めて / いま60Hzにしてある」
- [x] 迂回の dispatch の後に gate を進めるか — 進める。進めないと、迂回の直後の gated 要求が下限間隔より短い間隔で dispatch され、#737 の上限が迂回の数だけ緩む。進めても、迂回そのものは遅れない
- [x] 迂回の旗と gated 要求が畳まれたとき — 旗を保つ。落とすと、迂回の要求の後に届いた gated 要求（たとえば `drive_results_window` の毎フレームの `wake_results`）が迂回を打ち消し、results 側の迂回が効かなくなる（view.rs では publish の wake の後に drive の wake が同じフレームで続く）
- [x] main だけの版で results の描画が縮まらないかを測るか — 測る（実装の順序 2）。どちらに出ても、view.rs の差し替えは行う。results の gate は、選択の移動など snapshot のほかの変化の表示も遅らせるからである。M1 の値は、results 側の迂回が要るかどうかの記録として `PERFORMANCE.md` に残す

## 承認

- [x] 承認済み — 2026-12-08 / 問い: "この計画で実装へ進めてよいですか？" / 回答: "承認して実装へ"

## セルフレビュー

- リスク: 高（worker・channel の変更・crate 間のインターフェースの新設）
- plan-review: 計画準拠の独立レビュー 1 体（会話での裁定が前提にあるため Step 2）。結果は `workspace/plan-review-gate-bypass.md`
- エージェント数: 2（3b の敵対的調査 1・plan-review 1）
- 要対処: 3 件を反映した。R1 = worker ループの状態を純粋な `DispatchSlot` へ切り出し、テスト 5 本と変異 4 点を足した。R2 = `WAKE_SEND` に `bypass_gate` を足した。R3 = 偽になる散文 6 か所を変更ファイルへ足した（architecture.md の 3 行は計画と一致）。軽微のうち M3（予約を 1 値で持つ）・M5（測っていないものに書く）・M6（CLAUDE.md は「下限間隔」で書く）・M7（主語を限る）を反映した。M1（迂回の dispatch が drive の gated 要求より先に出ると、results に刻みのフレームが 1 枚残る）は F3 のフレーム数の計測に含める
- 未検証: U2（旗を落とさない変異が実測で見えるか）は、ユニットテストの変異 (c) で代える。U5（契約②の原文）は aa370a74 の設計書を読み、契約②の名と、errata が IME の `InvalidateRect` を上限の対象外として受容していることを確かめた。U6 は `scripts/` に `WAKE_SEND` を読むものが無いことを grep で確かめた
- check スキル: なし（`/race-check` は実装の差分に当てる。`/dry-check` も同じ）
- 散文の全件列挙: 語 5 / 総件数 118 行 / ★未掲載 33（計画へ足した 0。`pace(` の偶然の一致が大半で、関係する ★ は plan-review R3 で足した） / ☆行未掲載 0
