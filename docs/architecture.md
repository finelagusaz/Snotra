# アーキテクチャ

## プロジェクト概要

Snotra は Windows 専用のキーボードランチャー。全層 Rust（Tauri v2 ランタイム + egui/softbuffer 検索 UI）。システムトレイ/グローバルホットキー/IME などの Windows 固有機能は `windows` クレートで直接実装。グローバルホットキー（既定: `Alt+Q`）で検索ウィンドウを表示し、検索と起動を行う。

## ディレクトリ構成

```
Snotra/
  Cargo.toml              # workspace（製品 5 crate）
  snotra-core/            # 純ロジック lib crate
  snotra-egui-raster/     # egui の出力の CPU ラスタ（egui だけに依存）
  snotra-egui-runtime/    # Tauri native Window向けegui/softbuffer接着層
  src-tauri/              # Tauri v2 バイナリ crate（egui_shell = 検索 UI）
  snotra-settings/        # egui 設定バイナリ（GPU を使わず CPU で描く。版数・About はサイドバー表示）
  package.json            # node（セーフティネット vitest + @tauri-apps/cli）
```

Cargo ワークスペース構成で、純ロジックライブラリ（`snotra-core`）、Tauri バイナリ（`src-tauri`）、設定 GUI（`snotra-settings`）を分離。検索 UI は `src-tauri/src/egui_shell/`（egui + `snotra-egui-runtime` の softbuffer 提示と `snotra-egui-raster` の CPU ラスタ）で、`Engine` を直接呼ぶ（IPC は無い）。設定は egui ベースの別プロセスで（版数・About 情報はサイドバーに表示）、`config.toml` ファイルを介して本体と連携する。

## レイヤー構成

```
┌───────────────────────────────────────────────────────┐
│  src-tauri/ (Tauri v2 binary crate)                   │
│  egui_shell/* (検索 UI・softbuffer) ← snotra-egui-runtime │
│  commands/* (共有 core 関数)  ←  state.rs (Mutex<Engine>) │
│  platform/*  (Win32 message loop / hotkey / tray)     │
│  config_watcher / indexing / icon / monitor / ime     │
└────────────────────┬──────────────────────────────────┘
                     │ Rust 関数呼び出し
┌────────────────────▼──────────────────────────────────┐
│  snotra-core/ (pure-logic lib crate)                  │
│  Engine ← SearchEngine / HistoryStore / Config        │
│  indexer / folder / query / instant / binfmt          │
└───────────────────────────────────────────────────────┘

┌───────────────────────────────────────────────────────┐
│  snotra-settings/ (egui standalone binary)            │
│  host.rs (CPU 描画・softbuffer) ← snotra-egui-raster  │
│  app.rs (draft/saved model) → tabs/*                  │
│  通信: config.toml ファイル経由のみ（IPC なし）       │
└───────────────────────────────────────────────────────┘
```

## 各クレート・パッケージの詳細

各モジュールの責務宣言は各ファイルの `//!`（Rust）/ TSDoc（TS）を正本とし、各サブディレクトリの `CLAUDE.md` はファイル名の索引と横断不変条件を持つ（#562。このセクションでは重複させない）。ここでは各クレート・パッケージの位置づけと主要な型のみを記す。

### snotra-core（純ロジック層）

Win32 依存なし（`#[cfg(windows)]` ゲート以外）、完全にユニットテスト可能。UI 表示文字列を持たない（エラー状態は `is_error: true` フラグで伝え、表示文字列は UI 層が決める）。多段ランク付き検索・履歴ブースト・インデックスキャッシュ・バイナリ永続化を担う純ロジック lib crate。

主要な型: `Engine`（全操作の入口）、`AppEntry`（インデックスエントリ）、`SearchResult`（検索結果 DTO）、`Config`（設定）、`PrebuiltIndex`（ロック外で構築→スワップ）、`FolderListContext`（スナップショットパターン）

→ モジュール構成は `snotra-core/CLAUDE.md`

### src-tauri（Tauri v2 バイナリ層）

Tauri v2 バイナリ crate（パッケージ名 `snotra`）。検索 UI（`egui_shell/`・egui + softbuffer）と Win32 API 統合（システムトレイ・グローバルホットキー・IME・マルチモニター）を担当。`commands/` は UI・トレイが共有する core 関数群、`platform/` は Win32 メッセージループ・ホットキー・トレイのネイティブ統合。

→ モジュール構成は `src-tauri/CLAUDE.md`

### snotra-settings（egui 設定 GUI）

