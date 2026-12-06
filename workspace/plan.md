# 計画: issue #1599 — 検索 debounce の窓を 50 ms から 15 ms に縮める

調査と案の比較は `workspace/research.md`（「採る案」節）にある。

**この PR はセーフティネット（`scripts/smoke-egui.ps1`・`scripts/lib/SnotraTraceInvariants.psm1`。どちらもコメントだけ。`.claude/rules/safety-nets.md` の `paths` の `scripts/**`）のコメントに触れる。PR 本文の冒頭に「マージは合意してから」と書く（ルート `CLAUDE.md` 最重要ルール）。**

## 目的と受け入れ条件

続けた打鍵の、打鍵から結果の採り込みまでの遅れを縮める。案 B（interval を縮める）を採る。

- AC1: 続けた打鍵（名目 30 ms 間隔）のバーストの最後の打鍵の `since_key_us` の p50 が、名前のクエリで 40 ms 以下（前は約 58 ms）
- AC2: 孤立した打鍵（300 ms 間隔）の `since_key_us` が、同じセッションで取り直した A 側より悪くならない（p50 の差が A 側の標本の揺れに収まる）
- AC3: 打鍵中の CPU 時間の前後の差を `PERFORMANCE.md` に記録する。検索の発行の増分と、アイコン抽出の増分を分けて書く
- AC4: `SPEC.md` 840 行「検索の debounce をキャンセルして」が B でも真であることを確かめた（trailing も `cancel()` も残るので真。`SPEC.md` は変えない）
- AC5: 「走っている検索の残り＋新しい検索」の最悪の場合を測り、記録する（issue「やること 2」）

## 変更するファイル

- `src-tauri/src/egui_shell/launcher_controller.rs`
  - `new_search_debounce`: `Duration::from_millis(50)` → `Duration::from_millis(15)`。doc に理由（打鍵の間に disarm のフレームが走れば次の打鍵が leading になり、見える遅れが正味だけになる。HAL9000・144 Hz で測った・#1599）を 1〜2 文で足す。値そのものは doc に写さない
- `docs/architecture.md`: 177 行のシーケンス図「leading 発火 + 50ms arm」から値を外し、interval の正本（`LauncherController::new_search_debounce`）を指す形にする
- `scripts/smoke-egui.ps1`: 483 行のコメント `# debounce(50ms) の trailing を跨がせる` から値を外す（`Start-Sleep` の 120 ms はそのまま。15 ms でも跨ぐ）
- `scripts/lib/SnotraTraceInvariants.psm1`: H7 の注釈（「`Debouncer`（leading）がバースト中の再発火を抑えるのに対し実運用点の検索時間が debounce 幅と拮抗するため」）を、#1004 当時（interval 50 ms）の観察だと読める過去の形へ直す。interval を検索の正味より短くすると、現在形のままでは偽になりうる（独立導出で見つけた）。コメントだけで、判定は変えない
- 「連打中は icon worker を積まない」と書く 4 か所（`results_view.rs` の `RowsSnapshot::input_idle` の doc と 780 行のコメント、`view.rs` 1331 行のコメント、`launcher_controller.rs` の `is_search_armed` の doc）と、`icon_textures.rs` の `icon_gate_keeps_input_idle_semantics` の assert の文言: 「連打中」を「debounce が armed の間（最後の打鍵から interval）」の意味に直す。15 ms では 30 ms 間隔の打鍵の間に armed が下りるので、「連打中は積まない」は偽になる。assert の判定（`contains` の綴り）は変えない
- `PERFORMANCE.md`: 冒頭の「1. 待ち時間を潰す」の行「入力デバウンスは leading edge（初回は即時に発火）+ trailing 50ms である」から値を外し、interval の正本（`LauncherController::new_search_debounce`）を指す形にする（現在形の主張なので B で偽になる。`prose:sweep` で見つけた）。節「採用: 検索 debounce の窓を縮める（#1599）」を、節「文字検索の打鍵ごとの最悪の場合（#1596…）」の後に足す。測定条件・A/B の表・最悪の場合・CPU・測っていないものを書く。`docs/superpowers/specs/2026-08-10-search-worker-design.md` §4.6「debounce は維持する」の判断を見直したことも書く

## 実装の順序

1. 最小の再現: 下の「測定の手順」の A 側（`origin/main` の `950f1b77` の release）で、続けた打鍵の `since_key_us` が 50 ms を超えることを確かめる（Red に相当。値の変更なので単体テストでは表せない。理由は「テスト方針」）
2. interval を 15 ms にし、doc を足す
3. 写しの 2 か所（`docs/architecture.md`・`scripts/smoke-egui.ps1`）を直す
4. 測定。A と B を同じセッション・同じプロファイルで交互に測る
5. `PERFORMANCE.md` に記録する
6. 変更後の検証

## 不変条件と異常系

