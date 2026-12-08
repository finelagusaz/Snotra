# 調査: #1612 結果の wake を `RepaintScheduler` の gate の外へ出す

## issue の要約

孤立した打鍵で、結果の採り込み（`egui_search:settled` の `since_key_us`）が検索の正味より 0〜1 フレーム遅れる。#1615 で機序を記録した（`PERFORMANCE.md`「打鍵から採り込みまでが約 1 フレーム遅れる機序（#1612・2026-12-08 計測・HAL9000）」）。worker の結果の wake（`wake_main`）が `RepaintScheduler` の gate（前回 dispatch + 下限間隔）を待つためである。ユーザーは 2026-12-08 に、この wake を gate の外へ出す案で進めることを決めた（会話での裁定）。

## 変更前の 60 Hz の基準（2026-12-08・HAL9000・1,684,314 件・`bins/snotra.exe` = origin/main と製品コードが同じ版）

器は #1615 と同じ（使い捨てのプロファイル・`SendInput`・stderr はパイプ・10 巡）。「results 描画」は、settled の行より後の最初の `SNOTRA_EGUI_REPAINT window=results` の行の到着時刻を、`since_key` に足したもの（同じパイプの到着時刻の差）。

Unicode 注入（ms・p50 / max）:

| 打鍵 | main 採り込み | results 描画 |
|---|---|---|
| c（表示直後） | 17.1 / 17.6 | 21.6 / 23.3 |
| o | 16.9 / 17.6 | 17.8 / 18.5 |
| d | 17.2 / 17.5 | 18.0 / 18.3 |
| e | 17.0 / 17.8 | 17.7 / 18.5 |
| BS（1 回目） | 3.5 / 3.9 | 4.0 / 4.3 |
| BS（3 回目） | 17.2 / 17.7 | 18.0 / 18.4 |
| c | 17.0 / 17.5 | 21.6 / 22.7 |
| : | 17.3 / 17.5 | 18.7 / 19.0 |
| \ | 34.6 / 35.2 | 39.2 / 40.0 |

BS の行は、Unicode の巡でも `keybd_event` の VK で送っている（ハーネスの仕様）。そのため、WM_PAINT が早い検索を拾っている。VK 注入（up は 60 ms 後）では、`d`・`e`・BS の 1 回目の p50 が 2.6〜3.3 ms（subclass の `InvalidateRect` の WM_PAINT が拾う）、ほかは 17.1〜17.3 ms。144 Hz の #1615 の値（7.2〜7.5 ms・`c:\` 23.0 ms）に比べ、予想どおり 16.7 ms の刻みへ伸びた。

## 関連するファイル・シンボル