独立バイナリ。本体との通信は `config.toml` ファイル経由のみ（IPC なし）。`app.rs` の draft/saved 二重状態モデルを核に、`tabs/` のタブ式設定エディタを構成する egui アプリ。ウィンドウは eframe を使わず `host.rs` が動かす（winit + egui-winit の入力、`snotra-egui-raster` の CPU ラスタ、softbuffer の提示）。GPU を使わないのは、GL ドライバが private の working set を約 30 MiB 使っていたためである（`PERFORMANCE.md`「採用: 設定画面を CPU 描画へ置き換える」）。

→ モジュール構成は `snotra-settings/CLAUDE.md`

### snotra-egui-runtime（egui/softbuffer 接着層）

Tauri wry plugin で Tao イベントを受け、egui 入力・Win32 IME composition・repaint（`RequestRedraw` 配送の下限間隔＝フレーム上限。モニターのリフレッシュレート・取得失敗時 60Hz・#737。迂回してよい wake の条件は `snotra-egui-runtime/CLAUDE.md`「配送の規律（フレームスケジューリング契約）」、呼び出し元は `src-tauri/src/egui_shell/window_coordinator.rs` の `wake_*_bypassing_gate` の doc にある・#1612）・softbuffer Surface の描画失敗リトライ（指数バックオフ・上限 5 回）を Window 単位で管理する接着層。`src-tauri` が唯一の消費者で、製品バイナリ `snotra.exe` に組み込まれて配布される。

→ モジュール構成と制約は `snotra-egui-runtime/CLAUDE.md`

### snotra-egui-raster（CPU ラスタ）

egui の 1 フレームの出力（テクスチャの更新と三角形）を CPU でラスタライズし、`0x00RRGGBB` のバッファへ描く lib crate。依存は egui だけで、バッファの確保と提示（softbuffer）は呼び出し側が持つ。消費者は `snotra-egui-runtime`（検索ウィンドウ）と `snotra-settings`（設定画面）。

→ モジュール構成は `snotra-egui-raster/CLAUDE.md`

## 横断的な実装パターン

### ウィンドウ管理

- 検索ウィンドウ（`main`）と結果ウィンドウ（`results`）は起動時のセットアップで作成し `visible: false`、ホットキーで表示/非表示を切替（#646 PR2 で 2 ウィンドウ構成へ）
- 検索バーは `main`、検索結果は `results`（`egui_shell/view.rs` / `egui_shell/results_view.rs`）に分離して描画する。`results` は `focusable(false)` でフォーカスを取らない従属ウィンドウ
- 結果の表示/非表示は `search_state.rs` の純粋核（view 種別 = tool>folder>results の優先度射影 + indexing 表示ゲート）で制御。**表示ゲートが起動の可否も決める**——隠れている行を Enter / クリック / Shift+Enter が起動しないよう `launcher_controller/activation.rs` の起動の入口が表示側と同じ述語を呼ぶ（#1077 / #1106。別式を書くと表示と起動が片方だけ変わる）。**ゲートは独立した 2 つで、どちらか一方でも隠していれば起動しない**: `plain_results_hidden`（索引構築中の通常結果。carve-out あり）と `layout::results_area_collapsed`（最大表示件数が 0。carve-out 無し・全ビュー）。**どちらの入力値も `view.rs` が 1 フレーム 1 回読み**、構築子を読み点のモジュールへ閉じた型（`FrameIndexing` / `FrameVisibleRows`。`window_coordinator` の外では構築できない）として起動側へ渡す
- `main` の高さは結果表示による伸縮はしない。`main` の高さは `egui_shell/view.rs` の毎フレーム処理が算出し自ウィンドウへ直接 `set_size` する。`results` の高さは `egui_shell/window_coordinator.rs` の driver が算出し `ResultsWindow::set_size` で適用する（旧 compute_window_height は撤去済み）。式は `src-tauri/src/egui_shell/layout.rs`（`main_window_height` / `results_window_height`）が正本、ユーザー観測面は `SPEC.md` §4.7「4.7 結果表示制御（2 ウィンドウ構成）」（main）・`SPEC.md` §4.5「4.5 最大列挙数」（results）が正本。**show 経路も同じ式で高さを導き、そのまま適用する**——ウィンドウを bar_height へ物理的に畳む手順は #878 で消えた（位置決めに要るバー矩形は `window_coordinator::derive_bar_rect_phys` が OS へ書かずに導く）
- `results` の位置・可視性は `main` の毎フレーム更新（`drive_results_window`）が駆動する（`main` 直下 + `window_gap`・既定 4px）。両ウィンドウに DWM 角丸を適用（Windows 11 best-effort・Win10 は角丸なし）
- マルチモニター: モニター作業領域原点からの相対座標（物理ピクセル）で位置を保存。ホットキー押下時にターゲットモニターを決定し絶対座標に変換

