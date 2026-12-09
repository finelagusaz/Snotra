# 調査: #1617 の実施条件②を測る

## issue の要約

#1617（検討: 配送の gate を「最初の 1 枚は即時」の形にする）は「今は作らない」issue で、実施条件が 3 つある。
2026-12-09 時点（origin/main = `339b6494`）で 3 つとも立っていない。

- ① 迂回したい wake の 3 本目: 無い。`wake_bypassing_gate` の呼び出し点は `search_worker.rs`（`wake_main_bypassing_gate`）と
  `view.rs`（`wake_results_bypassing_gate`）の 2 本だけ。`baddb753`（#1616）以降、`snotra-egui-runtime/`・`src-tauri/src/egui_shell/`・`SPEC.md` に触れたコミットは無い
- ② 続けた打鍵・打鍵のフレーム自身の遅れ（gate 待ち）が体感か計測で問題になった: 記録が無い。
  `PERFORMANCE.md`「採用: 結果の wake を配送の下限間隔の外へ出す（#1612・2026-12-08 計測・HAL9000・60 Hz）」の「測っていないもの」に、
  「続けた打鍵」と「迂回の dispatch の後、1 刻みの内に来た打鍵のフレームの遅れ」が残っている
- ③ 契約②の条件付きの文言が別の変更の妨げ: open の issue・PR に無い

ユーザーの裁定（2026-12-09・`AskUserQuestion`）: 「条件②だけ先に測る」。製品コードは変えず、②が立つかを測って記録する。

## 関連するファイル・シンボル

- `snotra-egui-runtime/src/repaint.rs`
  - `DispatchSlot`（`request` / `target` / `dispatched`）: 単一スロット。gate を迂回しない予約は `pace(deadline, next_allowed)` で待ち、迂回の予約は deadline で出す。どちらの dispatch でも `next_allowed = now + min_interval` へ進める。初期の `next_allowed` は起動時刻、`min_interval` の初期値は 60 Hz のフォールバック
  - worker のループが dispatch のたび `SNOTRA_EGUI_WAKE_SEND window_id=… bypass_gate=…` を出す（`SNOTRA_EGUI_WAKE_TRACE`）。**行は `proxy.send_event` の前に書かれる**
- `snotra-egui-runtime/src/runtime.rs`
  - `on_window_event`: 各ウィンドウイベントの冒頭で `drain_native_ime` が subclass の入力を回収し、`handled || drained > 0` を返す。真なら `active.scheduler.request(Duration::ZERO)`（gate を待つ）。`input.rs` は tao の `KeyboardInput` / `ReceivedImeText` に false を返すので、打鍵そのものでは撃たない
  - `SNOTRA_EGUI_REPAINT window=… since_prev_ms=… causes=…`（`SNOTRA_EGUI_REPAINT_TRACE`）がフレームごとに出る
  - `RedrawRequested` arm が `SNOTRA_EGUI_WAKE_RECV` を出す（WM_PAINT 経由のフレームでも出るので、経路の区別には「直前に `WAKE_SEND` があるか」を使う）
