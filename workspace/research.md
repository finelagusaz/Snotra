# 調査: #1687 result_limit を変えても、読み込み済みのアイコンキャッシュの上限が追従しない

## issue の要約

`SPEC.md` §3.4 は、アイコンキャッシュの件数上限が「`result_limit` 変更時は上限も自動追従する」と定める。実装は、キャッシュを読み込んだときの上限を持ち続ける。

受け入れ条件: (1) 上げたら、次のアイコン取得から新しい上限まで保持する。(2) 下げたら、次のアイコン取得で古い順に退避し、次の保存で `icons.bin` にも反映する。(3) 上限が変わらなければ、退避も保存の要求も起きない。(4) 3 つをテストで固定する。

## 事実

- `Config::icon_cache_cap`（`snotra-core/src/config/schema.rs`）= `max(visible_rows, result_limit, recent_limit)`（どれも実効値。下限 1）× 5
- `ensure_icon_cache_loaded_if_enabled`（`src-tauri/src/commands/icon.rs`）は呼ばれるたびに `show_icons` と上限を 1 回の `read_config` で読む。上限を使うのは、キャッシュが `None` のときの `IconCache::load(cap)` だけである
- この関数の呼び手は `load_icon_pngs` だけで、それを呼ぶのは `results_view.rs` の `spawn_icon_load` が立てるスレッドだけである。スレッドは複数が並行しうる
- `IconCache`（`src-tauri/src/icon.rs`）の `cap` を書くのは `load` だけである。`enforce_cap` は `insert` と `load` からだけ呼ばれる
- `enforce_cap` は、超過が無ければ何もせず、あれば先頭（最も古い挿入）から一括で落として `dirty` を立てる
- `icons.bin` へ書くのは終了時の `save_if_dirty`（`main.rs` の `flush_persistent_state`）だけである。`cap` は保存しない
- UI スレッドの `draw_cached_icons` は `try_lock` で読むだけで、上限を見ない。取れなければそのフレームは引かない
- `config_watcher::apply_config_change` は、アイコン表示が有効から無効へ落ちたときだけキャッシュに触る（`drop_icon_cache`）

## `SPEC.md` との食い違い

§3.4 は「退避は書き込み経路（挿入・ロード）でのみ行い、取得はアクセス順を更新しない」とも定める。受け入れ条件 (2) は、挿入が 1 件も無い取得（すべてキャッシュにある）でも縮むことを求めるので、退避の契機が 1 つ増える。`SPEC.md` の列挙を直す必要がある。

代わりに `cap` の値だけを替え、退避を次の挿入に任せれば `SPEC.md` は変えずに済む。その場合、すべてキャッシュにある取得が続く間は縮まない（次の挿入か、次回起動のロードで縮む）。

## 再利用できるパターン

- `enforce_cap` をそのまま使える
- `invalidate_icon_cache` / `drop_icon_cache` は `&IconCacheState` を受け、`icon.rs` のテストが I/O なしで検査している。同じ形に切り出せば、設定の反映もテストできる

## 技術的な制約

- `cap` と `IconCacheData` は `icon.rs` の非公開フィールドなので、テストは `icon.rs` に置く
- `IconCache::load` は実プロファイルの `icons.bin` を読む。テストは読み込み済みの状態だけを使う
- 設定の読みと icon のロックは別々に取る。古い上限を読んだスレッドが、新しい上限を入れたスレッドの後に着くと、上限が一度古い値へ戻る。次の取得で直る。`show_icons` にも同じ窓があり、受容している（`config_watcher.rs` のコメント）

## 敵対的調査の結果

壊せた項目:

- 「1 回の取得で要求した分は退避で消えない」は偽。満杯のとき、同じ要求の中の新しい挿入が最古側のヒットを追い出し、`Unavailable` で返る。上限を変えなくても今のコードで起きる。採用: 計画の不変条件から外し、既存の欠陥として #1687 の外に置く
- 「古い上限が後から当たっても次の取得で直る」は一部が偽。上限の値は直るが、退避された分は再抽出になる。採用: 受容する残余として書き直した
- 「次のアイコン取得」は worker が立つときだけである。出るアイコンがすべてテクスチャ済みか、描く前に引けたときは縮まない。採用: `SPEC.md` の文言を worker の取得に限る
- 切り出した関数だけのテストは、呼び出し側の配線を消しても緑のまま。採用: `ensure_icon_cache_loaded_if_enabled` 自体をテストする
- `config_watcher` がキャッシュに触るのは表示を切ったときだけ、は不正確。走査を伴う再構築も `invalidate_icon_cache` で捨てる。上限を渡す経路が無いことは変わらない

壊せなかった項目: 原因の記述、`icons.bin` の形式と終了時の保存、UI スレッドの `try_lock` への影響（1,000 件の退避が debug ビルドで約 0.1 ms）、`SPEC.md` の列挙を直す必要があること。

⚠️: 打鍵検索で worker が立たない経路はコードを読んだだけで、GUI では確かめていない。

## 未解決の疑問

- `SPEC.md` の列挙を直して、挿入の無い取得でも退避するか（人の裁定）