- trailing・leading・`cancel()`・armed の消費者（アイコンのゲート・Enter の flush・folder 突入・show の reset・`poll_search_debounce` の再要求）は、窓が短くなるだけで意味は変わらない
- `is_unsettled(armed)`: 発行済みの要求は `pending_seq` が覆い、trailing を待つ間は armed が覆う（15 ms）。Enter の flush の判定は今と同じ式で成り立つ
- 打鍵が leading になるのは、前の打鍵との間に `poll` が disarm するフレームが走ったときだけである（`view.rs` は入力処理が `poll_search_debounce` より先）。間のフレームは `request_repaint_after` の起床か worker の `wake_main` で、どちらも `snotra-egui-runtime/src/repaint.rs` の配送の下限間隔（前回の scheduler の配送＋リフレッシュレートの 1 周期）で遅れうる。打鍵のフレーム（OS の入力が起こす）はこの基準を進めない。leading に落ちなかった打鍵は trailing（15 ms＋正味）で出る
- アイコンのゲート: 15 ms より間の空いた打鍵の間にアイコン抽出が積まれうる（今はバースト中に 0 回）。正しさには関わらない（perf のヒューリスティック・`RowsSnapshot::input_idle` の doc）。抽出は engine lock を経ない（`commands/icon.rs` の錠だけ）
- worker: 打鍵ごとに発行が増える。`coalesce` が溜まった要求を最後の 1 つに畳むので、同時に走る検索は 1 つまで。H7（失効した seq の採り込み）の検査はそのまま効く

## 測定の手順（#1596 の層 2 と同じ器）

使い捨ての足場は、作るときに撤去まで決めておく（Phase 2 の最後の項目で削除する）。