### 起動シーケンスと初期化順序

- `platform/mod.rs` の Win32 メッセージループスレッドはウィンドウ生成より前に spawn し、Win32 初期化とウィンドウ生成を並列実行（起動時間短縮）
- トレイアイコンの表示はウィンドウ生成完了後に行う
- ホットキー登録（`RegisterHotKey`）は `hotkey-pressed` イベントリスナーの登録完了後に行う（「有効化 ≥ リスナー登録」不変条件）
- egui view は config を毎フレーム live-read するため bootstrap 一括取得は存在しない
- 索引は `main()` で `index.bin` を読むだけで、起動の中では走査しない。読めなければ（初回起動を含む）空の索引で起動し、setup が背景の構築を起こす（`main.rs` の `InitialIndex`・#1448）
- `index.bin` は `SearchEngine` の列をそのまま並べた列ファイルである。読むときはメモリマップして全件を検証し、索引の列はファイルを指す（ヒープへ写さない・`snotra-core` の `indexer/colfile.rs` と `columns.rs`・#1563）。所有で持つのは、PATH エントリなどロード後に足す要素だけである

### 設定管理

- 設定は `snotra-settings.exe` を子プロセスとして起動。相互依存は `config.toml` ファイル1点のみ（IPC 不要）
- 本体は `notify` クレートで `config.toml` 変更を検知し即時反映する
- 子プロセス管理: `Mutex<Option<Child>>` で保持。起動時に重複チェック、監視スレッドで終了検知 + 最前面表示（`set_always_on_top`）の復元、exit ハンドラで kill
- `snotra-settings` の設定編集は draft/saved 二重状態モデル（Save 時にのみ `config.toml` に書き込み）
- **設定アプリには `config.toml` を経由しない即時適用の項目が 1 つある**——スタートアップ登録（`HKCU\...\Run`）は draft/saved に参加せず、切り替えた時点で OS へ書く。正本は `SPEC.md` §7.7、機構は `snotra_core::autostart`
- **config↔派生状態のコヒーレンシ**: config 由来の派生状態は「live-read（毎操作で読み直し＝即時整合）」と「構築時焼き込み（要再構築）」の 2 種。後者の中核 `SearchEngine`（index）の整合は engine の `index_stale` ledger が所有し、`config_watcher` が `IndexInputs` 差分で `start_index_build` を kick → ロック外ビルド → `complete_index_drain` の re-diff で stale をクリアする（ビルド進行中の設定変更も取りこぼさない）。走査が要るかも同じ ledger が決める——`/s`・初回構築の走査要求を世代で持ち、`index.bin` がいまの索引と同じ走査の結果か（`cache_in_sync`）も持つ。要らなければ drain は `index.bin` を読み直して建てる（#1456）。`HistoryStore` の剪定容量は live-read 化しキャッシュを持たない。詳細は `docs/design/2026-05-31-coherence-staleset.md`（StaleSet 契約）

### データ永続化