- `snotra-egui-runtime/src/repaint.rs`: `WindowWaker::wake` / `request`、`SchedulerMessage::Request { deadline }`、`pace(deadline, gate)`、worker ループの `pending: Option<Instant>` と `next_allowed`。dispatch で `pending.take()` し、`next_allowed = now + min_interval`
- `src-tauri/src/egui_shell/window_coordinator.rs`: `wake_main`、`wake_results`（どちらも `WindowWaker::wake`）、`drive_results_window`（可視中は毎 main フレーム `wake_results`・level-triggered）
- `src-tauri/src/egui_shell/search_worker.rs`: 検索を終えて `SearchMsg::Done` を送った直後に `wake_main`
- `src-tauri/src/egui_shell/view.rs`: `shared.publish(...)` が true（行・選択・世代・`input_idle` のどれかが変わった）なら `wake_results`（edge-triggered）
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs`: `drain_search` が `egui_search:settled` を出す
- `wake_main` のほかの呼び出し点（gate の内側に残す）: `mod.rs` の updater 完了・config/indexing の listener・show 後、`results_view.rs` のクリック逆流、`launcher_controller/updater_toast.rs` の install 失敗（adversarial F11 で補った。全 6 点）
- wake を経ずにフレームの中で採り込む経路（フォルダの列挙・launch の完了。`folder_nav.rs`・`activation.rs`・`results_view.rs` の `request_repaint`）は、今回の範囲の外にある

## 機序（#1615 で測ったもの＋今回の 60 Hz）

1. 打鍵のフレームは scheduler の dispatch（Unicode）か WM_PAINT（VK）で走る。前者は gate を進める
2. egui は入力のあったパスに追いフレームを要求し（`context.rs:579`）、それが gate の刻みで dispatch されて gate をさらに進める
3. worker の `wake_main` は gate が開くまで dispatch されない。採り込みは「正味より後の最初の gate の刻み」に寄る
4. results ウィンドウは別の scheduler を持つ。可視中は main のフレームごとに `wake_results` されるので、results の gate も打鍵のフレームとほぼ同じ時刻に進む。main だけを gate の外へ出すと、main は正味の直後に採り込むが、results の `wake_results` は results の gate（約 key + 1 フレーム）を待つ。そのため、表示（results の描画）は縮まらない見込みである（推論。実装の途中で main だけの版を測って確かめる）

## 再利用できる既存のパターン

- `pace` を純粋関数として切り出し、ユニットテストで固定している形。gate を迂回するかどうかも、同じ純粋関数の入力にできる
- `WindowWaker` は mpsc の送信側だけを持つ（停止の不変条件）。迂回の要求も同じチャネルのメッセージに載せれば、この不変条件は変わらない

## 技術的な制約

- 契約②（`snotra-egui-runtime/CLAUDE.md`「配送の規律」）: 「配送には下限間隔がある」。gate は要求 deadline を早めも取りこぼしもしない。迂回を足すと、この保証は「gate を迂回しない要求には」と範囲が狭まる。消費側の規範（armed の間は毎フレーム再要求する・`src-tauri/CLAUDE.md`）は、単一スロットと「要求はフレームを約束しない」から導かれており、迂回で変わらない
- #737 の目的はポインタ移動などの要求の洪水で配送を上限に抑えること。迂回の要求の数は、main 側は検索の完了の数（worker は要求を coalesce し、1 回の検索につき 1 回 wake）、results 側は snapshot が変わった main のフレームの数で抑えられる。どちらも入力の洪水（ポインタ移動）には比例しない
- 単一スロットの意味論（#711）: 迂回の dispatch も `pending.take()` で予約全体を空にする。より早い要求が割り込むと後の deadline は消える、という既存の性質と同じ
- hidden のウィンドウには `RedrawRequested` が届かない（#697）。迂回しても同じ
- SPEC.md は下限間隔に触れていない（grep で 0 件）。仕様変更ではない

## 未解決の疑問

- main だけ迂回した版で、results の描画が縮まらないことを実測で確かめるか（推論 4 の裏取り）
- 迂回の dispatch の後に gate を進めるか。進めないと、迂回の直後の gated 要求が下限間隔より短い間隔で dispatch されうる。進めると、迂回は「前倒し」になり、後続の gated 要求は迂回の時刻から数える
- 迂回の要求の後、dispatch より前に届いた gated 要求と畳まれたとき、迂回を保つか

（上の 3 つは `workspace/plan.md`「未確定」で決めた）

## 敵対的調査（3b）の所見と採否

全記録は `workspace/adversarial-1612.txt`。

- F1（main だけ迂回しても、Unicode の巡の results は gate を待つ）: 壊せなかった。採る。M1 の実測で確かめる
- F2 ⚠️（results には scheduler を通らないフレームがあり、VK の `d` などでは settled の 0.7 ms 後に results が描かれた）: 壊せた。採る。原因は特定していない。迂回した main のフレームの後にも出るなら、main だけでも縮む。M1 の実測で見る。結果によらず view.rs も替える理由は plan の未確定欄に書いた
- F3 ⚠️（両方迂回すると、迂回のフレームに加え、drive の gated な `wake_results` で gate の刻みのフレームが 1 枚ずつ残る）: 採る。1 打鍵あたりの main と results の REPAINT 行の数を、変更の前後で比べる項目を計画へ足した
- F4（迂回の数はポインタの洪水に比例しない）: 壊せなかった。ただし、上限を「検索の完了の数」とだけ書くのは言い過ぎだった。results 側は、↑↓ のリピート、`input_idle` の反転、世代の進みでも出る。いずれも打鍵の速さに比例する。計画の上限の記述をこの形にした
- F5（settled の後の最初の results の REPAINT は、新しい snapshot を描いたフレーム）: 壊せなかった。測り方の根拠に使う
- F6 ⚠️（REPAINT 行は present と DWM の合成より前。since_key の起点は打鍵のフレーム。孤立した打鍵だけを測る。最初の `c` は show の費用が支配的）: 採る。測っていないものとして記録する
- F7（config の前提は一致）: 壊せなかった
- F8（消費側の規範は変わらない。実装の注意: 迂回の印は deadline と別に持つ。`recv_timeout` の待ち先も迂回では gate を使わない。gate を進めると、迂回の後 16.7 ms 以内に来る Unicode の打鍵のフレームが遅れうる）: 採る。注意の 2 点はすでに計画にある。gate を進める選択の代償として、計画に書いた
- F9（単一スロットの意味論は変わらない）: 壊せなかった
- F10（SPEC は 0 件。文書の修正は要る）: 採る。plan の変更ファイルに、すでに載せていた。`runtime.rs` の契約②のコメント（下限間隔の供給の backstop）と `monitor.rs` の `//!` は、供給側の話で、迂回を足しても真のまま
- F11（`updater_toast.rs` の `wake_main` が呼び出し点の一覧から漏れていた。wake を経ない採り込みの経路が範囲の外にあることを書いていなかった）: 採る。上の一覧を直した
- F12（VK の記述の言い過ぎ。表の BS の行は VK の経路の値）: 採る。上の基準の節を直した。`bins/snotra.exe` の版の確かめは、計画の実測で origin/main から基準を作り直すことで置き換える
- F13 ⚠️（`context.rs:579` の因果は #1615 の記録による）: 記録の範囲で使う
- F14（実在）: 壊せなかった
- F15 ⚠️（API の形）: 別メソッド（`wake_bypassing_gate`）とし、呼び出し点は名前で選ぶ。型で守る機構は置かない（迂回は 2 点だけで、名前が呼び出し点に残る）