- 器: HAL9000（`hostname` で確かめる）・release・`SNOTRA_CONFIG_DIR` に実 `config.toml` と `history.bin` を写したプロファイル（ホットキーは Alt+F12、`auto_update` は無効）・v12 の `index.bin` を建てる。置き場所は scratchpad
- 実 `%APPDATA%\Snotra` の `index.bin`・`config.toml`・`history.bin` の SHA-256 を、作業の前後で比べる
- 注入: 使い捨ての PowerShell を scratchpad に書く（`scripts/lib/SnotraSmoke.psm1` の `Send-SnotraUnicodeText`、BackSpace は `Send-KeyTap` 相当）。コミットしない
- 打ち方と打鍵の列（#1596 と同じ: 表示 → `c` `o` `d` `e` → BackSpace ×2 → `c:\` → Escape）。10 巡
  - 孤立: 300 ms 間隔
  - 続けた打鍵: 名目 30 ms 間隔
  - 最悪の場合: 名目 20 ms 間隔（打鍵間隔が 15 ms を超え、`c:\` の正味 16〜23 ms より短い帯。走っている検索の残り＋新しい検索が出る）。名目 10 ms 間隔（15 ms 未満で trailing に落ちる帯）も 1 系列打つ
- 値: `SNOTRA_TRACE=1` で `egui_search:settled` の `since_key_us`。続けた打鍵は、バーストの最後の打鍵の `settled` の p50 / max を主に、全打鍵の p50 を併記する。実の打鍵間隔は `egui_input:changed` の `ts_ms` の差から出し、名目と併記する。発行数は `dispatch_seq` の差で数え、`egui_search:dropped` の `reason="seq"` の件数も数える。各打鍵の leading / trailing は `since_key_us − since_dispatch_us` で分ける
- CPU: trace を切った別の走り（`SNOTRA_TRACE` 無し）で、打鍵の列の前後の `TotalProcessorTime` の差。A/B を交互に 3 回以上。アイコン抽出の増分を分けるため、使い捨てプロファイルの `show_icons = false` の走りも A/B で取る（アイコンの要求を数える trace は無い。`git grep -n '"egui_icon'` で確かめた）
- 記録に書く「測っていないもの」: 60 Hz の機体（配送の下限間隔が 16.7 ms になり、leading に落ちる率が変わりうる）・Fuzzy の利用者の CPU（Substring だけで測る）・結果のフレームが配送の下限間隔で次の打鍵のフレームを押す分（`since_key_us` に入らない）・`egui_input:changed` の trace が始点より前にあるので孤立した打鍵の絶対値は小さく出ること・Enter の flush が走っている検索と重なる最悪（見積もり: 名前のクエリで約 30 ms・`c:\` で約 46 ms。今も孤立した打鍵の直後の Enter で起きる。Enter は起動を伴うので測らない）

## テスト方針と検証コマンド

- 単体テストは足さない。interval は定数で、定数の値を比べるテストは理由が偽でも緑のままになる。B の効果は実アプリの測定（AC1・AC2・AC5）で確かめる
- `Debouncer` の既存テスト（`layout.rs`）は Debouncer 自身の値で書かれており、変えない
- 変異注入: 該当なし（検知器を足さない）。`/implement`「3b. 委譲へ渡すもの」の委譲先には、その旨を渡す
- 検証: `docs/build-commands.md`「変更後の検証チェックリスト」のうち Rust（`src-tauri`）・ガバナンス文書（`npm run governance:check`）・smoke（`scripts/smoke-egui.ps1` のコメントを触るので、`npm run smoke:egui` で前提が壊れないことを確かめる）

## SPEC.md・関連文書の更新の要否

- `SPEC.md`: 変更なし（AC4）
- `docs/architecture.md`: 値の写しを外す（上記）
- 記録の文書（`docs/superpowers/specs/` の設計メモ）は書いた後は更新しない記録なので触らない

## 作業項目

### Phase 1 — 実装

- [x] `new_search_debounce` の interval を 15 ms にし、doc に理由を足す
- [x] `docs/architecture.md` の 177 行から値を外す
- [x] `scripts/smoke-egui.ps1` の 483 行のコメントから値を外す
- [x] `PERFORMANCE.md` 冒頭の「入力デバウンスは … trailing 50ms である」から値を外す
- [x] `SnotraTraceInvariants.psm1` の H7 の注釈を過去の形へ直す
- [x] 「連打中は icon worker を積まない」の 4 か所と assert の文言を直す
- [x] `git grep -n -E "50 ?ms|from_millis\(50\)"` で、debounce の値の写しが残っていないことを確かめる（記録の文書と `layout.rs` のテストを除く）
- [x] （計画外・上の grep で見つけた）`docs/architecture.md` 249 行の Enter flush のウィンドウ「打鍵 → 50 ms」から値を外す

### Phase 2 — 測定と記録

- [x] 使い捨てのプロファイル・注入スクリプトを scratchpad に作り、実 `%APPDATA%\Snotra` の SHA-256 を控える
- [x] A（`950f1b77`）と B（このブランチ）の release を建て、`since_key_us` を孤立・続けた打鍵（30 ms）・最悪の場合（20 ms・10 ms）で交互に測る
- [x] trace を切った走りで、打鍵中の CPU 時間を A/B 交互に測る（`show_icons` 有効・無効の両方）
- [x] AC1・AC2・AC5 を判定する
- [x] `PERFORMANCE.md` に節を足す
- [x] 足場（プロファイル・スクリプト・建てた A の release）を削除し、実 `%APPDATA%\Snotra` の SHA-256 が一致することを確かめる

測定の結果（2026-12-06・HAL9000）: AC1 成立（30 ms 間隔の最後の打鍵 p50: `code` 58.4 → 7.0 ms・BackSpace → `co` 58.3 → 4.0 ms）／AC2 成立（300 ms の p50 の差は 0.2〜1.6 ms で、B が悪い向きは `code` と `c:\` の +0.2 ms だけ）／AC5 記録（20 ms 間隔の `c:\` p50 23.7・max 25.7 ms、10 ms 間隔は trailing で 25〜35 ms）／CPU はアイコン表示なしで中央値 +1.3 秒（約 +18%）、表示ありの差は揺れに埋もれ、アイコンの増分は分けられなかった（記録に書いた）。実 `%APPDATA%\Snotra` の SHA-256 は前後で一致。

Step 3 ラウンド 1: アンカー `284ab2b1` / verify:tree green（A・C・E・F 全 exit 0） / 委譲レビュー Critical 0・High 0・Medium 1・Low 4・⚠️ 4 → 挙動（読み手の判断）を変える 7 件を直した（M1 CPU の文言・L2 因果・L3・L4 アイコン要求の doc・W1 H7 の注釈・W2 `/r` の錠・W3 この行）。L1（助詞の重なり）は言い回しだけなので直さない / 変異注入: 該当なし（検知器の判定を足しても変えてもいない。assert はメッセージだけ、psm1・smoke はコメントだけ） / 実地の確かめ: 該当なし（差分が述べる手順は HAL9000 の release A/B 測定で、使い捨ての器が要り複製で打てない。名指す対象の実在は確かめた）

Step 3 ラウンド 2: アンカー `ad1e9cfa` / verify:tree green（A・E・F と also の test:powershell、全 exit 0） / 委譲レビュー: 前ラウンドの 7 件はすべて解消。新規 Low 1・⚠️ 2 → N1（armed が下りるには間にフレームが要る。20 ms 間隔の測定と食い違っていた）を `results_view.rs` と `PERFORMANCE.md` の 2 か所で直した。W5（+1.3 秒を検索の増分の目安と呼ぶのは寄せすぎかもしれない）・W6（「揺れによる」の断定）は言い回しの精度だけなので直さない / 変異注入: 該当なし（全体の差分に当て直した） / 実地の確かめ: 該当なし（ラウンド 1 と同じ理由）

Step 3 ラウンド 3: アンカー `10d23a21` / verify:tree green（A・E・F 全 exit 0） / 委譲レビュー: N1 解消、新規 ⚠️ 1（W7・言い回し）で clean / 変異注入: 該当なし / 実地の確かめ: 該当なし。軸の違うレビュー（`/code-review high feat/search-debounce-1599`。立った条件: (1) W5・W6 を主の裁定で退けた）: important 1・nit 3。important（15 ms ではアイコンのゲートが打鍵の間ごとに開き、アイコン抽出が検索と同じ rayon のグローバルなプールを取り合う。`commands/icon.rs` の `into_par_iter` で確かめた）は、利用者の裁定でゲートを 50 ms のまま切り離す（Phase 4）。nit のうち `is_unsettled` の doc と `PERFORMANCE.md` の #1596 節の現在形は Phase 4 で扱う。`results_view.rs:780` の助詞（L1 と同じ）は言い回しだけなので直さない

### Phase 4 — アイコンのゲートを 50 ms のまま切り離す（`/code-review` の指摘・利用者の裁定）

設計: `Debouncer` に 2 つの時間を持たせる。**発行の間隔**（`LauncherController::new_search_debounce` で 15 ms）が過ぎたら、trailing を撃つか、次の打鍵がまた leading になれる。**armed の窓**（同 50 ms）が過ぎるまでは `is_armed()` が真のまま。armed の消費者（アイコンのゲート・Enter の flush・folder 突入）と cancel・show の reset の呼び出し点は変えない。ゆえに消費者から見た armed は変更前（A）と同じになり、アイコンの挙動も A と同じになる。状態は `Idle` / `LeadingOnly` / `TrailingPending` に、発行の間隔は過ぎたが armed の窓が残っている状態（`Quiet`）を足す。`on_input` は `Idle` か `Quiet` なら leading を撃つ。`poll(elapsed)` は発行の間隔を過ぎたら `Quiet` へ（`TrailingPending` からなら trailing を撃つ）、armed の窓を過ぎたら `Idle` へ移す。同じ `poll` で両方を過ぎていれば `Idle` まで進む。repaint の再要求は、次に状態が変わる期限（発行の間隔か armed の窓の終わり）までの残りにする。

- [x] Red: `layout.rs` に、発行の間隔と armed の窓が別であることのテストを足す（発行の間隔の後・窓の内の打鍵は leading になる／窓の内は `is_armed()` が真／窓を過ぎたら偽／`Quiet` からの `poll` は trailing を撃たない／`cancel` は `Idle` へ戻す／2 つの時間が等しいときは今の挙動と同じ）。シグネチャだけ置き、中身は今の挙動のままで落ちることを確かめる
- [x] Green: `Debouncer` を実装し、既存の 4 本のテストを新しいシグネチャへ移す（命題は変えない）
- [x] `new_search_debounce` を（発行の間隔 15 ms・armed の窓 50 ms）にし、doc を直す
- [x] `search_flow.rs` の `on_input_changed` の `request_repaint_after` と `poll_search_debounce` の再要求を、次の期限までの残りにする
- [x] アイコンのゲートの doc（`results_view.rs` の `RowsSnapshot::input_idle` の doc と 780 行のコメント、`view.rs` 1331 行、`launcher_controller.rs` の `is_search_armed`）と `icon_textures.rs` の assert の文言を、「armed の窓の間（連打中）は積まない」の意味へ直す（ラウンド 1・2 で足した「打鍵の間にフレームが走れば下りる」は偽になる）。結果: armed の窓が 50 ms に戻り元の「連打中」が真に戻ったので、`results_view.rs`・`view.rs`・`icon_textures.rs` は main の版へ戻した。そのうえで「予約を持っていない（= 非 armed）」の 3 か所は `Quiet`（予約なし・armed）で偽になるので「armed でない」へ直した
- [x] （計画外）`search_flow.rs` 297 行の「interval 経過したら」も「発行の間隔が過ぎたら」へ直した
- [x] `search_state.rs` の `FolderFrame::unsettled_at_entry` と `is_unsettled` の doc の「interval」を「armed の窓」へ直し、`docs/architecture.md` 249 行の「打鍵 → debounce の interval」も同じく直す
- [x] `docs/glossary.md` に「armed の窓」と「発行の間隔」を足す（`docs/comment-guidelines.md`「言語（日英）」の判定を当てる）
- [x] `PERFORMANCE.md` の #1596 節の「続けて打つ間は debounce の 50 ms のほうが大きい」の 2 か所に、#1599 の節への 1 文の参照を添える
- [x] 測り直す: 使い捨ての器を作り直し、A（`950f1b77`）と B′（Phase 4 の版）で trace（300・30・20・10 ms）と CPU（アイコン表示あり・なし）を交互に取る。`PERFORMANCE.md` の #1599 節を B′ の値で書き直す（表は A と B′ の 2 列にする。B〔アイコンのゲートも 15 ms〕の値は表から外し、見える遅れが B′ と同じ形だったかを 1 文で残す）。足場を撤去し、実 `%APPDATA%\Snotra` の SHA-256 が前後で一致することを確かめる
- [x] Phase 4 の差分に `/symmetric-check`（armed の窓の立ち下げ経路が cancel・reset・poll の 3 つで揃うか）と `/dry-check` を当てる

Phase 4 の測定（2026-12-06・HAL9000・A と B′ を交互）: AC1 成立（30 ms 間隔の最後の打鍵 p50: `code` 58.3 → 7.4・`co` 58.0 → 4.0・`c:\` 70.0 → 21.8 ms）／AC2 成立（300 ms の p50 の差は 0.1〜1.8 ms で、B′ が悪い向きは `co` の +0.1 ms だけ）／AC5 記録（20 ms 間隔の `c:\` p50 23.5・max 25.1 ms、dropped seq 20 件。10 ms 間隔は trailing で 25〜34 ms）／CPU は中央値の差が表示あり・なしともに約 +0.1 秒で揺れに埋もれた（前のセッションの B の表示なし +1.3 秒は再現せず、記録に両方を書いた）。足場は撤去し、実 `%APPDATA%\Snotra` の SHA-256 は前後で一致。

Phase 4 の check スキル（主が実行）: /symmetric-check — armed の立ち下げ経路は `cancel`（どの状態からも `Idle`）・`poll`（`Quiet` から armed の窓で `Idle`。同じ呼び出しで両方の期限を過ぎても `Idle` まで進む）・reset-on-show（`new_search_debounce` で建て直す）の 3 つで、`Quiet` を足しても揃っている。立ち上げは `on_input` だけ（`Quiet` からも leading）。テスト `cancel_disarms_remaining_armed_window`・`poll_past_both_deadlines_fires_once_and_disarms` が覆う / /dry-check — 残り時間の計算は 2 か所（`on_input_changed` と `poll_search_debounce`）にあった `interval().saturating_sub(..)` を `Debouncer::next_deadline` に寄せ、呼び手の無くなった `interval()` を消した。`git grep -n saturating_sub -- src-tauri/src/egui_shell` の残り 2 件は別の量（prefetch の範囲・通知の期限）

Step 3 ラウンド 4: アンカー `732e6ba0` / verify:tree green（A・E・F 全 exit 0） / 委譲レビュー Critical 0・High 0・Medium 1・Low 3・⚠️ 4 → 直した 5 件: M1（`is_unsettled` の doc の「trailing 発火の直後は必ず armed == false」が `Quiet` で偽になった）、L1（テストの文言の「予約」を「armed」へ）、L2（`armed: false` で作る）、L3（`PERFORMANCE.md` の「表示なしではゲートの差も効かない」は偽で、B では `input_idle` の反転と results の wake が走る）、W4（B′ の表示なしの中央値は 7.80 で、7.81 は丸めの誤り）。W3（20 ms の 3 値が B と同じ）は、このセッションの B′ の集計出力（`t-B20` の dispatches=98・dropped_seq=20・`co` の lead=10 trail=10）で確かめた。B と偶然一致していた。残す: W1（製品値の armed の窓 50 ms を守るテストが無い。変異 M10 が生き残った。計画の「定数のテストは置かない」に沿う）、W2（`search_flow.rs` の `next_deadline` による再要求にテストの席が無い）。この 2 件は PR の「残したもの」へ書く。armed を 2 通りに読める件は言い回しだけなので直さない / 変異注入: 10 件中 8 件を assert で検出。生き残った 2 件は M6（`.max` を外す。振る舞いの変わらない等価な変異）と M10（W1） / 実地の確かめ: 該当なし（ラウンド 1 と同じ理由）

Step 3 ラウンド 5: アンカー `08b07604` / verify:tree green（A・E・F 全 exit 0） / 委譲レビュー: 前ラウンドの 5 件はすべて解消。新規 Low 2・⚠️ 1 → R5-L1（`unsettled_covers_in_flight_after_trailing_fired` の assert のメッセージにも M1 と同じ偽の前提が現在形で残っていた）を直した。R5-L2（L3 の書き直しの言い回し）・R5-W1（M1 の新しい文の条件が近似）は言い回しの精度だけなので直さない / 変異注入: 該当なし（差分は doc・テストの文言・記録だけで、判定式は変わっていない） / 実地の確かめ: 該当なし。上限の 5 サイクルに達したので、R5-L1 の修正（テストのメッセージ 1 行）は委譲へ回さず、verify:tree と軸の違うレビューで確かめる

軸の違うレビュー 2 回目（`/code-review high feat/search-debounce-1599`。立った条件: Phase 4 の修正へ当て直す（`AGENTS.md`「レビュー指摘へ修正（fix-forward）を当てた」）／対象 `b9a738f0`）: important 1・nit 3。important（leading の判定がフレーム頼みで、打鍵の間に `poll` が走らないと発行の間隔を過ぎても trailing に落ちる。20 ms 間隔の BackSpace が 10 巡とも trailing だった）は、利用者の裁定で時刻判定に直す（Phase 5）。nit のうち、armed の読み手を数え上げた doc と glossary は正本（呼び出し点）を指す形へ直す（Phase 5）。残すもの: Enter の flush と `/r` が、走っている検索の錠を待つ件（`PERFORMANCE.md` の「測っていないもの」に既に書いてある）、20 ms の帯で途中の結果が `reason="seq"` で捨てられ、バースト中は行が変わらない件（最終の結果は A より早い。PR の「残したもの」へ書く）

### Phase 5 — leading を打鍵の時刻で判定する（`/code-review` の指摘・利用者の裁定）

- [x] （裁定）leading の判定を時刻判定にするか — AskUserQuestion の問い: 「#1599: いまの Debouncer は「最後の打鍵から 15 ms 過ぎたら次の打鍵は即座に検索（leading）」を、打鍵の間にフレームが 1 枚走ったときにしか実現しません。…打鍵の時刻で判定するよう直しますか？」 回答: 「この PR で時刻判定に直す (Recommended)」
- [x] Red: `on_input` に前の入力からの経過を渡すシグネチャだけを置き、`input_after_fire_interval_leads_without_poll` が assert で落ちることを確かめた
- [x] Green: `on_input` は、`LeadingOnly` か `TrailingPending` で経過が発行の間隔以上なら `Quiet` へ進めてから判定する（予約していた trailing は、より新しいクエリの leading が代わる）。`search_flow.rs` は `last_input_at` を更新する前の経過を渡す
- [x] doc を直す（`Debouncer` の型の doc・`on_input` の doc・`new_search_debounce` の doc・glossary。armed の読み手の数え上げをやめ、呼び出し点を指す）
- [x] 測り直す: A と B″（Phase 5 の版）で、trace（300・30・20・10 ms）を交互に取り、`PERFORMANCE.md` の #1599 の節の表と箇条を B″ の値へ書き直す。CPU は測り直さない（発行数が変わる 20 ms の帯は、CPU の走りの 30 ms 間隔に入らない）。足場を撤去し、実 `%APPDATA%\Snotra` の SHA-256 が前後で一致することを確かめる

Phase 5 の測定（2026-12-06・HAL9000・A と B″ を交互）: 30 ms 間隔の最後の打鍵 p50 は `code` 58.0 → 7.4・`co` 58.1 → 4.0・`c:\` 70.2 → 22.7 ms で、全 90 件が leading。20 ms 間隔でも全打鍵が打鍵のフレームで発行された（発行数 100）。BackSpace → `co` の p50 22.7 ms は、`cod` の検索の残りを待った分。dropped seq は 11 件。300 ms 間隔の p50 の差は 0〜1.2 ms（`c:\` は B″ が +1.2 ms で、別の走りの揺れ 22.0〜24.6 ms に収まる）。`PERFORMANCE.md` の表は A と B（= B″）の 2 列にし、途中の 2 つの版は 30 ms の p50 だけを残した。CPU は途中の版（30 ms の発行数は同じ）の値を、その旨を書いて残した。足場は撤去し、SHA-256 は一致。委譲先が scratchpad に残した変異注入の足場（`target-1599`・`mut1599.mjs`）も消した

Step 3 ラウンド 6: アンカー `11131eb1` / verify:tree green（A・E・F 全 exit 0） / 委譲レビュー Critical 0・High 0・Medium 1・Low 2・⚠️ 2。R6-M1: `PERFORMANCE.md` の 20 ms の箇条と、上の Phase 5 の測定の行は誤り。`since_key_us − since_dispatch_us` は打鍵のフレームから発行までの差で、worker が錠を待った時間は入らない。ゆえに BackSpace → `co` の 8 件は trailing で発行されたもので、「全打鍵が打鍵のフレームで発行された」とは言えない（発行数 100 は、trailing でも 1 打鍵 1 回なので証拠にならない）。機序の候補（未測定）は、時刻判定が OS の打鍵の時刻ではなく、打鍵を処理したフレームの時刻で測っていること。R6-L1（glossary の「発行の間隔」の説明が無条件のまま）、R6-L2（「B どうしの揺れ」の 22.0 は途中の版の値）、⚠️ R6-W1（呼び出し点の配線を守るテストが無い。変異 N7・N8 が生き残った）は未対応 / 変異注入: 8 件中 5 件を検出。生き残りは N3（等価）・N7・N8 / 軸の違うレビュー 3 回目（対象 `11131eb1`）: important 1（15 ms から検索時間までの帯で打ち続けると、途中の結果が `reason="seq"` で捨てられ続け、打ち終えるまで行が変わらない。A ではこの帯が 50 ms から検索時間までだった）・nit 5（判定の時刻はフレームの処理時刻である／Enter と `/r` が錠を待つ／`input_idle` の doc の括弧書きが `cancel` を落としている／テストが起こりえない経過を渡す／PR 本文の「マージは合意してから」）。未対応

**停止（2026-12-06・利用者の裁定）**: 上の 2 件（フレーム時刻での判定、行が止まる帯が広がる）を受け、収め方を AskUserQuestion で問うた。回答「ここで止めて診断を報告」により、Step 3 で止めた。PR は作っていない。Phase 3 は未実行、`workspace/` は残してある

### Phase 6 — 診断の測り直しと記録の訂正（利用者の指示「1 と 3 を進めて」）

診断（2026-12-06・HAL9000・B と同じコード）: 打鍵の判定にフレームの時刻を使うこと（R6-M1 の機序の候補）は、製品の欠陥ではなかった。
- 注入の間隔も、subclass が打鍵を受けた間隔も、20 ms 間隔で 19〜21 ms だった（注入側が縮める仮説は棄却）
- trailing に落ちた回は、1 打鍵目の subclass → フレームの開始が 8〜10 ms 遅れていた。遅れは BackSpace に限らず、前の打鍵から 200 ms 以上空いた打鍵の約半数に出た（続けて打った打鍵は 0 回）
- stderr を write-through のファイルではなくパイプで受けると、trailing は 20 回中 0 回、遅れも 0 回だった（ここまで 3 項は `SNOTRA_TRACE` と `SNOTRA_EGUI_INPUT_TRACE` の両方を立てた測定。遅れの区間では `push_key` の行が待っていた）。遅れは、アイドルの後の trace の 1 行目が `WriteFile` で待つ分（`PERFORMANCE.md` の #1541 の項）である
- `SNOTRA_TRACE` だけの測定（Phase 5 の 8/10）でどの行が待ったかは見ていない。1 打鍵目のフレームで `egui_input:changed` の書き込みが `last_input_at` の更新より前にあるので、その行だと推している。パイプで受けた測り直し（下）では 0 回だった
- 裁定 (2)（時刻判定）の実測の根拠だった「フレーム頼みの版は 20 ms 間隔で 10 巡とも trailing」も write-through で受けた測定で、待ちの寄与と分けていない。打鍵の間に `poll` のフレームが走らなければ leading にならない、というコードの上の論拠は残る

- [x] 3: `PERFORMANCE.md`「計測と受け入れ基準」の write-through の項に、待ちが製品の時刻の判定もずらすこと、時刻で分岐する経路を trace 付きで測るときは stderr をパイプで受けることを足す
- [x] 1: A（`950f1b77`）と B を、stderr をパイプで受けて 300・30・20・10 ms で 10 巡ずつ測り直し、#1599 の節の測定条件・表・箇条を書き直す。R6-M1（20 ms の箇条の誤り）と R6-L2（「B どうしの揺れ」の値）は、この書き直しで箇条ごと置き換えた。行が止まる帯（軸の違うレビュー 3 回目の important）は測っておらず、「測っていないもの」へ足した。足場を撤去し、実 `%APPDATA%\Snotra` の SHA-256 が前後で一致することを確かめる

測り直し（2026-12-06・HAL9000・A と B を間隔ごとに 10 巡ずつ）: 20 ms 間隔の BackSpace → `co` は B で p50 4.0 ms（write-through で受けた測定では 22.7 ms）。B は 30 ms と 20 ms でバーストの中の `settled` 100/100 が leading、dropped seq は A・B・全間隔で 0 件。発行数は 30・20 ms で A 70 → B 100。300 ms の p50 の差は 0.1〜0.6 ms。上の Phase 5 の測定の行の 20 ms の記述（「全打鍵が打鍵のフレームで発行された」「`cod` の検索の残りを待った分」「dropped seq 11 件」）は誤りで、この行が置き換える。足場は撤去し、SHA-256 は一致

### Phase 7 — 残りの指摘を直す（利用者の指示「残りの指摘を直して PR まで進めて」）

- [x] R6-L1: glossary と `Debouncer` の doc の「発行の間隔が過ぎると trailing を出す」に、その前に次の打鍵が来たら leading が代わることを添える
- [x] R6-W1: `activation/tests.rs` に `on_input_changed_passes_the_elapsed_time_before_updating_it` を足す（経過の読み出し → `last_input_at` の更新 → `on_input(since_prev)` の順を固定）。N8（`Duration::ZERO` を渡す）と N7（更新の後に読む）を本体へ一時的に当て、どちらも assert で落ちることを確かめてから戻した。`//!` の先頭行を検査の範囲に合わせる
- [x] 軸の違うレビュー 3 回目の nit: `input_idle` の doc の括弧書きに `cancel` を足す。`input_after_fire_interval_leads_even_while_armed` が起こりえない経過（`poll(20)` の後の `ZERO`）を渡すのを、20 ms・5 ms に直す
- [x] `SnotraTraceInvariants.psm1` のコメントの「#1599 の測定では人工の遅延なしで 20 ms 間隔の打鍵が追い越しを起こした」は write-through の測定に基づく誤りだったので、パイプで受けた測定（20 巡で 0〜2 件）へ直す
- [x] R7 の指摘を直す: R7-M1（「測っていないもの」の行が止まる帯を #1596 の層 1 の正味に合わせ、この機体では普通の打鍵が入らないと書き直す）、R7-L1（`SnotraTraceInvariants.psm1` の件数を節の値「10 巡で 0 件」に合わせる）、R7-L2（「打鍵の時刻で判定」を「前の打鍵からの経過で判定」に直し、経過がフレームの時刻であることと 60 Hz の見込みの前提を添える）、R7-L3（配線の検査の doc に、綴りの部分一致であって値の流れではない死角を書く）

