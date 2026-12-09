# 調査: #1617 を実装する（debounce の判定を打鍵の時刻にし、gate をトークンバケツの形にする）

## issue の要約

#1617 は「配送の gate を『最初の 1 枚は即時』の形（トークンバケツ）にする」検討の issue である。実施条件の②（続けた打鍵や打鍵のフレームの gate 待ちが問題になった）は、#1627 の測定で立った（`PERFORMANCE.md`「続けた打鍵と打鍵のフレームの gate 待ち（#1617・2026-12-09 計測・GPDWINMINI）」）。

**立った形**（120 Hz・Δ 20 ms・9〜10 件）:

1. 前の打鍵のフレームが gate を待つ。
2. そのぶん 2 つの打鍵のフレームの間隔が、debounce の発行の間隔 15 ms を割る。
3. 後の打鍵の検索が trailing に回り、発行されないか、`reason="seq"` で捨てられる。
4. その打鍵の結果は一度も出ず、最初に一覧が変わるまでが 30.5〜36.2 ms になった。

**利用者の裁定（2026-12-09）**: 直し方を「debounce を打鍵時刻で判定する（issue に無い案）」「issue の案（トークンバケツ）」「両方」から問い、回答は「両方を実装する」だった。

その前提として、続けた打鍵の間の main の dispatch を数えた。

| | main の送信 | うち迂回 | 1 秒あたり | 上限 |
|---|---:|---:|---:|---:|
| 120 Hz・Δ 20 ms | 158 | 72 | 99 | 120 |
| 60 Hz・Δ 20 ms | 108 | 69 | 68 | 60 |

数え方: 各バーストの最初の打鍵から「3Δ + 20 ms」の窓で数えた。

## 関連するファイル・シンボル

### gate（`snotra-egui-runtime/src/repaint.rs`）

- `DispatchSlot`: 予約の単一スロットで、`pending: Option<(Instant, bool)>` と `next_allowed` を持つ。
  - `request`: deadline は早い方を取り、迂回のフラグは OR で畳む。
  - `target`: 迂回の予約なら deadline、そうでなければ `pace(deadline, next_allowed)`。
  - `dispatched`: `next_allowed = now + min_interval`。迂回の dispatch でも進める。今より前へ戻すこともありうる。
- `pace`: `deadline.max(gate)`。
- `WindowWaker::wake` / `wake_bypassing_gate`、`RepaintScheduler::request`。
- `min_interval_nanos`: リフレッシュレートから導く。`set_min_interval` と `interval_from_hz` で決まる。
- テストは `mod tests` に 12 本ある。`DispatchSlot` を直接駆動するのは 5 本で、残りは `pace`・`interval_from_hz`・`wake_channel`・`format_repaint_causes` が対象である。
- 迂回の呼び出し点は 2 本: `src-tauri/src/egui_shell/search_worker.rs`（`wake_main_bypassing_gate`）と `view.rs`（`wake_results_bypassing_gate`）。
- 定義は `src-tauri/src/egui_shell/window_coordinator.rs` の `wake_main_bypassing_gate` / `wake_results_bypassing_gate` にあり、`egui_shell/mod.rs` で re-export している。
- 契約②の文言の正本は `snotra-egui-runtime/CLAUDE.md`「配送の規律（フレームスケジューリング契約）」。
- 写しは `docs/architecture.md`（シーケンス図の `wake_main_bypassing_gate` / `wake_results_bypassing_gate`）と、`PERFORMANCE.md`「計測と受け入れ基準」の `bypass_gate` の記述にある。

### debounce