- 履歴/インデックス/アイコン/ウィンドウ位置は `.tmp` を使った原子的書き込み
- `%APPDATA%\Snotra\` にファイル分割保存: `index.bin`, `icons.bin`, `history.bin`, `window.bin`, `config.toml`、計測の記録 `scan-log.jsonl`（`SPEC.md` §13.4）（既定。`SNOTRA_CONFIG_DIR` による上書きは `SPEC.md` §13 が正本）
- バイナリファイルは先頭に `magic + u32 version` ヘッダ。読み込みはバージョンフォールバック
- アイコンは検索時にオンデマンドで抽出し PNG バイト列としてキャッシュ。`icons.bin` は初回アイコン取得時に遅延ロード

### アイコンパイプライン

- `SHGetFileInfoW` → HICON → BGRA → PNG で抽出し、件数上限で頭打ちするキャッシュとして `icons.bin` へ遅延ロードする（退避方式は `src-tauri/src/icon.rs` が正本）
- egui へは `commands::load_icon_pngs`（worker スレッド）→ ColorImage decode → `load_texture`（`egui_shell/icon_textures.rs`・#532 SU4）。`icons.bin` にあるものは、その前に results の UI スレッドが描く前に引く（`ResultsView::draw_cached_icons`・#1666）
- フォルダの行は、標準のフォルダの絵（`src-tauri/src/icon.rs` の `generic_folder_png`）で最初から描き、違う絵になりうるものだけ worker が抽出して差し替える（規則は `SPEC.md` §3.4）
- 行ごとのアイコンキー（既定は `path`・規則は `SPEC.md` §3.4）で stale 無害・in-flight 重複 spawn 防止・clear-on-hide でメモリ境界

### 多言語対応（3層）

- 検索 UI: `src-tauri/src/egui_shell/strings.rs` — 文言テーブル（言語は view の毎フレーム live-read）
- バックエンド: `config_watcher.rs` — `PlatformCommand::SetLanguage` でトレイ切替
- 設定 GUI: `snotra-settings/src/i18n.rs` — `Tr` 構造体 + `TrKey` enum のテーブル駆動翻訳（`t(key)`/`t_params(key, params)` + `{param}` プレースホルダ置換）
- 初期言語は OS 設定から自動判定（`sys-locale`・`ja` で始まれば日本語、それ以外は英語）

### インスタントコマンド（4層）

- 純ロジック: `snotra-core/src/instant.rs` — 変数展開 `{query}` / `{clip}` / `{date:書式}` / `{uuid}`（修飾子パイプ `{name | lower|upper|trim|default:x|raw}` 対応）+ `{{…}}` リテラルエスケープ + 前方一致フィルタと結果行の組み立て（`description` 優先・`display` 導出。#1124 で UI 層から移設）。date は strftime（不正書式は空文字でフォールバック＝panic 回避）、uuid は v4。`{{X}}` は literal `{X}`（変数名と衝突する literal の opt-out）。エンコードはシンク（種別）責務で URL 判定時に自動付与、`raw` で抑止。不明修飾子は `Config::validate` が保存時に拒否
- 実行分岐: `src-tauri/src/commands/instant.rs` の `execute_instant_action_core` — 種別分岐で実行（URL/Legacy は `expand_instant_command` → `launch_item_core`（ShellExecuteW）、Exec は `launch_exec_core`（exe + args 起動））。clipboard は呼び出し側がエンジンロック外で読む
- UI: `src-tauri/src/egui_shell/`（search_state.rs の `interpret` でモード判定・launcher_controller が直呼び実行）。indexing 中でも使用可能
- 設定 GUI: `snotra-settings/src/tabs/instant.rs` — プレフィックス設定 + コマンド CRUD + 展開プレビュー
- プレフィックス変更は egui が `config-applied` wake 後の live-read で拾う

### カスタムオープナー

- `config.toml` の `[[openers]]` でルール定義（`target` + `tools`）
- 全起動経路で統一適用（通常 Enter / Shift+Enter / クリック / トレイ履歴メニュー）
- 最具体ルール1つだけ採用（排他）。具体度 = パス条件の長さ
- Shift+Enter でツール選択メニュー表示（2件以上の場合）
- ツール引数: 固定引数 + パス末尾付加。`{path}` プレースホルダ対応

### 自動更新

- `tauri-plugin-updater` で GitHub Releases 経由
- 3モード: `full`（トースト + インストールボタン）/ `check_only`（通知のみ）/ `disabled`
- トースト UI は検索バーと結果リストの間に bar_height と同高で表示
- リリース形式: ポータブル ZIP + NSIS インストーラー

### その他のパターン

- フォルダ展開は「開始時スナップショットを保持し、`Escape` で一括復帰」モデル
- テーマ・行視覚は config テーマ値の毎フレーム live-read で描画（`egui_shell/view.rs`・#532 SU4）
- 起動系は `LaunchResult(status/code/message)` を返す契約（`launch_item_core` 等）。失敗通知は一時通知 `NoticeSlot` が期限管理する
- 隣接バイナリ（`snotra-settings.exe`）を追加・変更した場合は `release.yml` のビルドステップと artifact 検証ステップの確認が必要

## 検索フロー（入力 → 結果表示）

```mermaid
sequenceDiagram
    participant User
    participant View as view.rs・launcher_controller（main ウィンドウの 1 フレーム）
    participant State as search_state.rs（純粋核・seq も内側に持つ）
    participant W as search_worker.rs（プロセス寿命 1 本）
    participant Eng as Engine / SearchEngine (snotra-core)
    participant Results as results_view.rs（results ウィンドウ）

    Note over User,Results: ── 打鍵フレーム ──
    User->>View: キー入力（TextEdit changed）
    View->>State: interp(prefix) → QueryIntent
    alt Results / Plain（非空・非 indexing）
        View->>View: Debouncer（leading 発火。発行の間隔の内に打鍵が続いたときだけ trailing。発行の間隔と armed の窓の長さは LauncherController::new_search_debounce）
        View->>State: issue_search(seq)
        View->>W: SearchRequest{seq, query}
        Note over View: この分岐自身は行を差し替えない<br/>（同じ update の後半の drain が前の要求を採ることはある）
    else Results / Plain（空クエリ・indexing 中）
        View->>State: set_results(空)（同期。worker 経由だと消した文字が 1 フレーム残る）
    else Results / Instant
        View->>View: debounce.cancel()
        View->>State: set_results(instant 候補)（同期）
    else Results / Command（/r・部分入力）
        View->>View: debounce.cancel()
        View->>State: set_results(履歴 または 空)（同期）
    else Results / Command（/o /s /q）
        View->>View: debounce.cancel() → execute_slash
        View->>State: clear_search（クエリごとクリア）→ コマンド実行。run_search_with を通らない
    else Folder view
        View->>State: set_results(error 行 または cache のフィルタ)（同期・I/O 無し）
        Note over View: cache も error も未着（ロード中）なら<br/>上の 2 つとも呼ばず前フレームの行を保つ
    else Tool view
        Note over View: no-op（§18.5: ツール選択中は結果を上書きしない）
    end
    Note over State: 同期の set_results はどれも in-flight を内側で失効させる<br/>（行の差し替えと同じ private メソッドが撃つ・#1039）

    Note over View,W: ここから下は Plain の dispatch だけが辿る
    W->>W: coalesce（溜まった要求の最後だけ走らせる）
    W->>Eng: engine.search(&query)（entry_count と合わせ lock はこの区間だけ）
    Note over Eng: rayon 並列スコアリング（bitmask プレフィルタ・match_score・<br/>履歴ブースト・TopK。正本は search.rs / search/scoring.rs）
    Eng-->>W: Vec<SearchResult>
    W->>View: SearchMsg::Done{seq} + wake_main_bypassing_gate（worker は Context を持たない・#671 PR D。下限間隔を待たない・#1612）

    Note over User,Results: ── 採り込み（同じ update の後半。worker の結果が届くのは次フレーム以降）──
    View->>View: drain_search()
    View->>State: accept_worker_rows(seq, rows)
    alt seq が pending と一致 ∧ Results ビュー
        State-->>View: Some(Settled)
        Note over State: 行を差し替え、世代を進める（#699）
    else 追い越された（または同期差し替えで失効済み）
        State-->>View: None
        Note over View: 捨てる（egui_search:dropped・reason="seq"）
    else Folder ビューへ遷移していた
        State-->>View: None
        Note over View: 捨てる（egui_search:dropped・reason="view"・#1039）<br/>Tool も同じガードが弾くが、enter_tool が先に失効させるので到達しない
    end
    View->>View: poll_search_debounce（trailing）
    opt Enter が来た Plain で最終クエリが未反映（should_flush_on_enter ∘ SearchState::is_unsettled）
        View->>Eng: engine.search（同期・このフレームの中。worker の往復を待てない）
        View->>State: set_results（最終クエリの結果へ置換してから起動する）
    end
    View->>View: Enter の起動（activate_or_execute）→ 可視性判定
    View->>Results: RowsSnapshot 発行（Arc<Mutex>）+ wake_results_bypassing_gate（変化したフレームだけ・#1612）
    View->>View: クリック逆流を消費（publish より後・#699）
    View->>View: 高さ算出 → drive_results_window（位置・サイズ・表示）
    Results->>Results: スナップショット描画 + icon worker spawn（load_icon_pngs → ColorImage → load_texture、#646 PR2 で view.rs から移管）

    Note over User,Results: クリックは逆方向フロー（results → main）
    User->>Results: 行クリック
    Results->>View: clicked index を共有スロットへ積む + wake_main
    View->>View: 次フレームで clicked を消費し起動（launch_item_core、起動ロジックは main に一元化）
