# 調査: issue #1596

## issue の要約

文字検索の速さを、打鍵ごとの最悪の場合で、実 `index.bin`（784k 件規模）を使って測る。最悪の場合が
どのモード・クエリ・区間かを特定し、利用者に見える指標で目標を決め直す。目標に届かなければ、索引の案と
今の走査の改良を比べる。受け入れ条件は、値を `PERFORMANCE.md` に記録すること（日付・機体・規模・版・標本数）
と、目標と採否の判断を issue か PR に残すこと。

発端は利用者の要望「機能を保ったまま、種類を問わず文字検索を 100 倍速く」である。

## 関連するファイル・モジュール・関数

### 検索の経路（打鍵 → 結果）

- `src-tauri/src/egui_shell/launcher_controller.rs:135` — `Debouncer::new(Duration::from_millis(50), true)`。
  leading あり。孤立した打鍵は待たずに検索を出す。50 ms 以内に続いた打鍵は trailing に畳まれる。
  入力の無い trailing は撃たない（#1443・`PERFORMANCE.md`「採用: 入力の無い trailing の検索を撃たない」）
- `src-tauri/src/egui_shell/search_worker.rs` — プロセス寿命の検索 worker（#1004）。溜まった要求は最新の 1 つに
  畳む（`coalesce`）。UI のフレームは検索を待たない
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs` の `drain_search` — 結果を採り込むと
  `egui_search:settled` を trace に出す。`since_key_us`（打鍵から採り込みまで）と `since_dispatch_us`
  （発行から採り込みまで）を持つ。**製品に既にある、利用者に見える指標の材料である**
- `snotra-core/src/engine.rs:209` の `Engine::search` — config から mode・boost・`effective_result_limit` を読み、
  `SearchEngine::search_with_options` を呼ぶ
- `snotra-core/src/search.rs:315` の `SearchEngine::search_with_options` — `prepare_query_plan`（クエリ解析・
  migemo の kana クエリ・needle）→ incremental の再利用の判定（`IncrementalCache::can_reuse`）→ 走査 → 上位の
  組み立て
- `snotra-core/src/search/query_plan.rs` — migemo は `migemo_enabled` かつ `migemo_min_chars` 以上の ASCII
  クエリで kana クエリを作る（`to_kana`）

### 既存の計測コード（issue が名指すもの）

- `snotra-core/tests/match_cost.rs` — 実 `index.bin` × PATH マージあり・なし × Substring・Prefix・Fuzzy で、
  `REAL_QUERIES`（12 本: `c`・`code`・`sett`・`vis`・`chrome`・`.exe`・`setup.exe`・`.txt`・`a.d`・`c:\`・
  `c:\users\`・`\bin\`）の `Engine::search` 1 回を測る。各標本の前に `zzzz` を打って incremental を外す
  （＝全件走査の打鍵）。30 標本・min と p50。件数とダイジェストを出し、パスの原文は出さない
  - **かな・漢字のクエリが無い**。`//!` は「kana の照合を測らない。実運用点で migemo が無効なら走らない」と
    書くが、**今の実 config は `migemo_enabled = true`**（下）なので、2 文字以上のローマ字クエリは既に kana の
    照合を通っている。`//!` のこの行は事実とずれている
  - 測るのは `Engine::search` の壁時計だけで、区間の内訳は出さない
  - cache-miss したら assert で止まるが、止まった時点で `index.bin` は上書き済み（`//!` の記述）
- `snotra-core/tests/path_query_cost.rs` — パスクエリ。`measure_path_query_frame_cost_at_operating_point` が
  PATH マージを通し実 config の `normal_mode` を使う（#1067）。`PATH_QUERY_ROWS` は 6 本
- `snotra-core/tests/search_frame_cost.rs` — **合成の索引**の規模別の `Engine::search`。実 `index.bin` は読まない

### 実運用点（この機体・2026-12-05 に読んだ値）

- `%APPDATA%\Snotra\index.bin`: 47,234,443 バイト・2026-12-03 22:29。先頭 8 バイトは `INDX` + 版 `0x0a`（**v10**）。
  製品の現行版は v12（#1593）なので、**製品のコードで読むと cache-miss になり、全走査が走って上書きされる**