Step 3 ラウンド 7: アンカー `3c826112` / verify:tree green（A・E・F・`test:powershell` 全 exit 0） / 委譲レビュー Critical 0・High 0・Medium 1・Low 3・⚠️ 3（R7-W1: 「製品の欠陥ではなかった」は trace の待ちに限った話で、trace 以外で打鍵のフレームが遅れれば同じ形で trailing に落ちうる——PR 本文では範囲を付ける。R7-W2: 表・箇条・plan の数の内部整合は一致。R7-W3: 争点に新しい反証なし） / 変異注入 6 件: N7・N8・V1（別メソッドへ移す）・V2（改名・想定した偽陽性）は赤、V3（同名で覆い隠す）・V4（コメントに綴りを残して定数を渡す）は生存（綴りの検査の構造上の死角。R7-L3 で doc に書いた） / 実地の確かめ: 該当なし（新しい手順は測定の作法だけで、release と注入スクリプトが要り複製で打てない）
- 残すもの（PR の「残したもの」へ）: M10（製品値の armed の窓 50 ms を守る検査は無い。計画の「定数のテストは置かない」）、M6（`armed_for.max(interval)` を外す変異が生き残る）、行が止まる帯（未測定。`PERFORMANCE.md` の「測っていないもの」）、Enter と `/r` が走っている検索の錠を待つ分（同）

