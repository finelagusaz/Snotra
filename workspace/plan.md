# 計画: #1617 — debounce を打鍵の時刻で判定し、gate を容量 2 のトークンバケツにする

## 目的と受け入れ条件

**直すもの**: 120 Hz・Δ 20 ms の続けた打鍵で、打鍵の結果が一度も出ない失敗を直す（#1627 で測った）。

**起きていたこと**:

1. 前の打鍵のフレームが gate を待つ。
2. そのぶん 2 つの打鍵のフレームの間隔が、debounce の発行の間隔 15 ms を割る。
3. 後の打鍵の検索が trailing に回る。

**直し方**（利用者の裁定で 2 つとも入れる）:

- (1) debounce の判定を、subclass が打鍵を受けた時刻で行う。
- (2) 配送の gate を、容量 2 のトークンバケツ（GCRA）にする。

受け入れ条件:

1. **debounce**: Δ 20 ms・120 Hz で、「前の打鍵のフレームの遅れで後の打鍵が trailing に回り、自分の結果が出ない」打鍵が 0 件になる。
   - 腕 B と腕 D で数える（数え方は `C:/tmp/snotra-1617/verify3.mjs` の経路 1 と同じ）。
   - あわせて、自分の結果が出ない打鍵の件数が腕 A より減る。
   - **実測ではこの後段は未達だった**（120 Hz で 11 → 12、60 Hz で 9 → 9）。前段（フレームの遅れで間隔が縮んで見える形が 0 件）は満たした。この測定では基準の群でも前段の形が 3 件しか無く、残りの多くは次の打鍵の検索に追い越された形だった。PR 本文に明記する
2. **バケツ**: Δ 20〜80 ms の続けた打鍵で、腕 D の打鍵のフレームの拾いの p90 が、腕 B より大きくならない。gate を待った打鍵の件数（#1627 の広い窓の定義）が、腕 B より減る。どちらも 120 Hz と 60 Hz で確かめる。
3. **洪水の上限（#737 の基準）**: ポインタを results の上で動かし続ける間、次の 2 つを満たす。どちらも 120 Hz と 60 Hz で確かめる。
   - 腕 D の main と results の `SNOTRA_EGUI_REPAINT` の間隔の p50 が、下限間隔より 0.5 ms 以上小さくならない。
   - paint 占有（`SNOTRA_EGUI_PAINT_TRACE` の所要の和 ÷ 経過時間）が、腕 A の 1.1 倍を超えない。
4. **純粋な部分のテスト**: `DispatchSlot` の GCRA と、打鍵の時刻を消費する規則を、時刻を固定した単体テストで縛る。
5. **記録**: 測定値を `PERFORMANCE.md` の末尾の新しい H2 に記録する（バケツを外したので、契約②の文言は変えない）。

## 変更するファイル

- `snotra-egui-runtime/src/windows_ime.rs`
  - subclass が `NativeInput` を送るとき、受けた時刻（`Instant`）を添える。時刻はメッセージ 1 つにつき 1 回取る（`ime_subclass_proc` の送信ループの前）。
  - `PlatformIme::drain` は `(Instant, NativeInput)` を返す。
- `snotra-egui-runtime/src/runtime.rs`
  - `drain_native_ime` が、打鍵の時刻の最新値（`pending_keystroke_at: Option<Instant>`）を保持する。
  - **消費点は `render` の `input.take` の直後**とし、`Option::take` で `RuntimeFrame` のフィールドへ移す（`render` は drain → `input.take` → `RuntimeFrame` 構築 → `run_ui` の順・runtime.rs の `render`）。`view.update` の呼び出しで消費する形にしない。`on_input_changed` は入力欄が変化したフレームでしか呼ばれないので、そこで消費すると、変化の無いフレームの時刻が次のフレームへ持ち越されるため。
  - `RuntimeFrame` に `keystroke_at()` を足す。中身は、このフレームまでに回収した打鍵のうち最後のものの、subclass の受信時刻である。
  - どの入力を打鍵として数えるかは、純粋な関数 `counts_as_keystroke(&NativeInput) -> bool` に置く。数えるのは Text・Key の press（repeat を含む）・IME の Preedit と Commit で、Key の release は数えない。
  - 時刻の保持と消費は、純粋な小さい型に切り出して単体テストで縛る（1 回の消費で空になる・最新を取る）。
