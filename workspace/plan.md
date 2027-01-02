# フォルダ行を最初から標準の絵で描く

## 目的と受け入れ条件

- フォルダ行は、標準のフォルダの絵の用意が済んでいれば、行を描く最初のフレームから絵を持つ（打鍵中も）
- 絵が違いうるフォルダ（独自アイコン・圧縮・reparse point・ドライブ自身・`.{CLSID}` の名前）は、今までどおり個別に取り、届いたら差し替える
- もう無いフォルダと、属性や絵を取れないフォルダは、標準の絵のまま残る
- 標準の絵でよいフォルダは `icons.bin` に入れない
- 標準の絵を用意できなければ、今までと同じ動作になる
- 列挙失敗行は今までどおり絵を持たない。ファイルの行は変えない

## 変更するファイル

- `src-tauri/src/icon.rs`: `GENERIC_FOLDER`・`load_generic_folder`・`generic_folder_png`・`uses_generic_folder`（と、純粋な判定 `may_look_generic`・`are_generic_folder_attributes`）を足す。`prime_icon_shell` の中で用意する
- `src-tauri/src/commands/icon.rs`: `prepare_icons(app)`（用意が済んだら results を起こす）、`IconOutcome::GenericFolder`、`load_icon_pngs` にフォルダのキーの集合を渡す
- `src-tauri/src/egui_shell/icon_textures.rs`: `IconMsg::GenericFolder`、`folder_icon_keys`、`icon_for_row` に標準の絵を渡す
- `src-tauri/src/egui_shell/mod.rs`: re-export
- `src-tauri/src/egui_shell/results_view.rs`: `folder_icon` の保持・描画・drain、計測の記録の撤去
- `src-tauri/src/egui_shell/view.rs`: `prepare_icons` の引数
- `src-tauri/src/egui_shell/window_coordinator.rs`: `wake_results_bypassing_gate` の doc、計測の記録の撤去
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs`・`src-tauri/src/trace.rs`: 計測の記録の撤去（main と同じに戻す）
- `SPEC.md`: §3.4
- `docs/architecture.md`: 「アイコンパイプライン」
- `PERFORMANCE.md`: 末尾に計測の記録

## 設計

- 標準の絵は `prime_icon_shell` の `Once` の中で、`.exe` の問い合わせに続けて取る。最初のシェル呼び出しを並行させない既存の形に乗り、COM の初期化を増やさない。`prepare_icons` の broadcast で、最初に `prime_icon_shell` を抜けたスレッドが `wake_results_bypassing_gate` を 1 回呼ぶ（プロセスで 1 回なので、入力の洪水に比例しない）
- 判定は worker が、フォルダ行のキーにだけ当てる（ファイルには属性を読まない）。`uses_generic_folder`:
  - 標準の絵が無い → 偽（今までどおり個別に取る）
  - ドライブ自身・共有のルート・`.{CLSID}` の名前 → 偽
  - 属性を読めない → 真（標準の絵のまま。シェルへも問い合わせると、応答しない共有で待ちが二重になる）
  - 属性が DIRECTORY・ARCHIVE・HIDDEN・NOT_CONTENT_INDEXED だけ → 真、ほかは偽
- キャッシュにある絵は、今までどおり判定より先に使う
- `GenericFolder` が届いたら、そのキーに標準の絵のテクスチャ（同じハンドルの複製）を入れ、再要求を止める。テクスチャがまだ無ければその場で作る
- 描画は `icon_for_row` が「キーの絵 → フォルダ行なら標準の絵 → 無し」の順で引く。キーを持たない行には標準の絵も出さない
- `icons.bin` の形式とキーは変えない

## 異常系

- 標準の絵を取れない: 今の抽出と同じ即時の再試行の後、trace に残して `None` のまま。今までの動作
- プールを作れない: 抽出の経路が `prime_icon_shell` を通るので、標準の絵は用意される。起こすのは抽出の通知
- 応答しない共有: 標準のフォルダはキャッシュに入れないので、世代が替わって現れるたびに属性を読む。以前 `icons.bin` から出ていたフォルダも専用プールを待たせうる（受容する。フォルダの行の絵は標準のまま出ており、検索とキャッシュのヒットは止まらない）
- 用意より先に積まれた要求: 判定の前に `prime_icon_shell` を通り、標準のフォルダを個別に取らない
- 標準の絵を decode できない: `GenericFolder` を恒久的な失敗として扱い、毎フレームの再要求を止める
- 用意が結果より遅い: 灰色の枠で描き、用意が済んだ時の wake で描き直す
- 取得の失敗: `icon_attempts` は今までどおり。描画だけ標準の絵になる

## 作業

- [x] 計測の記録を外し、`trace.rs`・`search_flow.rs` を main と同じに戻す
- [x] `icon.rs`: 標準の絵の用意と判定。テスト: 名前・属性の規則、実在フォルダ/ファイル/不在（READONLY は属性の定数で見る。Wine は実フォルダの READONLY を返さない）
- [x] `commands/icon.rs`: 判定の配線。テスト: 標準のフォルダは抽出もキャッシュもしない、キャッシュにあれば絵を返す、フォルダでないキーは判定しない
- [x] `icon_textures.rs`・`results_view.rs`・`view.rs`: 描画と drain と wake。テスト: 標準の絵の選び方（フォルダ・ファイル・列挙失敗・個別の絵の優先）
- [ ] `SPEC.md`・`docs/architecture.md`・`PERFORMANCE.md`・doc コメントを合わせる

## テスト方針と検証

- カテゴリ A・C・D・E・F。A〜F は HAL9000 の `verify:tree`。編集中は Windows 向けの clippy と Wine のテスト
- 製品版の時刻は、HAL9000 で試作と同じ手順を縮めて確かめる（表示直後の描き直しを含む）
- 新しい用語は導入しない（「標準のフォルダの絵」と説明して書く）

## 未確定（実装前に潰す）

- [x] （裁定）もう無いフォルダの見え方 — 問い: 決定カード「フォルダ行を最初から標準の絵で描く形を、製品に入れますか」。回答: 「入れる(消えたフォルダも標準の絵)」
- [x] 属性を読めないフォルダでシェルへも問い合わせるか — 問い合わせない。索引の 15,016 件の失敗のうち 15,008 件はフォルダが無く、問い合わせても絵は取れない。残りも標準の絵で受容する
- [x] 用意を `Once` の中に置くか、別スレッドか — `Once` の中。COM の初期化が増えず、最初の呼び出しの直列化を保てる。取得の準備は 1 件ぶん遅れる（試作では 3.0〜4.5 ms）

## 承認

- [x] 承認済み — 2027-01-02 / 問い: "フォルダ行を最初から標準の絵で描く形を、製品に入れますか" / 回答: "入れる(消えたフォルダも標準の絵)"

## セルフレビュー

- リスク: 高（worker と channel と描画の間の受け渡しを変える）
- plan-review: 独立レビュー1体（計画準拠。フィーネの裁定が計画の前提にあるため Step 2）
- エージェント数: 1
- 要対処: 4 件。再試行と trace・判定の前の用意・最初に抜けたスレッドが起こす・応答しない共有の残余を反映。軽微 a〜f と、共有のルートの除外も反映
- 未検証: 応答しない共有の実挙動、260 文字以上のパス（属性を読めず標準の絵になりうる。受容）
- check スキル: なし（`/race-check`・`/symmetric-check`・`/dry-check` は実装の差分で行う）
- 散文の全件列挙: 語 10 / 総件数 154 行 / ★未掲載 11（計画へ足した 0。別の意味のプレースホルダ・別ファイルの同名で、偽になる記述は無い） / ☆行未掲載 0（計画へ足した 0）

## ラウンド

- 1 回目 a1d696d0: verify:tree green（A・E・F。C はホットキー・窓の生成・コマンドに触れないので該当なし、smoke は CI が回す）。レビュー 10 件（High 1・Medium 1・Low 8）。直した 6 件: 訳語、フォルダでないキーの判定のテスト、drain の列挙、実在フォルダのテスト、PERFORMANCE の条件と SPEC の残余、共有のルートの別の書き方。直さない 4 件: 既に古いコメント 2 件（挙動を変えない）、`AppHandle` が要る配線のテスト（実測で見る）、メディアの無いドライブのダイアログ（以前からシェルへ同じパスを問い合わせており、新しい経路ではない）。変異 12 件のうち生存 2 件（用意後の wake、drain でテクスチャを入れる行。どちらも `AppHandle` が要り、HAL9000 の実測で見る）。レビューと変異注入は、worktree の隔離が許可されなかったので、読むだけのエージェントと /tmp の複製で行った