```

### 補足

- この流れに現れる非同期は、検索 worker・folder 展開・アイコン抽出・起動である（crate 全体の worker はこれで尽きない——`config_watcher` / index build / platform スレッド / updater は別軸）。**この 4 つの中では検索 worker だけが長寿命であり**、folder は per-nav、起動は per-launch、アイコンは未キャッシュぶんの spawn である（都度 spawn を採らなかった理由は `search_worker.rs` の `//!`）。遅着は folder / 起動が channel drop で、検索が seq の不一致で消す
- 通常の打鍵で残るフレーム費用は、results ウィンドウの show 遷移（`SW_SHOWNOACTIVATE` + 下地の塗り・行が 0 → N のときだけ）と main の `set_size` である。どちらも予算の内側に収まる
- `results` は `focusable(false)` の従属ウィンドウのため、可視性・サイズ・位置の driver は常に `main` 側にある（hidden ウィンドウは `update()` が走らないため自分では show できない・#646 PR2）

#### 検索が worker へ出ているのは Plain の打鍵だけである（#1004）

同期直呼びだった頃の「supersede/single-flight は不要」という判断は、**走査している間 UI がフレームを返せず、打鍵に反応しなくなる**ことを理由に覆った。速さの問題ではなく待たせる場所の問題であり、in-flight の追い越しは `SearchState` の内側に住む seq が引き受ける（#1039 以降 `SearchDispatch` は private フィールドで、外から名前で届かない）