- `%APPDATA%\Snotra\config.toml` の `[search]`: `normal_mode = "substring"`・`migemo_enabled = true`・
  `migemo_min_chars = 2`・`result_limit = 200`・`include_path_env = true`・`folder_mode = "fuzzy"`
- 規模: `PERFORMANCE.md` の 2026-12-01 の記録で 784,020 件（`C:\` 全体をフォルダごと走査・PATH +252 件）

### 既にある記録（`PERFORMANCE.md`）

- 「冷えたキャッシュと hide 後の最初の検索（#1565）」（2026-12-01・HAL9000・784,020 件）:
  - 検索の正味は、最初の `c` が 6.2〜8.1 ms、`co` が 3.2〜4.4 ms（p50）
  - `since_key_us` は**約 7 ms 刻みに量子化される**（本機は 144 Hz・1 フレーム 6.9 ms）。最初の `c` は
    13〜15 ms（1 フレーム遅れ）になる回が多い
- 「全件走査の A/B（同日・交互に 2 巡・p50）」（#1563）: `match_cost` 108 行・`path_query_cost` 20 行を回した。
  `\zzz-no-such-path\` は 4,135〜4,320 µs
- #1067 / #1070 の節: パスクエリ `c:\` は 312k 件の頃に p50 が 1 フレーム（16.7 ms）の際まで縮んだ
- 「正規化にケースフォールディングを足した費用（#1593）」: 合成 30 万件。実 `index.bin` の節は回していない
- 「計測と受け入れ基準」: 日をまたいで比べない。数 % の差はビルドの揺れを疑う。cache-miss を測るには
  `SNOTRA_CONFIG_DIR` を temp へ向ける

## 再利用できる既存のパターン

- `SNOTRA_CONFIG_DIR`（`snotra-core/src/config/location.rs` の `Config::config_dir`）: `config.toml`・`history.bin`・
  `index.bin` をすべて差し替える。値はそのまま使われる。#1563・#1565 の計測は、実 config を写した使い捨ての
  プロファイルでこれを使った
- `scripts/lib/SnotraSmoke.psm1`: `New-SnotraVerificationProfile`・`Start-SnotraProcess`・`Read-SnotraTraceEvents`・
  `ConvertFrom-SnotraTraceLine`。実アプリを起動して trace を読む部品
- `match_cost.rs` の `sample`（`zzzz` で incremental を外す）と、件数・ダイジェストの出し方

## 技術的な制約

- **打鍵から結果が見えるまでは、フレームの刻みで量子化される。** 本機の 1 フレームは約 6.9 ms（144 Hz）。
  60 Hz の機体では 16.7 ms。検索の正味が 1 フレームより十分短いと、それ以上縮めても、利用者に見える遅れは
  最大でも 1 フレームしか減らない。「検索を 100 倍速く」がそのまま「見える遅れが 100 分の 1」にはならない
- worker 化（#1004）の後は、検索が UI のフレームを止めない。重い検索で起きるのは**結果が遅れて出ること**で、
  入力のコマ落ちではない
- 最悪の打鍵は incremental を使えない打鍵である。1 文字目・単調でない編集（BackSpace・途中の挿入）・
  パスクエリ（再利用しない・`IncrementalCache::caches_candidates`）。`match_cost` の `zzzz` リセットはこれを再現する
- 実 `index.bin` を製品のコードで読むと、v10 なので上書きされる。**測る前に使い捨てのプロファイルへ写し、
  そこで v12 を作る**（全走査は 80〜94 秒・#1593 の記録）。実 `%APPDATA%\Snotra` には触らない
- 計測は日をまたいで比べない。同日・同機で取る
- 区間の内訳を製品の中で測るには、計装を足す必要がある。`AGENTS.md` の「一時的な足場」の行に当たり、撤去までを
  新設の時点で決める必要がある。足さずに済む代理（ヒット 0 件のクエリ＝走査の床・`since_key_us − 正味`＝
  worker とフレームの分）もある

## 敵対的調査の反映（`workspace/adversarial-1596.txt`）

壊せなかった項目: 実 `index.bin` の版 10（版は先頭 4〜8 バイトの LE u32・`binfmt::peek_version`、`colfile.rs`）、
`SNOTRA_CONFIG_DIR` がすべての保存先を差し替えること、実 config の値、行番号・節名・件数の引用。

採った所見（機序は一次資料で裁定した）:

- **最悪の打鍵の候補が足りなかった。** migemo が有効だと、kana クエリが初めて生じる打鍵（`c` → `co`）と、
  kana が単調に伸びない打鍵（`kan` →「かん」から `kana` →「かな」）も全件走査になる。`search.rs` の
  `IncrementalCache::can_reuse` が `kana_monotonic` を条件に持つことを確かめた。**2・3 打鍵目も最悪の候補になる**
- **既存の 12 本で kana クエリを持つのは `code` など 1〜2 本だけ**（`sett`・`vis`・`chrome`・`setup.exe` は ASCII が
  残り `None`。wana_kana 5.0.0 で委譲先が確かめた）。上の「kana の照合を既に通っている」は言い過ぎだった。
  `//!` の行は「migemo が無効なら」の条件つきなので、文としては偽ではない。kana を通すクエリを足し、`//!` を
  今の実運用点に合わせて直す