- `snotra-egui-runtime/src/windows_ime.rs`: subclass は、変換が入力（events）を返したメッセージで `InvalidateRect` を呼ぶ。その WM_PAINT のフレームは scheduler を通らない。Unicode 注入でも `WM_CHAR` で呼ばれる（`VK_PACKET` の down/up は events が空で早期 return）。#1612 で Unicode の文字が WM_PAINT に拾われなかったのは実測で、コードが保証する差ではない
- **打鍵のフレームを起こす経路は少なくとも 3 つある**: ①後続のウィンドウイベントの drain → `scheduler.request(ZERO)`（gate を待つ）、②`InvalidateRect` の WM_PAINT（待たない）、③予約済みの別フレーム（キャレット点滅・debounce の再要求・egui の後続パス）が `render` の drain で拾う
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs`
  - `egui_input:changed`（`SNOTRA_TRACE`）: 打鍵を最初に拾ったフレームの中で出る。注入から到着までは「最初に拾ったフレームまでの遅れ」であって、gate 待ちそのものではない。gate 待ちと言えるのは、そのフレームの直前に迂回しない `WAKE_SEND` があり、それが前の dispatch から約 `min_interval` 後だった標本に限る。trace 行は `ts_ms`（epoch ms）を自前で持つ
  - `egui_search:settled` の `since_key_us`: 始点が「打鍵を処理したフレーム」なので、**打鍵のフレーム自身の待ちを含まない**（`PERFORMANCE.md`「採用: 検索 debounce の窓を縮める（#1599）」の「測っていないもの」）
- `src-tauri/src/egui_shell/launcher_controller.rs` `new_search_debounce`: 発行の間隔 15 ms・armed の窓 50 ms・leading 有効。15 ms より詰めた打鍵は trailing に落ちる
- `scripts/lib/SnotraSmoke.psm1`: `New-SnotraVerificationProfile` / `Start-SnotraProcess` / `Send-SnotraKey` / `Send-SnotraUnicodeText` / `Set-SnotraForegroundWindow` / `Wait-SnotraWindow` / `Assert-SnotraSessionUnlocked`（最後は export されていない。モジュールスコープから呼ぶ）
- `SPEC.md`「通常検索応答: 30ms未満（キー入力から候補更新）」

## 再利用できる既存のパターン

- #1612 の器（`PERFORMANCE.md`「打鍵から採り込みまでが約 1 フレーム遅れる機序（#1612・2026-12-08 計測・HAL9000）」の測定条件）:
  実 `config.toml` と `history.bin` を写した使い捨てプロファイル（`SNOTRA_CONFIG_DIR`。ホットキー Alt+F12・`auto_update` 無効）、v12 の `index.bin`、
  `SNOTRA_TRACE` + `SNOTRA_EGUI_REPAINT_TRACE` + `SNOTRA_EGUI_WAKE_TRACE`、stderr をパイプで受けて測る側が到着時刻を刻む、Unicode と VK の 2 通り、各 10 巡、
  実 `%APPDATA%\Snotra` の 3 ファイルの SHA-256 を前後で照合。スクリプトは使い捨てで残っていない（`C:/tmp` と一時領域を grep して不在を確認）
- 60 Hz の測定は、モニターのリフレッシュレートを 60 Hz に替えて取った（#1612。手段は記録に無い）
- **#1612 の器はそのまま再現できない。** `New-SnotraVerificationProfile` は最小の config を seed して `*.bin` を消すので、実 config の写しは自前で置く。実 `index.bin` は v10（先頭 `INDX` + 版 10）で、現行の `INDEX_CACHE_VERSION` は 12。v10 の読み込みは #1625 で撤去済みなので、写しても使えない。プロファイルで起動して v12 を建てる。実 config は `migemo_enabled = false`（#1612 の記述は「migemo 有効」。#1612 の測定時の config かは確かめられない）

## 技術的な制約

- **`Start-SnotraProcess` は stderr をファイルへリダイレクトする形しか持たない。** write-through のファイルで受けると、アイドルの後の 1 行目の待ちが製品の時刻をずらし、debounce の leading の判定を変える（`PERFORMANCE.md`「計測と受け入れ基準」の上の write-through の項・#1599）。パイプで受けるには `System.Diagnostics.Process` を自前で組む必要があり、`docs/build-commands.md`「エージェントが目視項目を自分で実施するとき」の「モジュールの関数だけで組む」から外れる。外れるのは起動だけで、打鍵注入はモジュールの `Send-Snotra*` を使い、ロック検出も呼ぶ
- **測定器が現象を動かしうる。** `WAKE_SEND` の行は送信の前に書かれるので、パイプの読み手が詰まると dispatch が遅れ、gate も押される。読み手は専用スレッドで常にドレインする
- **打鍵が gate を待つのは、前の dispatch から `min_interval` の内に打鍵が来たときである。** 300 ms 間隔でもキャレット点滅（約 0.5 秒周期）や表示直後の `Focused(true)` の dispatch の直後に落ちうる（頻度は未測定）。打鍵の間隔を振り、標本ごとに「直前の `WAKE_SEND` から打鍵までの経過」と「拾ったフレームの経路」を記録して分類する
- **打鍵のフレームが遅れると debounce が leading から trailing に落ちる。** 標本ごとに発行が leading か trailing かも残す
- **PowerShell からの 1 回の注入呼び出しに ms 級の所要がある。** 達成した打鍵の間隔を、注入時刻の差で記録する（設定値で代えない）。`Send-SnotraUnicodeText` は注入時刻を残さず、`Send-SnotraKey` が残すのも `SNOTRA_EGUI_INPUT_TRACE` を立てたときだけなので、測る側で刻む
- **`SNOTRA_EGUI_INPUT_TRACE` は系を乱す**（行ごとの書き込み）。率の回では立てない
- `SNOTRA_EGUI_*_TRACE` は空文字だけを未設定とみなす（`=0` でも有効）。`SNOTRA_TRACE` は `1|true|yes|on` だけを有効とみなす
- trace は利用者の実パスを載せる。生ログはリポジトリの外に置き、コミットするのは集計した表だけ（`docs/development-principles.md`「観測するとき」）
- 測定スクリプトは一時的な足場である。リポジトリの外（`C:/tmp/snotra-1617/`）に置き、撤去条件を doc に書く。`scripts/**` に置かないので、セーフティネットの範囲に入らない

## 未解決の疑問

- 「問題になった」の閾値。`SPEC.md` の 30 ms（キー入力から候補更新）が 1 つの錨。gate 待ちの額（1 打鍵あたり最大 1 刻み）をどう読むかはユーザーの裁定
- 60 Hz への切り替えを誰がどう行うか
- 続けた打鍵の間隔の帯

## 敵対的調査（3b）の所見と採否

出力: `workspace/adversarial-1617.txt`。所見は一次資料で裁定した。

壊せた（採用）:

- `windows_ime.rs` の所在の誤り（`src-tauri/` と書いていた）→ 直した。`ls` で確認
- Unicode でも `WM_CHAR` で `InvalidateRect` が走る → 採用。`windows_ime.rs` の `events.is_empty()` の早期 return と `InvalidateRect` を読んで確認。#1612 の Unicode と VK の差は競合の結果として読む
- 打鍵が `scheduler.request(ZERO)` を撃つのは drain で回収したとき（`runtime.rs` の `handled || drained > 0`・`input.rs` が `KeyboardInput` に false）。打鍵のフレームの経路は 3 つ → 採用。分類の手順を計画へ入れた
- `egui_input:changed` までの遅れは gate 待ちそのものではない → 採用。gate 待ちに帰属させる条件を受け入れ条件へ入れた
- 300 ms 間隔でもキャレット点滅・`Focused(true)` の dispatch の直後に打鍵が落ちうる → 採用（頻度は ⚠️ 未測定）。孤立した打鍵の標本も同じ分類にかける
- 実 config の `migemo_enabled = false`・実 `index.bin` が v10 → 採用（`grep` と先頭 8 バイトで確認）。v12 を建てる手順を計画へ入れた。#1612 の記述との食い違いは本計画の範囲外（測定条件に実値を書く）
- 読み手の詰まりが dispatch を遅らせる・leading/trailing の記録・env の判定の差 → 採用（制約へ）

壊せなかった: `Start-SnotraProcess` がファイルへのリダイレクトしか持たない（自前の起動が要る）／#1616 以降の関連コミット 0 件・迂回の呼び出し点 2 本／実施条件 3 つと「測っていないもの」の一致／`SNOTRA_EGUI_INPUT_TRACE` が系を乱す／現シェルに `SNOTRA*` の env が無い

⚠️（採否を保留し、計画の中で測る）: Unicode で WM_PAINT が負ける理由（tao を読んでいない）／#1612 が migemo 有効で測ったか（範囲外）／v12 をプロファイル起動で建てられるか（フェーズ 1 で確かめる）／300 ms 間隔で点滅が gate 内に落ちる頻度（`causes` と分類で見える）／60 Hz への切り替えの手段（裁定へ）