#### 例外は Enter である

最終クエリの結果がまだ行へ反映されていない間の Enter は worker の往復を待てないため、`on_enter` がその場で同期 `engine.search` を走らせる（判定は `should_flush_on_enter`、正当性の理由は同関数のコメント。**「未反映」の中身は第 3 引数を導く `SearchState::is_unsettled` の doc が正本である**）。**この条件は debounce の予約中に限らない**（#1038）——#631 が塞いだ欠陥が同じ形で戻っていた（含意が壊れた経緯は #1038）。**発火しうるウィンドウは「打鍵 → debounce の armed の窓」から「その窓と、打鍵 → 発行の間隔 + worker の走査（実運用点の値は `Engine::config_handle` の doc が持つ）とその結果を採り込むフレーム、の遅いほう」へ広がった**（**上端**は走査の完了ではなく `drain_search` の `accept` である。起動突入・空クエリ・reset は**行を同期で差し替えることによって**これより早く閉じる・#1039。**folder からの Escape だけは閉じない**——復帰させる行は展開前のものであって復元 query の最終結果ではないため、#1079 が突入時点の未反映を frame へ控えて復帰時に立て直す。ゆえにウィンドウは folder の往復を跨いで持ち越され、閉じるのは復帰後に行が実際に差し替わったときである）。**1 回あたりの費用は #1076 で勘定が変わった**（それ以前は「変わらない」と書いていた——根拠は `on_enter` が判定より前に `instant_prefix` で `engine.lock()` を取ることで、flush するかによらず走査待ちを払っていたためである）。**その無条件の待ちは #1076 で消えた。** ゆえに今は flush の有無で分かれる: **flush に進まない Enter は engine の錠を待たない**（config は `read_config` から読む）。**flush に進む Enter のうち、クエリが空でも `indexing` 中でもないものだけが**同期 `engine.search` の錠待ちと走査を負う——**クエリが空のときと `indexing` 中のときは行を同期でクリアするだけで engine の錠を取らない**（分岐は `on_enter` が持つ。どちらも到達する: 全消し直後の Enter は `armed` ゆえ flush に進み、索引再構築中の Enter も同様である）。#1038 が広げたのは flush に進むウィンドウであるから、**その広がったぶんの Enter は #1076 以降、走査待ちを新たに負う——空クエリと `indexing` 中の分岐に当たらない限りにおいて**（以前はどちらでも払っていたので差が出なかった）。**このフレームだけは検索がフレームに乗る。これは受容している**——結果を確定させる Enter は 1 回だけで、打鍵ごとに払う費用ではない。**IME 変換確定の Enter がここへ紛れないのは、`read_post_widget_input` が `response.changed()` より後で Enter を読むからである**（確定した文字列が state へ入った後の値で起動する・同関数の doc が正本）

#### 行を差し替えたら in-flight は必ず失効する。これは規約ではなく機構である（#1039）

`SearchState` の内側で `results` を**差し替える**経路は private な 1 メソッドに収束しており（`enter_tool` の `std::mem::take` だけは外にあるが、それは frame への**退避**であって差し替えではなく、直後に同じメソッドを通る）、そこが `rows_generation` の前進（#699）と in-flight の失効を**両方**行う。差し替えを書いて失効を書き忘れる形は表現できない。**適用範囲は `set_results` の呼び出し点に限らない**——`enter_tool` と `on_escape`（tool 復帰・folder 復帰）も同じメソッドを通るため、かつてそこに開いていた 3 つの漏れ（呼び出し側が `dispatch` を触らずに行だけ置き換えていた）は閉じた。`reset` も同様で、`consume_reset_pending` が別に `invalidate` を撃つ必要はもう無い。**採り込み側にはさらに view 種別のガードがある**——Folder ビューへ遷移した後に届いた結果は、seq が一致していても採らない（発火を実機で観測するのは `egui_search:dropped` の `reason="view"` である）。**同じガードは Tool も弾くが、そちらは production では到達しない**——`enter_tool` が先に in-flight を失効させ、Tool ビュー中は新しい要求も出ない（防御として残してある）。旧規約（docs/superpowers/specs/2026-08-10-search-worker-design.md（docs/superpowers/ は削除済み。aa370a74 の版で読める）「4.5 in-flight の失効 — 同期で行を差し替える経路はすべて `pending_seq` を進める」）は、この機構へ吸収されたことで役目を終えた