- **`path_query_cost`・`search_frame_cost` は毎回の全件走査を測らない。** リセットせずに同じクエリを続けて打つので、
  区切りを含まないクエリ（`users`・`a`・`app`・`99`）は 2 回目から incremental になる。`search_frame_cost` は合成・
  最大 10 万件・migemo 無効・Fuzzy で、実運用点ではない。**最悪の場合の測定には `match_cost` の形（リセットあり）を使う**
- **`since_key_us` は打鍵から画面までではない。** 始点は打鍵を処理した egui フレームの `Instant::now()`、終点は
  `drain_search`（描画と vsync の前）。50 ms 以内に続く打鍵は trailing で最大 50 ms 待つ。engine の Mutex の待ちも入る。
  **利用者に見える遅れの下限の代理**として扱い、そう書く
- **`match_cost` は min と p50 しか出さない。** 最悪を言うには p95 と max が要る
- **測る件数は、使い捨てのプロファイルで実際に読み込んだ件数を記録する。** 784,020 件は 12/01 の記録で、12/03 の
  `scan-log.jsonl` の `scanned` は 1,572,555 だった（重複を含むかは不明）。過去のダイジェストとは突き合わせない
- **`New-SnotraVerificationProfile` は実 config を写さない**（最小の config を書き、migemo 無効・Fuzzy になる）。
  実運用点は、実 `config.toml` と `history.bin` を自分で写したプロファイルで測る
- **使い捨てのプロファイルの最初の実行は cache-miss**（`match_cost` は assert で止まる）。先に v12 を作る段を置く
- **`Engine::update_config` で migemo を切り替えても kana の列は建て直されない。** migemo の費用の切り分けは、
  migemo 無効の config で建てたプロファイルを別に用意して比べる
- **実 `%APPDATA%\Snotra` を v12 で上書きすると、入っている v0.20.0 が次の起動で全走査する。** 実プロファイルには
  触らない。前後でハッシュを取って確かめる

範囲の外に置いた所見:

- フォルダの絞り込み（UI スレッドで同期・単一スレッド）は、検索の照合とは別の経路で、issue の「モード」に入らない。
  既存の記録（`PERFORMANCE.md`「正規化にケースフォールディングを足した費用」の 2 万件で 1.3〜1.5 ms）を引くにとどめる
- 冷えた状態・hide 後の最初の検索は #1565 の記録を引く（測り直さない）
- 4〜8 コアの機体での値、テストの PATH マージと製品の経路の一致は確かめない（制約として PR に書く）

## 未解決の疑問

- 目標をどの指標で決めるか（`since_key_us` の最悪値か、フレームの数か、60 Hz の機体を基準にするか）。
  コードからは決まらない（人の裁定）
- 区間の内訳をどこまで取るか。代理で足りるか、一時の計装を入れるか
- かな・漢字のクエリに何を使うか。利用者の実データに依存するので、件数とダイジェストだけを出す形を保つ
- migemo の費用を切り分けるか（`migemo_enabled = false` の掃引）。kana の列は migemo を有効にして建てたときだけ
  `index.bin` にあるので、切り替えると建て直しになりうる（`PERFORMANCE.md`「採用: `include_path_env` / migemo の
  切り替えでは走査せず、`index.bin` から建て直す（#1456）」）