- `snotra-egui-runtime/src/repaint.rs`
  - `DispatchSlot` を GCRA にする。`next_allowed` を理論上の到着時刻 `tat` に替え、容量は定数 `BURST = 2` とする。
  - `target(T)`: 迂回の予約は deadline。そうでなければ `pace(deadline, tat − (BURST−1)·T)`。`Instant` から引く計算は `checked_sub` で行い、起点より前になるなら起点に丸める。
  - `dispatched(now, T, bypass)`:
    - 迂回しない dispatch: `tat = max(tat, now) + T`。
    - 迂回の dispatch: `tat = max(tat, now + T)`。gate（`tat − T`）が迂回の時刻を超えないので、後続の迂回しない要求を迂回の時刻より後へは押さない（実装で確かめて、当初の「1 刻みまで」より強い形と分かった）。迂回が積み重なって gate を待つ要求が後ろへ押され続けないため。
  - 契約②を指す doc と、テスト 5 本を GCRA の性質で書き直す。上限のテストは窓の形で書く。窓 W の中の dispatch は W/T + 2 枚以下になる（「隣り合う dispatch の間隔が T 以上」は先頭の 2 枚で偽になる）。
- `snotra-egui-runtime/CLAUDE.md`: 「配送の規律（フレームスケジューリング契約）」の下限間隔の文言を、バケツの形（洪水の間は 1 刻みに 1 枚、間が空いた後は 2 枚まで即時）に書き直す。`min_interval` の変更の反映の文言も、GCRA で正しい形に直す。
- `src-tauri/src/egui_shell/view.rs`: `frame.keystroke_at()` を、controller の `on_input_changed` へ渡す。
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs`
  - `on_input_changed` は、打鍵の時刻（無ければ `Instant::now()`）から debounce の経過を作る。
  - `poll_search_debounce` と `next_deadline` は、新しいフィールド `debounce_input_at` から数える。
  - `last_input_at`（`since_key_us` の始点）は今のまま残す。
  - `egui_input:changed` の trace に `since_keystroke_us`（打鍵の受信からフレームまで）を足す。
- `src-tauri/src/egui_shell/launcher_controller.rs`: フィールド `debounce_input_at` を足す。
- `src-tauri/src/egui_shell/launcher_controller/frame_stages.rs`: フィールドを分解するパターンに `debounce_input_at` を足す。
- `src-tauri/src/egui_shell/launcher_controller/activation/tests.rs`: `on_input_changed` の読み出しの順序を縛るソーステキストの検査を、新しいフィールドへ合わせる。
- `src-tauri/src/egui_shell/search_state.rs`: 640 行付近の、`last_input_at` の stale についての doc が新しいフィールドにも当たるかを確かめ、要れば直す。
- `docs/architecture.md`: 73 行の「`RequestRedraw` 配送の下限間隔＝フレーム上限」を、バケツの形（洪水の間は 1 刻みに 1 枚、間が空いた後は 2 枚まで即時）に直す。シーケンス図（迂回の wake）は、迂回を残すので変えない。
- `PERFORMANCE.md`
  - 末尾に新しい H2 を足し、A/B の結果を記録する。
  - 「計測と受け入れ基準」の「操作中の上限（2026-07-26・release・#737 実測）」の、gate の形の記述を直す。
  - #1599 の節の「経過は打鍵を処理したフレームの時刻の差」という記述に、注記を添える。

`SPEC.md` は変えない（debounce と gate の形は、`SPEC.md` に書かれていない）。

迂回の関数（`wake_bypassing_gate`）は残す。そのため、「下限間隔（gate）を待たない」と書いた次の doc は、真のままなので変えない（`prose:sweep` で確かめた）: `src-tauri/src/egui_shell/mod.rs`・`search_worker.rs`・`window_coordinator.rs`・`view.rs`。

語「下限間隔」は、刻み T の名として使い続ける。契約②の文言で「洪水の間の間隔の下限で、間が空いた後の 2 枚は T 未満で出うる」と定義し直す。42 行の使用箇所のうち、`PERFORMANCE.md` の過去の記録は歴史として残す。

## 実装の順序

### フェーズ 1: debounce を打鍵の時刻で判定する

- [x] `counts_as_keystroke` と、打鍵の時刻の消費（`runtime.rs`）の単体テストを先に書き、空の実装に当てて落とす（Red）
  - 結果: 3 本のうち 2 本が空の実装で落ちた。「離しだけなら残さない」の 1 本は空の実装でも通るが、これが捕まえるのは「何でも記録する」実装である。egui 0.37 の `ImeEvent::DeleteSurrounding` も、入力欄を書き換えるので数えることにした
- [x] subclass の受信時刻を添えて送り（`windows_ime.rs`）、`RuntimeFrame::keystroke_at` を足す（Green）
- [x] `view.rs` → `on_input_changed` へ渡し、`debounce_input_at` で debounce を駆動する。`egui_input:changed` に `since_keystroke_us` を足す。ソーステキストの検査を直す
  - 呼び出し側のテストは、ソーステキストの検査（打鍵の時刻の取り出し → 経過の読み出し → 更新 → 渡しの順）で縛った。controller は `AppHandle` を要し、単体テストの席が無い。`search_state.rs` の doc の、`poll` の起点の名指しも直した
- [x] `cargo fmt` / `clippy` / `test`（変更した crate）を手で通し、コミットする。release を建て、`C:/tmp/snotra-1617/bin/snotra-B-debounce.exe` へ写す

### フェーズ 2: gate を容量 2 の GCRA にする

- [x] `DispatchSlot` の GCRA の単体テストを先に書き、今の実装に当てて落とす（Red）。テストする性質は次の 4 つ:
  - 間が空いた後は 2 枚まで即時に出る。
  - 3 枚目は 1 刻み待つ。
  - 洪水の間は、窓 W の中で W/T + 2 枚以下（長い目の率は 1/T）。
  - 1 刻みの内に迂回が n 回来ても、gate を待つ要求を迂回の時刻より後へは押さない（空のバケツと空でないバケツの両方で）。
  - T を変えると、次の判定から新しい T で数える。
  - 結果: シグネチャだけ新しい形にし、中身を今の gate のままにした実装に当てて、GCRA に固有の 4 本が落ちた（Red）。迂回の性質の 1 本は、今の gate でも通る形だったので、空でないバケツの場合を足して強めた
- [x] `DispatchSlot` を GCRA にする（Green）。repaint.rs の doc と `snotra-egui-runtime/CLAUDE.md` の契約②を書き直す
- [x] 手で検査を通してコミットし（`5261c5a0`）、release を `C:/tmp/snotra-1617/bin/snotra-D-both.exe` へ写す
- [x] 測定の結果でバケツを外す（`5261c5a0` を revert する）。`DispatchSlot` の doc に、採らなかったことと記録の節名を 1 行で書く
  - 理由: 受け入れ条件 3 を割った（ポインタの洪水の paint 占有が腕 A の 1.35〜1.37 倍）。条件 2 の効果もほとんど無かった（打鍵の拾いの p90 の差は −0.7〜+0.5 ms）。下の（裁定）を参照
  - ADR は書かない。`.claude/rules/adr.md` の 3 つ目の条件（分岐点の 1 行のコメントで守れる）に当たるので、`DispatchSlot` の doc と `PERFORMANCE.md` に置く

### フェーズ 3: A/B を測る（リポジトリの外の器）

- [x] 器を書き直す（`C:/tmp/snotra-1617/`: `Harness.cs`・`measure.ps1`・`analyze.mjs`）。先頭の doc に撤去条件（PR を作ったら、生ログを除いて消す）を書く。
  - `measure.ps1` に `-Arm` で腕を選ぶ引数を足す。
  - ポインタの洪水のモード（`SetCursorPos` を約 1 kHz で 3 秒、results の上で動かす）を足す。
  - `SNOTRA_EGUI_PAINT_TRACE` を立てる。
- [x] 器の自己確認: 腕 A・120 Hz で 1 巡と洪水 1 回を回し、欠落 0、洪水で results のフレームが毎秒 87 枚出ることを確かめた（ログ `120hz-A-20261209-174558`）
- [x] 実 `%APPDATA%\Snotra` の 3 ファイルの SHA-256 を前後で照合する（一致）。そのうえで、120 Hz と 60 Hz で、腕 A・B・D を回した
  - 打鍵: Δ 20・30・50・80・300 ms × Unicode / VK × 各 10 巡
  - ポインタの洪水: 各 5 回
- [x] 受け入れ条件 1〜3 を集計する
  - 条件 1（debounce）: 腕 B で、フレームの遅れで打鍵の間隔が縮んで見える形は 0 件になった。Δ 20 ms で trailing に回った打鍵は 120 Hz で 10 → 5、60 Hz で 7 → 3 に減った。残りは、subclass の受信どうしの間隔が 15 ms を割ったもの（注入の器の遅れと、イベントループが塞がって受信が遅れたもの）である
  - 条件 2（バケツ）: 打鍵の拾いの p90 は、腕 B との差が −0.7〜+0.5 ms で、ほとんど変わらなかった
  - 条件 3（洪水の上限）: 腕 D で割れた。120 Hz で results のフレームが毎秒 86 → 121 枚、paint 占有が 22.0% → 30.1%。60 Hz は 11.7% → 15.8%

### フェーズ 4: 記録する

- [x] `PERFORMANCE.md` に新しい H2（採用した debounce の直しと、採らなかったバケツ）と、既存の記述への注記を書く。`npm run governance:check` を通す
  - 結果: 「採用: 検索の debounce を打鍵を受けた時刻で判定する（#1617・2026-12-09 計測・GPDWINMINI）」と「不採用: 配送の gate をトークンバケツにする（#1617・2026-12-09 計測・GPDWINMINI）」の 2 つの H2 にした（`DispatchSlot` の doc が後者を名指すため）。#1599 の節の「経過は打鍵を処理したフレームの時刻の差」に注記を添えた。「計測と受け入れ基準」の #737 の記述は、gate を戻したので変えない

## 不変条件と異常系

- 洪水の間の上限は、1 刻みに 1 枚のまま変えない（GCRA の長い目の率は 1/T）。これを単体テストと受け入れ条件 3 で縛る。
- 予約の単一スロット（#711）を保つ。deadline は早い方へ畳み、迂回のフラグは OR で、dispatch で予約ごと空にする。
- `min_interval` が変わったら、次の判定から新しい T で数える。
- 打鍵の時刻が無いフレーム（貼り付けをキーボード以外から行った、プログラムからの変更など）は、今と同じくフレームの時刻で判定する。
- 打鍵の時刻は 1 フレームで消費する（消費点は `render` の `input.take` の直後）。次のフレームへ持ち越すと、後の変更が古い時刻で判定される。
- 打鍵の時刻が前回の `debounce_input_at` より前になる場合がある。前回の変更がフレームの時刻に落ち、次の打鍵が `run_ui` の最中に届いたときである。このときは経過を 0 とし（`saturating_duration_since`）、`debounce_input_at` は後退させない（`max` を取る）。
- `on_input_changed` の `next_deadline(Duration::ZERO)` は、`next_deadline(debounce_input_at.elapsed())` に直す（打鍵の時刻から数えるので、0 ではない）。
- 契約②の文言には、次の 2 つの例外を書き添える。
  - T が変わった直後には、早い 1 枚が出うる。外部のイベント（モニターの移動など）でしか起きない。
  - 即時に続けて送る 2 枚目が、tao で 1 回に畳まれうる（その場合トークンが無駄になるだけで、上限は保たれる）。
- `since_key_us` の始点（`last_input_at`）は動かさない。
- 実 `%APPDATA%\Snotra` は読むだけにする。リフレッシュレートは、測定の後に（失敗しても）元へ戻す。画面がロックされた巡は捨てる。

## テスト方針と検証コマンド

- 単体テスト:
  - `repaint.rs`: GCRA の性質（上の 4 つ）と、予約の畳み込み。
  - `runtime.rs`: `counts_as_keystroke` の真偽表と、時刻の消費（1 回で空になる・最新を取る）。
  - `search_flow` 周り: 打鍵の時刻の差で leading が決まり、フレームの時刻の差では決まらないこと。`Debouncer` は純粋なので、呼び出し側が渡す経過を縛る形にする。
- 変異注入は `/implement`「3b. 委譲へ渡すもの」の委譲先が行う。たとえば、`BURST` を 1 に戻す・消費を持ち越す・Preedit を数えない。
- 検証は `docs/build-commands.md`「変更後の検証チェックリスト」のカテゴリ A・B・C・E・F。C は、打鍵の経路と表示に触れるので smoke を回す。
- 実機の A/B はフェーズ 3 で行う。

## SPEC.md・関連文書の更新

- `SPEC.md`: 変えない。
- `snotra-egui-runtime/CLAUDE.md`: 変えない（バケツを外したので、契約②は元のまま）。
- `PERFORMANCE.md`: 上記のとおり。
- `docs/glossary.md`: 変えない（「トークンバケツ」「GCRA」は標準の語で、ほかのファイルにも既にある語ではない）。

## 新しく導入する用語

- 「トークンバケツ」（token bucket）と「GCRA」: 標準の語なので (A) に当たる。初めて書く箇所で、括弧に一言の説明を添える。
- 「打鍵の時刻」（subclass がキーボード入力を受けた時刻）: 語の組み立てで言えるので (A)。ほかのファイルにある語ではないので、glossary には足さない。

## 未確定（実装前に潰す）

- [x] （裁定）#1617 の実施条件の扱い — #1627 で条件②が立った。利用者は「立つことは確認したけど、対応はしない？」と問い、続けて「マージしたら /start-issue 1617 で進めて」と答えた（2026-12-09）
- [x] （裁定）直し方 — 2026-12-09 に AskUserQuestion で「debounce を打鍵時刻で判定（issue に無い案）/ issue の案（トークンバケツ）/ 両方」と問い、回答は「両方を実装する」
- [x] （裁定）バケツの採否（測定の後）— 2026-12-09 に AskUserQuestion で「腕 D は打鍵の拾いにほとんど効かず、ポインタの洪水の paint 占有が 1.35〜1.37 倍で基準を割った。バケツをどうするか（外す / 遅れを取り戻さない形で測り直す / 基準を見直して採る）」と問い、回答は「バケツを外す」。gate の変更を revert し、#1617 は debounce の直しで閉じる
- [x] 迂回の dispatch をバケツにどう数えるか — `tat = max(tat, now + T)` とする。今の gate（`next_allowed = now + T`）と同じく、後続を 1 刻みまでしか押さない形である。
  - 初めは「通常の dispatch と同じに数える（`tat = max(tat, now) + T`）」と決めていた。計画準拠レビューの指摘を再照合して、改めた。
  - 同じ形にすると、1 刻みの内に迂回が n 回来るたびに tat が n 刻み進み、gate を待つ要求が後ろへ押され続ける。60 Hz・Δ 20 ms では、迂回が毎秒約 43 回出る（research.md の表から換算）。gate を待つ要求の取り分が、今の毎秒約 60 回より大きく減る。
  - 迂回の要求の数は打鍵の速さに比例するので、どちらの形でも洪水の長い目の率は 1/T のままである。
- [x] 容量 — 2。issue の案のとおりにした。容量を上げると洪水の始まりに出る枚数が増え、受け入れ条件 3 の paint 占有に直接効く
- [x] 打鍵として数える入力 — Text・Key の press（repeat を含む）・IME の Preedit と Commit。数えないのは Key の release。理由は次のとおり（敵対的調査の争点 5、egui 0.37.0 の `TextEdit` で確かめた）。
  - Preedit は入力欄のバッファを書き換えるので、外すと IME の入力が打鍵の時刻を持たない。
  - release は入力欄を変えない。
- [x] IME の入力を測る手段 — Unicode と VK の注入では、IME の Preedit の経路を測れない。単体テスト（`counts_as_keystroke` が Preedit を数える）で縛り、実機の IME は「測っていないもの」に書く

## plan-review 結果

- リスク: 高（repaint の worker の状態機械・`RuntimeFrame` の公開面・runtime と src-tauri の間のインターフェースを変える）
- レビュー方式: 計画準拠レビュー 1 体（人の裁定が計画の前提にあるため Step 2）
- エージェント数: 1（`workspace/plan-review-1617-impl.md`）

### 要対処

- 打鍵の時刻の消費点が決まっていなかった — 計画を修正した（`render` の `input.take` の直後）。
  - 再照合した根拠: `runtime.rs` の `render` は drain → `input.take` → `RuntimeFrame` 構築 → `run_ui` の順に進む。`view.rs` は `response.changed()` のときしか `on_input_changed` を呼ばない。
- 迂回を通常の dispatch と同じに数えると、gate を待つ要求が後ろへ押され続ける — 計画を修正した（迂回は `tat = max(tat, now + T)`）。
  - 再照合した根拠: 今の `dispatched` は `next_allowed = now + min_interval` で、迂回がいくつ来ても押す量は 1 刻みまでである。
- 上限の単体テストの形 — 計画を修正した（窓 W で W/T + 2 枚以下）。
  - 再照合した根拠: GCRA で容量 2 なら、間が空いた後の 2 枚は間隔 0 で出る。

### 軽微

すべて計画に反映した。

- 打鍵の時刻が前回より前になる場合の扱い（`saturating_duration_since` と `max`）。
- `next_deadline(Duration::ZERO)` を、打鍵の時刻からの経過に直す。
- `Instant` の引き算は `checked_sub` で行う。
- T が変わった直後の早い 1 枚を、契約②に書き添える。
- 時刻はメッセージ 1 つにつき 1 回取る。
- `counts_as_keystroke` の真偽表に Text を含める。
- `counts_as_keystroke` が「入力欄を変える入力」より広い件と、hide 中に回収した時刻の持ち越し（打鍵のイベントと整合するので無害）は、変えない。

### 未検証

- 即時に続けて送る 2 枚目の `RequestRedraw` が、実際にフレームになるか（tao で畳まれうる）。フェーズ 3 の A/B で、バケツの効果として測る。
- egui が内部で discard のパスを出すか。消費点を `render` に置いたので、パスの回数に依らない。
- 60 Hz で、迂回が tat を押して悪化する件数。迂回の扱いを改めたので、フェーズ 3 で腕 B と比べる。

### 判断

- 実装着手: 可（人間の承認待ち）

## 検証とレビューのラウンド

- [x] ラウンド 1 — アンカー `9358e160` / ツール green（A・C・E・F。smoke:startup と smoke:egui を含む）/ 委譲の指摘 11 件（High 1・Medium 2・Low 8）。直したのは 8 件: 訳語「腕」を「群」に（H1）／検知器の無い変異のうち、`max` を外す・`next_deadline` を 0 に戻す・`DeleteSurrounding` を数えない・消費点を外す、に検査を足した（M1。足した検査は変異で assert の赤になることを主が確かめた）／受け入れ条件 1 の後段が未達であることを計画に書き、PR 本文へ運ぶ（M2）／表のラベル・内訳・`dropped` のレート・WM_PAINT の割合の群・過去の節の 2 か所の注記・計画の古い記述（L0〜L4・L7）。残したのは 3 件: L5（hide をまたぐ打鍵の時刻が show の最初のフレームで期限を 0 にしうる）・L6（`keystroke_at` は入力欄を変えた打鍵とは限らない）・L8（同じフレームの `poll` が受信からの経過で trailing を撃つ）。どれも計画で受容済みか、正しい挙動である。変異 (d2)（綴りを残して `keystroke_at` を無視する）は、ソーステキスト検査の限界として検知器が無いまま残す / 変異注入: 10 種のうち 4 種を既存の検査が検知した / 実地の確かめ: 検知器の働きを述べる doc を、変異 (a)(d)(e) で確かめた
- [x] ラウンド 2 — アンカー `7942c07c` / ツール green（A・E・F。製品コードはテストと文書しか変えていないので C は回さなかった）/ 委譲: 足した検査が変異 c・c2・a2・f・g をすべて assert で捕まえた。新しい所見は Low 4 件（言い回しと計画の中の件数）で、挙動を変えないので直さない
- [x] 軸の違うレビュー — 立った条件: (1) 委譲の所見 L5・L6・L8 と変異 d2 を主の判断で残した。対象 `feat/1617-gate-first-frame-immediate`（`7942c07c`）に `/code-review high`。指摘 4 件（nit 4）。直したのは 3 件: 残りが 0 の期限を `on_input_changed` で再要求しない（同じフレームの段 27 の `poll` が trailing を撃つ。間に早期 return が無いことを `view.rs` で確かめた）／`keystroke_at` の doc と `search_flow.rs` のコメントを、受信より後の遅れに限る形へ弱めた／`DispatchSlot` の doc から測定値の写しを消した。残したのは 1 件: 入力欄を変えないキーも打鍵として数える（委譲の L6 と同じ件で、計画で受容済み）
- [x] ラウンド 3 — アンカー `b50e0afb` / ツール red（`test:powershell` の 1 件。統合テストが本体を前面に出せず `Set-SnotraForegroundWindow` が false。並走していた `/code-review` と同じ時間帯で、前面化の失敗とみて次の版で単独に回し直す）/ 軸の違うレビュー（修正の差分に当て直し）: 指摘 4 件（important 1・nit 3）、4 件とも対処した: 打鍵として数える入力を、入力欄を書き換えるもの（文字・BackSpace と Delete の押下・IME）に絞った（文字 N と打鍵 N+1 の押下が同じフレームで回収されると間隔が縮んで見えるため。前のラウンドで残した L6 もこれで解消）／前のラウンドの、期限 0 を再要求しない形を戻した（段 22 と段 27 の並びに頼らないため）／`keystroke_at` の doc の「持ち越さない」と「打鍵でない変更なら None」を実態に合わせた。B 群として測った版が押下も数えていたことを PERFORMANCE.md に書いた
- [x] ラウンド 4 — アンカー `d3ca4e3c` / ツール green（A・C・E・F。単独で回し、前のラウンドで赤だった `test:powershell` も通った）/ 委譲: 絞った述語への変異 4 種がすべて assert で赤、壊れる入力経路なし。所見 Low 3 件（言い回し）は直さない / 軸の違うレビュー: 指摘 7 件（nit 7）。直したのは 5 件: show（`Focused(true)`）で hide 中に残った打鍵の時刻を捨てる／`received_at` を subclass の proc の入口で取る（IMM の読みを含めない）／数える入力の一覧の写しをやめて `counts_as_keystroke` を指す（runtime.rs の doc と PERFORMANCE.md）／`DispatchSlot` の doc を節を指す 1 行に／コードに残したレビューの経緯を消した。残したのは 3 件: 貼り付けなど打鍵の時刻を持たない変更の直後の打鍵はフレームの時刻から数える・混んでいる間は trailing が打鍵ごとに撃たれる（どちらも打鍵の時刻で数える設計の帰結で、起きるのはまれな場面）・期限 0 の再要求（前のラウンドで段の並びに頼らないため意図して戻した）
- [x] ラウンド 5 — アンカー `fda401e1` / ツール green（A・C・E・F）/ 委譲: `Focused(true)` で時刻を捨てる変更は壊す経路なし・検知器なし / 軸の違うレビュー: important 2 件（hide 中に mpsc に残った打鍵の時刻が捨てる処理の後に記録される・打鍵のフレームが 50 ms 以上遅れると入力のフレームの中で armed が切れてアイコン抽出のゲートが開く）と nit 2 件。上限の 5 サイクルで収束しなかったので止めて報告した
- [x] （裁定）収束しなかった後の進め方 — 2026-12-09 に利用者へ「1. 打鍵の時刻を leading の判定にだけ使う形に直してもう 1 周回す（おすすめ）/ 2. 今の状態で PR / 3. 別の方針」と問い、回答は「1」
- [x] 打鍵の時刻を leading の判定にだけ使う形に直した。`poll`・armed の窓・期限の再要求は `last_input_at`（フレームの時刻）に戻し、`Focused(true)` で時刻を捨てる処理は消した（leading の判定にしか使わないので、古い時刻は間隔を長く見せて leading にするだけ）。important の 2 件は、どちらも源が消えた。ソーステキスト検査を逆向きに直し（`poll` が `last_input_at` から数え、`debounce_input_at` を読まない）、取り違えの変異で assert の赤になることを確かめた。PERFORMANCE.md に、B 群として測った版との違いを書いた
- [x] ラウンド 6（利用者の指示による追加の 1 周）— アンカー `a8cf3419` / ツール green（A・C・E・F）/ 委譲: important 2 件の源が消えたことを `Debouncer` に照らして確認、時計の混在による矛盾なし、変異 5 種のうち 4 種を assert で検知（綴りを残す形 q2 は既知の限界）、所見は Low 3 件 / 軸の違うレビュー: important 0・nit 7（発行の間隔 15 ms が検索の頻度の上限として効かなくなった・doc の言い回し・写し・subclass の入口の時刻取得の費用など）。どれも挙動の後退ではないので直さず、設計の帰結は PR 本文の「残したもの」へ書く

## セルフレビュー

- リスク: 高
- plan-review: 計画準拠レビュー 1 体
- エージェント数: 1（3b の敵対的調査は別に 1 体）
- 要対処: 3 件。すべて計画へ反映した（消費点・迂回の数え方・上限のテストの形）
- 未検証: 2 枚目の `RequestRedraw` の畳み込みと、60 Hz の悪化の件数。どちらもフェーズ 3 で測る
- check スキル:
  - `/symmetric-check` と `/dry-check` は、計画の段階では自己照合で代えた。
    - 対称ペアは、打鍵の時刻の保持と消費。消費点を 1 か所に固定し、hide の経路でも消えないことを軽微に書いた。
    - 新しい関数は `counts_as_keystroke` と、時刻の保持型。同じ判定を手書きした既存コードは、`grep` で見つからなかった。
  - `/race-check` は、実装の差分に対して `/implement` で行う。
- 散文の全件列挙: 語 5 / 総件数 78 行 / ★未掲載 7（計画へ足した 2: `docs/architecture.md`・`search_state.rs` のパスの誤り。残る 5 件は真のままと判定し、計画に書いた）/ ☆行未掲載 0

## 承認

- [x] 承認済み — 2026-12-09 / 問い: "この計画を承認して、実装と測定に進んでよいですか？" / 回答: "ok"
