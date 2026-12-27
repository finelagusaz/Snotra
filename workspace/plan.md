# 計画: #1686 「初期設定に戻す」を二段階押しに戻す

## 目的と受け入れ条件

`SPEC.md` §7.3 のとおりに直す（バグ修正。`SPEC.md` は変えない）。

- 初回クリックでは draft が変わらず、ボタンが確認テキストになる
- 確認中の再クリックで draft が既定値になる。saved は変わらない
- 3 秒たつと確認が解け、次のクリックはまた初回として扱われる。操作が無くても表示が戻る
- キーの押しっぱなし（キーリピート）は再クリックに数えない

## 変更するファイル

- `snotra-settings/src/app.rs`
  - 定数 `RESET_CONFIRM_SECS: f64 = 3.0`
  - `SettingsApp` に `reset_confirm_until: Option<f64>`（確認の期限。egui の `InputState::time` の秒。`None` は確認中でない）。`SettingsApp::new` で `None`
  - `SettingsApp::ui_impl` の status タイマーの隣: 期限を過ぎていれば `None` にし、まだなら `ctx.request_repaint_after(残り)` を毎フレーム出し直す
  - `SettingsApp::ui_impl` のフッターのボタン（`// Reset to default` の箇所）: 確認中は `TrKey::BtnResetDefaultConfirm` を表示する。クリック時は、確認中なら期限を `None` にして `reset_to_default()`、そうでなければ期限を「今 + 3 秒」にして `ctx.request_repaint()`。Enter / Space の `repeat: true` のイベントがあるフレームのクリックは無視する
  - テスト: `kittest_reset_to_default_makes_dirty` を 2 クリックへ直し、下の「テスト方針」の 2 本を足す
- `snotra-settings/src/i18n.rs`: `TrKey::BtnResetDefaultConfirm`（ja「本当に戻しますか？」/ en「Really reset to default?」）
- `snotra-settings/CLAUDE.md`「draft / saved 二重状態モデル」の Reset to default の項: 二段階押しであることを添え、挙動は `SPEC.md` §7.3 を指す

## 設計の判断

- 期限は `Instant` ではなく egui の時刻で持つ。kittest が実時間を待たずに進められる
- `status_timer` の形（`stable_dt` の減算 + 毎フレームの即時再描画）は写さない。3 秒間 60 fps で全面を描くことになる。減算のまま遅延予約と組むと、egui が眠った時間を `predicted_dt` に置き換えるので 3 秒にならない
- 文言は状態に保存せず毎フレーム `tr` から引く（言語を切り替えても合う）
- 確認の文言は、日英とも元の文言より長くする。RTL の並びで右端が固定なので、短いと左端を押した 2 回目が外れる。旧実装の「本当に初期設定に戻しますか？」は、最小幅 520 で未保存の表示との重なりが増えるので短くした
- ダブルクリックは 2 回のクリックとして実行する。`SPEC.md` は間隔を定めていない

## 不変条件と異常系

- 期限の判定はボタンを描く前に行う。後に置くと、眠っていた間に期限が切れた最初のクリックが実行になる
- 残りが 0 以下のまま `Duration::from_secs_f64` へ渡さない（負だと panic する）。先に解除する
- 予約は毎フレーム出し直す。別のフレームが割り込むと予約は消える
- 確認が解けるのは、実行・3 秒・プロセス終了だけである。タブ切り替え・保存・破棄・インポート・Escape・モーダルでは解かない（リセットは全タブに効くので、意味が変わらない）
- Backup タブではボタンが描かれないが、期限の処理は `ui_impl` の先頭側にあるので進む
- 最小化中は host が予約を捨てる。復帰のフレームで解除か再予約になる
- ホットキーの入力待ちは、初回クリックでは解けず、実行で解ける（`reset_to_default` が戻す）

## 実装の順序

### フェーズ 1: テスト（Red）

- [x] `kittest_reset_to_default_makes_dirty` を 2 クリックの検査へ直す（初回で draft が不変・確認ラベル、再クリックで既定値・saved は不変・元のラベルへ戻る）
- [x] `kittest_reset_confirm_expires_without_input` を足す
- [x] `kittest_holding_a_key_does_not_confirm_reset` を足す
- [x] 実装前に赤になることを確かめる

### フェーズ 2: 実装（Green）

- [x] `i18n.rs` に文言を足す
- [x] `app.rs` に期限の状態と処理を足す
- [x] `snotra-settings/CLAUDE.md` の項を直す

### フェーズ 3: 検証