- `src-tauri/src/egui_shell/layout.rs` の `Debouncer`（`on_input` / `poll` / `next_deadline` / `cancel`）。
  - 純粋な状態機械で、経過は呼び出し側が渡す。
  - doc に「次の入力が leading になるかは入力の時刻で決まり、間にフレームが走ったかには依らない」とある。ただし実際に渡しているのは、フレームの時刻の差である。
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs` の `on_input_changed`:
  - `since_prev = self.last_input_at.elapsed(); self.last_input_at = Instant::now();` で経過を作る。
  - `poll_search_debounce` は `self.last_input_at.elapsed()` を使う。
  - `run_search_with` の `issue_search(self.last_input_at, …)` は、`since_key_us` の始点に使う。
- `src-tauri/src/egui_shell/launcher_controller.rs` の `new_search_debounce`: 発行の間隔 15 ms、armed の窓 50 ms、leading あり。
- `src-tauri/src/egui_shell/launcher_controller/activation/tests.rs` に、`on_input_changed` の読み出しの順序を縛るソーステキストの検査がある。
  - 名前は 868 行付近の doc のテストで、`let since_prev = self.last_input_at.elapsed();` の文字列を探す。
  - 書き換えれば、この検査も直す必要がある。
- `launcher_controller/frame_stages.rs:65` で `last_input_at` を分解している。

### 打鍵の時刻の出どころ

- subclass（`snotra-egui-runtime/src/windows_ime.rs`）が `NativeInput` を `mpsc` で送る。
- `runtime.rs` の `drain_native_ime` が `on_window_event` の冒頭と `render` で回収し、`InputState::push_native_input`（`input.rs`）へ積む。
- 打鍵が subclass に届いた時刻は、今はどこにも残っていない。
- `RuntimeFrame`（`runtime.rs`）が app へ渡す口は、`drag_window` / `set_clear_color` / `event_loop` だけである。
- app 側の `EguiView::update(ui, frame)` は `view.rs` と `results_view.rs` にある。`view.rs` が controller の `on_input_changed` へ値を渡す。

### 測定の器

- #1627 の器（C# の補助・測定・集計）は、PR の後に撤去した。中身は会話に残っているので、書き直せる。
- 生ログは `C:/tmp/snotra-1617/logs/` にある。
- ポインタ移動の注入は、`scripts/lib/SnotraSmoke.psm1` に無い。自前の P/Invoke が要り、ロック検出の外へ出る。
- #737 の受け入れ基準（`PERFORMANCE.md`「計測と受け入れ基準」の「操作中の上限（2026-07-26・release・#737 実測）」）:
  - 「ポインタ移動中の p50 がリフレッシュレートの逆数を大きく下回ったら回帰を疑う」。
  - 144 Hz 機で、results の間隔 p50 は 7.1 ms、paint 占有は 8.9% だった。

## 再利用できる既存のパターン

- `DispatchSlot` は proxy を持たない純粋な状態機械で、時刻を引数で受ける（#1612）。バケツはここへ入れれば、時刻を固定したテストで縛れる。
- 容量 1 の GCRA（理論上の到着時刻 TAT）は、今の gate と同じ形である。
  - 判定は `t ≥ TAT − (C−1)·T` で、dispatch すると `TAT = max(TAT, t) + T` になる。
  - C = 1 なら、迂回の扱いを除いて今の `next_allowed` と一致する。
  - C = 2 で「最初の 1 枚は即時、続く要求は刻み」になる。
- `Debouncer` は経過を引数で受けるので、渡す時刻を変えるだけで済む。`Debouncer` 自体は変えなくてよい。

## 技術的な制約

- **バケツが効くかは、需要しだいである。**
  - 120 Hz の Δ 20 ms では、需要（毎秒 99 回）が上限の 8 割を超える。60 Hz では需要が上限を上回る（毎秒 68 回に対して 60 回）。
  - 迂回をやめて結果の wake もバケツに入れると、120 Hz でもバケツはほぼ満ちない。効果は実装して A/B で測らないと分からない。
- **打鍵の時刻を残す場所。**
  - subclass の proc の中で `Instant::now()` を取って `NativeInput` と一緒に送るのが、最も早い観測点である。tao のイベントは、打鍵では egui へ渡していない。
  - `GetMessageTime` はミリ秒の単位で、`Instant` と比べられないので使わない。
- **`since_key_us` の意味を変えない。**
  - `last_input_at` を打鍵の時刻へ替えると、`issue_search` の始点も動く。`since_key_us` が打鍵のフレームの遅れを含むようになり、`PERFORMANCE.md` の過去の値と比べられなくなる。
  - debounce が使う時刻は、別のフィールドに持つのが安全である。
- **キーボード以外の変更がある。** 入力欄の変化には、打鍵以外のもの（貼り付けなど、プログラムからの変更）もある。打鍵の時刻が無いフレームでは、今と同じくフレームの時刻に落とす。
- **迂回の扱い。** バケツに替えると、迂回の dispatch が TAT を進めるかで、上限の性質が変わる。issue は「迂回の関数が要らなくなる」と見込むが、上の需要の数ではそうならない見込みが高い。迂回を残すかどうかは測ってから決める。
- 測定の器はリポジトリの外に置く一時的な足場で、撤去までを新設の時点で決める（`docs/development-principles.md`「観測するとき」）。
- 機体は GPDWINMINI（120 Hz と 60 Hz）で、#1627 と同じにする。

## 敵対的調査（3b）の所見と採否

出力: `workspace/adversarial-1617-impl.txt`。

壊せた（採用）:

- **需要の見積もり（争点 4）**: 数えたのは gate を通った後の dispatch で、gate の外の迂回を足して上限と比べていた。迂回を除くと、gate を通った送信は 120 Hz で上限の 45%、60 Hz で 40% である。
  - 「バケツは満ちず効かない」は撤回する。
  - 迂回が TAT を進める設計でも、120 Hz で gate を待った 35 件のうち 25 件が即時になる見積もりである（反事実の再生。要求時刻を注入時刻と置いた近似）。
  - 自分でも、gate を待った打鍵の一部（92 件中 24 件）で、直前の main の送信が迂回だったことを確かめた。
- **バケツが触らない経路を分母に入れている**: 打鍵の 2 つ目以降で WM_PAINT で拾われた打鍵は、120 Hz で 40%、60 Hz で 88% あり、どれも `DispatchSlot` を通らない。A/B は経路別に出す（計画の受け入れ条件 2）。
  - 60 Hz で結果が消えた 13 件は、前の打鍵がどれも WM_PAINT で拾われていた。バケツでは直らず、debounce の直し方だけが効く見込み。
- **Preedit を外すと IME の主経路が打鍵の時刻を持たない（争点 5）**: egui 0.37.0 の `TextEdit` は、Preedit で入力欄のバッファを書き換える（`text_edit/builder.rs` の `ImeEvent::Preedit` の処理で確かめた）。
  - Preedit も数える。BackSpace のキーリピートは Key の repeat press なので、これも数える。release は数えない。
  - 時刻の消費の規則（1 フレームで消費する）を、計画に足した。
- **GCRA と現行の差（争点 3）**: 差が出るのは、gate が閉じている間に迂回が来る列だけである。
  - 「`next_allowed` を今より前へ戻しうる」は、`set_min_interval` で T が縮んだときだけ真である。
  - 容量 2 では、許容幅を判定時の T で計算する。そのため T の変更は即時に効き、遅れの取り戻しで間隔 T 未満の 2 枚を許す。契約②の「次の dispatch から完全反映」と「下限間隔」の文言を、計画で書き直す。
- **`last_input_at` の参照の漏れ（争点 2）**: `search_state.rs` の doc（show を跨ぐ stale の注意書き）、`poll` と `next_deadline` の 2 箇所、`next_deadline(Duration::ZERO)` の渡し方が漏れていた。計画の変更点へ入れた。

壊せなかった:

- 打鍵が subclass に届いた時刻は、製品の状態として残っていない（`rx_key` の trace 用の時刻だけがある）。
- debounce 用を別のフィールドにする方針。
- 容量 1 の GCRA は、迂回を除けば現行と一致する。
- テストの本数と迂回の呼び出し点。
- 実 config と機体の前提。

⚠️（計画で扱う）:

- 反事実の割合は近似で、誤差はバケツに不利な向き。→ 実機の A/B で測る。
- subclass の受信より前の遅れ（イベントループが塞がって溜まる分）は戻らない。→ `since_keystroke_us` を trace に足して測る。
- WAKE_TRACE の行が送信の前に書かれ、計器が gate の間隔を伸ばしうる。→ 腕どうしで同じ計器なので、差分で読む。
- WM_PAINT の遅れの原因。→ 範囲外（「測っていないもの」）。
- 器の注入では IME の Preedit を測れない。→ 単体テストで縛る。

## 未解決の疑問（計画の未確定で決めた）

- バケツの容量（2 で足りるか）と、迂回の dispatch がトークンを消費するか。
- バケツの採否を、何で決めるか。
  - 打鍵のフレームの拾いと、結果が消える打鍵の件数で効果を見る。
  - ポインタ移動中の間隔の p50 と paint 占有で、回帰が無いことを見る。
- 打鍵の時刻を、どの `NativeInput` で更新するか。Text・Key の press・IME の Commit が候補である。Key の release と Preedit は外す。