### Phase 3 — 検証

- [x] 変更後の検証（上の「テスト方針と検証コマンド」）を実行する — verify:tree `afda3e54`: A・E・F・`test:powershell` green、C（`smoke:startup`・`smoke:egui`）green

Step 3 ラウンド 8: アンカー `afda3e54` / verify:tree green / 委譲レビュー: R7 の 4 件のうち R7-M1・L1・L3 は解消、R7-L2 は `activation/tests.rs` の 2 か所が残る（R8-L1）。⚠️ R8-W1（帯の上端に層 1 の正味を使っており、層 2 では Fuzzy の名前のクエリにも 15〜21 ms ほどの帯が開きうる。結論は変わらない）・R8-W2（層 1 の索引は件数が 1% 未満違う）。どれも言い回し・精度だけなので、`/implement` 3c に従い直さない / 変異注入: 該当なし（検知器の本体は不変。ラウンド 7 の結果が有効）

## 未確定（実装前に潰す）

- [x] 案の選択（なくす／縮める／今のまま） — research の「案の比較」から B に決めた。C は受け入れを満たす点で B と同じで、trailing の機構と doc・SPEC 840 行の書き直しの費用が見合わない。A は受け入れを満たさない
- [x] interval の値 — 15 ms。issue の例（10〜20 ms）の中ほど。`repaint.rs` を読み直すと、配送の下限間隔の基準は scheduler の配送だけが進め、打鍵のフレームは進めない。disarm のフレームが次の打鍵より前に走るかは、結果の `wake_main` の時刻と下限間隔で決まり、15 ms と 20 ms を机上で分ける導出は成り立たなかった（敵対的調査の「60 Hz では 20 ms が 33.4 ms へ押される」は採らない）。小さいほど間に合う余地が広いので 15 ms を採り、HAL9000（144 Hz）で測った範囲を根拠にする。leading に落ちなくても trailing（15 ms＋正味）で AC1 の内に収まる見込み
- [x] SPEC.md 840 行 — B では trailing も `cancel()` も残るので真のまま。変えない
- [x] 目標 40 ms を見直すか — 見直さない
- [x] Enter の flush が走っている検索と重なる最悪 — 測らず、見積もりを「測っていないもの」に書く（測定の手順の節）
- [x] （裁定）アイコンのゲートを 15 ms に縮めたままにするか — `/code-review high` の important（アイコン抽出が検索と同じ rayon のプールを取り合う）を受けて AskUserQuestion で問うた。問い: 「#1599: 検索 debounce を 15 ms に縮めたことで、アイコンのゲート（打鍵中はアイコン抽出を積まない）も 15 ms ごとに開くようになりました。…どうしますか？」 回答: 「ゲートを 50 ms のまま切り離す (Recommended)」。Phase 4 で実装する
- [x] リスク判定 — 高（ガバナンス文書 `docs/architecture.md`・`PERFORMANCE.md` と、セーフティネットの `scripts/smoke-egui.ps1` に触れる）。`/plan-review` を 1 回実行する