- [x] `docs/build-commands.md`「変更後の検証チェックリスト」の A（snotra-settings）を回す
- [x] カテゴリ D: 分離プロファイルで設定画面を起動し、日英・既定の幅・最小幅で確認の文言を目視する。マウスに触れずに約 3 秒で表示が戻ることを見る

## テスト方針と検証コマンド

- 二段階: 上のとおり。実行後の表示言語は OS の言語になるので、実行後のラベルは `harness.state().tr` で引く
- 自動解除: 初回クリックの後、`try_run()` が収束し（描き続けない）、ROOT の `repaint_delay` が 0 より大きく 3 秒以下（起こす予約がある）。入力なしで 3 秒を十分に超えるまで `step()` し、元のラベルへ戻る。その後の 1 クリックでは draft が変わらない
- 押しっぱなし: ボタンへフォーカスし、Enter の押下を release なしで続けて送っても実行されない。release してからもう一度押すと実行される。Space も同じに見る
- 時刻はステップ数を期限ちょうどに合わせない（`.click()` の直後の `step()` は複数フレーム進む）
- コマンド: `npm run verify:tree`、`cargo test -p snotra-settings`、`cargo doc --workspace --no-deps --document-private-items`
- kittest は `host.rs` の予約から起床までを通らない。そこは目視で見る

## 関連文書

- `SPEC.md`: 更新しない（実装を記述に合わせる）
- `snotra-settings/SETTINGS-DESIGN.md`: 更新しない（色や部品を足さない）

## 未確定（実装前に潰す）

- [x] キーリピートを塞ぐか — 塞ぐ。1 回の押下は `SPEC.md` §7.3 の「再クリック」に当たらない。egui は `Event::Key` の `repeat` を自分で埋める（egui 0.37.0 の `input_state/mod.rs`）ので、イベントを見るだけで判定できる
- [x] 確認中のほかの操作で確認を解くか — 解かない。`SPEC.md` の解除条件は 3 秒だけである

## 承認

- [x] 自己承認 — 2026-12-27 / 仕様変更: なし — `SPEC.md` §7.3 の記述に実装を合わせるバグ修正で、変更ファイルに仕様書を含まない / 戻せない変更: なし — 永続形式・識別子・キー形式に触れない / 人の裁定: なし

## plan-review 結果

- リスク: 高（状態遷移を足す）
- レビュー方式: 独立導出1体（workspace/plan-review-reset-two-step.txt）
- エージェント数: 1

### 要対処
- なし。導出したファイルとシンボルは、この計画と一致した

### 軽微
- `status_timer` も表示中は毎フレーム描く。#1686 の範囲外

### 未検証
- `host.rs` の予約から起床までと、確認の文言の幅。フェーズ 3 の目視で見る

### 判断
- 実装着手: 可

## check スキルの結果

- state-check: 状態は設定画面の中だけにあり、`SPEC.md` §8.6 の検索 UI の状態モデルに触れない。ホットキーの入力待ち・未保存・モーダル・Backup タブ・read 失敗ガードとは同時に成り立ち、どれも確認の意味を変えない（上の「不変条件と異常系」）。設定画面は開くたびに別プロセスなので、再表示で残る経路は無い
- symmetric-check: 立てるのは初回クリックの 1 か所、解くのは実行と期限切れの 2 か所。立てたまま戻らない経路は無い（期限は絶対時刻で、描くたびに判定する）

## セルフレビュー

- リスク: 高
- plan-review: 独立レビュー1体
- エージェント数: 1
- 要対処: 0 件
- 未検証: `host.rs` の経路と文言の幅（目視で見る）
- check スキル: /state-check, /symmetric-check
- 散文の全件列挙: 語 5 / 総件数 21 行 / ★未掲載 3（計画へ足した 0。どれもクリックの回数に触れず、変更後も真） / ☆行未掲載 0（計画へ足した 0）

## 検証のラウンド

- ラウンド 1: sha b141ebb5 / ツール green（A・E・F） / 指摘 Medium 1・Low 2・⚠️ 3（Critical・High 0） / 直した 2（期限のテストが、判定をフッターの後ろへ移す変異と長すぎる秒数を見逃す穴・リピートの判定を Enter / Space に絞る） / 生存した変異: 上の穴の 2 種と、最後の `request_repaint()` を消す等価な変異 / 実地の確かめ: egui 0.37.0 のリピートの扱いと予約の消え方は、述べたとおりだった
- 目視（分離プロファイル・日英・幅 760 と 520・100%）: 初回で確認の文言に変わり、無操作で約 3 秒後に戻り、再クリックで実行された。確認中 2 秒の CPU 時間は 15〜63 ms。幅 520 では、もとからある未保存表示との重なりが約 28 px 広がる（確認中だけ）