#### 検索がフレームから出た後も、検索の `Mutex` はフレームに残っていた（#1032）

worker は `engine.search` の間じゅう `Mutex<Engine>` を握る（実運用点での保持時間は `Engine::config_handle` の doc）ため、UI が同じ錠越しに設定を読む箇所——`read_window_width` と `max_results`——がそこで待っていた。**待ちは行が差し替わったフレームに限らない**（worker が走っているかで決まるので、`old_rows == new_rows` のフレームでも起きる）。**設定の読みを錠の外へ出して解いた**——`Engine` の `Config` は `Arc<RwLock<Config>>` で、UI は `egui_shell::read_config` から読む。**#1032 の残余は #1076 が寄せ、#1123 が例外という装置ごと無くした**（適用範囲と、規範を守る機構は `src-tauri/src/state.rs` の `AppState::read_config` の doc が正本——ここに言い換えを置かない）。**書き込みは `update_config` の 1 本のまま `Mutex<Engine>` の内側に残す**（`complete_index_drain` の原子性がそこに依る）。A/B の実測は `PERFORMANCE.md`「設定の読みを engine lock の外へ出す」

### スコアリングの内側（`engine.search` の 1 回）

上図の `engine.search` の中身。**一致条件は軸が 2 本ある**——混ぜると「モードが 7 つある」ように見える。

| 軸 | 中身 | 関係 |
|---|---|---|
| モード（config `normal_mode`） | Prefix / Substring / Fuzzy | **排他**。1 クエリで 1 つ（`SearchMode`） |
| マッチ種別（1 件の中） | name / file_name / kana / path | **OR**。先に成立したものを採る |

**後方一致は無い。** スコア階層の全順序は `search/scoring.rs` の `mod score_tier`（直後の `const _` がコンパイル時に強制）が正本であり、ここに定数を写さない。

処理順（`search_with_options`）:

1. `prepare_query_plan` — クエリ 1 回ぶんの派生（正規化・マスク・UTF-32 needle・path クエリ）
2. **候補集合を決める** — incremental cache が再利用可なら前回の一致集合、否なら全件
3. rayon fold で `score_one_entry`（下表）
4. `TopK` へ push → reduce で task ごとの heap を統合
5. 上位 K 件だけ所有 `SearchResult` へ変換
6. incremental cache を更新（top-k から落ちた一致も残す——次の打鍵で候補が縮まないため）

`score_one_entry` の内側は「安い棄却を先に、高い導出を後に」で並ぶ:

| 段 | 単価 | 走る条件 |
|---|---|---|
| ビットマスク pre-filter | O(1) | 非パスクエリ（全モード） |
| name / file_name スコア | O(名前長 × クエリ長) | file_name は `has_dot` かつ name が高確度でないとき。パスクエリでは、名前（kana の名前を含む）が区切りを含まない索引なら走らない（`skips_name_match`）。そのとき、近道で不一致と決まった候補では `entry_view` も引かない |
| kana スコア | O(名前長 × クエリ長) | 上が全滅 **かつ** migemo。kana のクエリが区切りを含むパスクエリでは、同じ索引なら走らない（`skips_kana_match`） |
| 親の照合状態による近道 | 子は O(クエリ長)。親 1 件につき 1 度だけ O(親の 1 段の長さ)（親のキーは組み立てない） | 名前でも kana でも一致しなかったパスクエリ（根でなく、親のキーと自分の 1 段が ASCII で、1 段が区切りを含まない候補・`path_store::with_parent_match`） |
| 履歴の末尾セグメントの照合 | O(自分のセグメント) | name / file_name / kana か、上の近道のパスマッチが成立（`HistoryLookup::may_hit`） |
| 正規化キーの組み立て | 償却 O(自分のセグメント) | 近道で決まらなかったパスクエリ、または上の照合が当たった |
| 照合用の合成（NFC） | O(フルパス長) | 近道で決まらなかったパスクエリ（ASCII でないキーだけが合成まで進む） |
| パスマッチ（部分文字列探索） | O(**フルパス長** × クエリ長) | 近道で決まらなかったパスクエリ |
| 履歴照合 3 種 | O(フルパス長) のハッシュ ×3 | **マッチ成立後**、末尾セグメントの照合が当たったときだけ |