## plan-review 結果

- リスク: 高
- レビュー方式: 独立導出1体（出力 `workspace/plan-review-indep-1599.md`。委譲先は計画の文書を目にしていないと報告）
- エージェント数: 1

### 要対処

- `SnotraTraceInvariants.psm1` の H7 の注釈が B で偽になりうる — 計画の修正（変更するファイルへ追加） — 397〜398 行を読んで、「検索時間が debounce 幅と拮抗するため」が現在形であることを確かめた
- 「連打中は icon worker を積まない」の 4 か所と assert の文言 — 計画の修正 — `grep -n "連打中" src-tauri/src/egui_shell/*.rs` で 5 行を確かめた（`layout.rs:888` は Debouncer 自身のテストの文言で、窓の長さに依らないので外す）
- `dispatch` の追い越し（`dropped` の `reason="seq"`）と leading / trailing の分け方を測定に足す — 計画の修正

### 軽微

- `scripts/smoke-egui.ps1:154` の「debounce を跨がせる」は値を書いておらず真のまま。直さない
- 委譲先は D = 10 ms 前後を推した。計画は 15 ms のまま（どちらも 144 Hz で 30 ms 間隔が leading になる見込みで、受け入れに差が無い。60 Hz の最悪の位相ではどちらも満たせない点は委譲先の導出と一致）
- 委譲先の「測ったら『なくす』へ倒す判断があり得る」— 範囲の外。`PERFORMANCE.md` の記録にアイコンの増分を分けて書くので、次に判断する材料は残る