**フルパスは表示名より 1 桁近く長い**（実測は `PERFORMANCE.md`「索引の常駐の内訳」）。組み立てが償却で済むのは `PathCursor` が祖先のチェーンを持ち回り、大半のエントリで巻き戻して 1 段だけ書き足すからである（外れたときは、チェーンに載っている最も深い祖先から書き足す・`search/path_store.rs` が正本）。パスクエリでは、葉のキーも親のキーも組み立てない。チェーンの各段が needle の照合オートマトン（KMP の DFA）の状態を持ち、段の状態は親の状態に自分の 1 段のバイトを流して求まる。子の一致は、そこから導いた親の照合状態と子の 1 段だけで決まる（親の照合状態と `find` との一致は `search/tests/path.rs` の `path_boundary_matches_find_exhaustively`、オートマトンとの一致は同ファイルの `path_boundary_automaton_matches_reference_exhaustively` が全数で守る）。

#### パスクエリは前段の絞り込みを失い、前回の候補で絞れるのは伸ばした打鍵だけである

通常のクエリを安く保っているのは 2 つの絞り込みで、**`has_path_sep` は前段を無効にし、前回の候補は伸ばした打鍵でしか効かない**:

| 絞り込み | 効果 | パスクエリのとき |
|---|---|---|
| incremental cache（`IncrementalCache::can_reuse`） | 候補数を前回の一致集合へ絞る | **伸ばした打鍵だけ**——`norm_query` と `path_query` で正規化が異なるので、単調性は `path_query` の実値の接頭辞で見る。非パス → パスの遷移と、一致が上限（索引の件数の半分・`IncrementalCache::candidate_cap`）を超えた後の打鍵は全件を走査する（#1669） |
| ビットマスク pre-filter | 1 件を O(1) で棄却する | **スキップ**——パスだけで当たるエントリが name/file_name のマスクで落ちるため |

**ゆえにパスクエリは、前回の候補を使い回せない打鍵（区切りを打った打鍵・ほぼ全件が当たる `c:\` の後など。条件の正本は `IncrementalCache::can_reuse`）で「全件 × 全段」を払う唯一の経路であり、しかも単価がフルパス長に乗る。** 額と改善の履歴は `PERFORMANCE.md`「パスクエリ全走査のコスト」。

**ビットマスクは文字の存在だけを見る**（順序に依存しない）。どのモードでも、name / file_name の照合で当たる候補を棄却しない（論証の正本は `formal/Snotra/Search/Prefilter.lean`）。そこで全モードに通す。かつては「Prefix/Substring は素の `str` 操作が十分安い」として Fuzzy に限っていたが、測るとこの見立ては外れていた（`PERFORMANCE.md`「採用: ビットマスクの事前フィルタを Substring / Prefix にも通す（#1445）」）。**ただし写すのは `a-z` と `0-9` だけで `\` `:` `.` は落ちる**（`query.rs` の `char_bitmask`）——区切りや拡張子で弾く用途には構造的に使えない。

## 状態遷移（概要）

```
LauncherStopped → Standby → SearchVisible
                              ├── NormalMode
                              ├── CommandMode (/コマンド入力)
                              ├── InstantCommandMode (@プレフィックス入力)
                              ├── FolderExpansionMode (ArrowRight/Left)
                              ├── ToolSelectionMode (Shift+Enter)
                              └── IndexingMode (構築中)
```

- 上図の括弧内は実装上 **2 軸 + オーバーレイ**に対応: NormalMode/CommandMode/InstantCommandMode は軸2 = `interpret` の `QueryIntent`（plain/command/instant）、FolderExpansionMode/ToolSelectionMode は軸1 = view 種別（folder/tool の優先度射影・`search_state.rs`）。**IndexingMode は排他モードではなくオーバーレイ**（`indexing` はどのモードにも重なる）
- `Escape` は内側のモードから順に復帰（ToolSelection → FolderExpansion → NormalMode → Standby）
- `snotra-settings` は子プロセスとして起動され、本体の状態遷移には影響しない
- 詳細な遷移ルールは `SPEC.md` §8.6 を参照

## 参照先

- 意図（仕様）: `SPEC.md`
- 設定値・デフォルト: `snotra-core/src/config.rs`
- パフォーマンス最適化: `PERFORMANCE.md`
- モジュール詳細: 各サブディレクトリの `CLAUDE.md`
- config↔派生状態コヒーレンシ設計（StaleSet 契約）: `docs/design/2026-05-31-coherence-staleset.md`