### 未検証

- `formal/`・`.claude/skills/`・`.claude/agents/`・`snotra-settings/` は委譲先の走査範囲の外。主が `git grep -n "search_debounce\|Debouncer" -- formal .claude/skills .claude/agents snotra-settings` で確かめる → 実装前の作業ではなく、下の承認の前に確かめた（0 件）

### 判断

- 実装着手: 可

## セルフレビュー

- リスク: 高（ガバナンス文書とセーフティネットのコメントに触れる）
- plan-review: 独立レビュー1体（独立導出）
- エージェント数: 1（3b の敵対的調査 1 体は別）
- 要対処: 3 件（上の plan-review 結果）と、助言で見つけた 3 件（60 Hz の導出を採らず AC5 のテストを外した・最悪の場合の測定を足した・アイコンの増分を分けて測る）を計画へ反映した
- 未検証: 60 Hz の機体での挙動（`PERFORMANCE.md` の「測っていないもの」へ）
- check スキル: なし（対称ペア・UI モード・永続形式・関数の新設に当たらない）
- 散文の全件列挙: 語 4 / 総件数 85 行 / ★未掲載 8（計画へ足した 0。8 ファイルはどれも名前で `search_debounce` を指すだけで、値にも trailing の有無にも依らない。`layout.rs` の 2 行は Debouncer 自身のテストの値） / ☆行未掲載 0（計画へ足した 0）。生きた文書の `PERFORMANCE.md:12` は計画へ足した

## 承認

- [x] 承認済み — 2026-12-06 / 問い: "#1599: 検索 debounce を 15 ms に縮めたことで、アイコンのゲート（打鍵中はアイコン抽出を積まない）も 15 ms ごとに開くようになりました。アイコン抽出は検索と同じ rayon のプールを使うため、アイコンのキャッシュが冷えていると、続けて打つ間の検索が遅れうると /code-review が指摘しています（温まった状態の測定では遅れは出ていません）。どうしますか？" / 回答: "ゲートを 50 ms のまま切り離す (Recommended)"

Phase 4 の前までは自己承認だった（仕様変更・戻せない変更はなし）。裁定が加わったので、人間承認へ移した。
