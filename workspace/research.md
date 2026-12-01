# 調査: #1565 冷えたファイルキャッシュとページ追い出し後の最初の検索

## issue の要約

#1563（PR #1564）で `index.bin` を v11 の列ファイルにしてメモリマップで持つようにした。ページを読む費用は、
起動から「最初に全件へ触る処理」へ移った。測ったのはファイルキャッシュが温かい状態だけである。冷えた
キャッシュとページを追い出したあとの最初の検索を v0.20.0（v10・ヒープへ組み立てる形）と並べて測り、
問題があれば先読みで手当てする。結果は `PERFORMANCE.md` に記録する。

## 関連するファイル・シンボル

- `snotra-core/src/columns.rs` の `Backing::open` — `index.bin` をマップする（Windows・置き換えられるボリュームのとき）
- `snotra-core/src/indexer/cache.rs` の `load_cache_in_with` — マップしてから `colfile::parse` が全件を並列に検証する。
  **検証が全ページに触る**ので、冷えたキャッシュではディスクからの読みが `index_load` に乗る
- `snotra-core/src/font_file.rs` の `warm_page_cache` — ファイルを読み流してページを OS のファイルキャッシュへ載せる
  既存の関数（フォント用・#1449 系）。working set には載せない
- `snotra-settings/src/font.rs` の `warm_in_background` — 上を別スレッドで呼ぶ既存のパターン
- `src-tauri/src/working_set.rs` の `trim_idle_working_set`（`EmptyWorkingSet`）— **hide のたびに**自プロセスの
  working set を捨てる（`src-tauri/src/egui_shell/window_coordinator.rs` から呼ぶ）。マップした索引のページも
  working set から外れ、standby list（ファイルキャッシュ）へ移る
- `src-tauri/src/egui_shell/launcher_controller/search_flow.rs` の `drain_search` — trace `egui_search:settled` に
  `since_key_us`（打鍵から結果の採り込みまで）を出す。最初の検索の時間はこれで測れる
- `scripts/bench-startup.ps1` — 起動の区間（`startup:ready` の `post_main_ms` など）を反復で測る。`-ProfileDir`・`-ExePath` を取る
- `scripts/lib/SnotraSmoke.psm1` — ホットキーと打鍵の注入（`Send-SnotraKey` など）。`scripts/smoke-egui.ps1` が使う

## 再利用できる既存のパターン

- 冷えた状態の作り方（管理者権限なし）: `PERFORMANCE.md`「モーダルを初めて開くとき（ファイルキャッシュが冷えているとき）」。
  ファイルを `FILE_FLAG_NO_BUFFERING` の書き込みで使い捨ての場所へ写すと、写しのページはキャッシュに無い
- 先読み: `font_file::warm_page_cache` と `warm_in_background`（別スレッドで読み流す）
- 一時の計測は製品コードに入れず、スクラッチの計測スクリプトで行う（`docs/development-principles.md`「観測するとき」）

## 技術的な制約

- 起動の経路では、検証が全ページを同期に読む。冷えたキャッシュでの差は、まず `index_load` に出るはずで、
  最初の検索には出にくい（検証のあとはページがキャッシュと working set に在る）
- hide の `EmptyWorkingSet` のあと、ページは standby list に残る。次の検索はソフトフォールトで済む。
  P0 のスパイク（#1563）では「trim 直後の最初の走査」がマップ 4.5〜4.7 ms・ヒープ 4.5〜4.6 ms で差が無かった
  （ただし製品ではなく模型の走査）
- standby list からもページが追い出されると、次の検索はハードフォールトでディスクを読む。**管理者権限なしでは
  standby list を空にできない**（`NtSetSystemInformation` の purge は特権が要る）。代わりはメモリ圧
  （別プロセスで物理メモリの大半を確保して触る）だが、機体（物理 30.9 GiB）全体を重くする
- v10（ヒープ）は索引が private のヒープに在るので、trim で外れたページは pagefile 側へ行く。追い出し後の比較は
  「マップのハードフォールト（`index.bin` 77 MiB）」対「ヒープのページイン（pagefile）」になる
- 基準の v0.20.0 は v10 の `index.bin` を読む。同じ索引の v10 版と v11 版を用意する必要がある

## 敵対的調査（`workspace/adversarial-1565.txt`）の採否

- **採る: 検証は全ページに触れない。** `colfile::parse` が中身を舐めるのは名前・lower・lf・kana のアリーナと
  `entries` だけで、マスク 3 列（`masks_of`）とビット列（`bits_of`）は範囲と長さしか見ない。マスクは最初の検索
  （`score_one_entry` の事前フィルタ）が初めて読む。上の「冷えの費用は `index_load` に乗り、最初の検索には乗りにくい」は
  偽で、マスクの分（各約 6 MiB）は最初の検索に乗る。下の実測（冷えた q1 の正味 +1.4 ms）と合う
- **採る: 1 文字と 2 文字で読む列が違う。** kana のマスクは `migemo_min_chars`（実 config は 2）以上のクエリでだけ読む。
  計測は 1 文字目（q1 = `c`）と 2 文字目（q2 = `co`）を分けて記録する
- **採る: 実プロファイルは v10。** 実 `index.bin` は v10（28.14 MiB）。v11 は新版で 1 回起動して昇格させた写しを使う。
  検証用プロファイル（`New-SnotraVerificationProfile`）は索引を消すので使わず、実 config の写しを使う
- **採る: `since_key_us` は UI のフレームで量子化される。** 正味の検索時間は一時の計装（下）で取る
- 壊せなかった: hide のたびの `EmptyWorkingSet`（`hide_egui_main` が無条件に呼ぶ）、管理者権限なしでは standby を
  空にできないこと、v10/v11 を別のプロファイルで持てば比べられること

## 実測（2026-12-01・HAL9000・release・実 config の写し・784,020 件）

一時の計測（コミットしない・スクラッチ）: `index.bin` を `FILE_FLAG_NO_BUFFERING` で写して冷やし、起動 →
ホットキーで表示 → `c` → `o`（500 ms 間隔）→ Escape（hide の `EmptyWorkingSet`）→ 3 秒 → 表示 → `c` → `o`。
正味の検索時間は `search_worker` の `engine.search` を囲む一時の trace（`tmp_search:done`）で取った（両版に同じ計装）。
v0.20.0（v10）と main（v11）を交互に、冷えた起動 5 回・温かい起動 5 回（v11 冷えの 1 回は打鍵が届かず欠測）。

| 版・状態 | `post_main` p50 | `index_load` p50 | 最初の q1 正味 | 最初の q2 正味 | hide 後の q1 正味 | hide 後の q2 正味 |
|---|---:|---:|---:|---:|---:|---:|
| v0.20.0 冷え | 172 | 47 | 6.37（5.73〜7.14） | 3.25 | 7.32 | 3.73 |
| v0.20.0 温 | 165 | 37 | 6.22 | 3.22 | 7.06 | 3.59 |
| v11 冷え（4 回） | 49 | 25 | 8.10（7.61〜8.67） | 4.35 | 7.37 | 4.24 |
| v11 温 | 39 | 8 | 6.56 | 3.65 | 7.33 | 4.30 |

（ms・p50。括弧は min〜max）

- 冷えの費用: v11 の `index_load` が +16 ms、最初の q1 が +1.2〜1.4 ms。それでも冷えた v11 の起動は温かい v0.20.0 より速い
- 打鍵から結果まで（`since_key_us`）は約 7 ms 刻みに量子化される。冷えた v11 の最初の q1 は 5 回とも 13.3〜14.0 ms
  （1 フレーム遅れ）、v0.20.0 は多くが 7 ms 台
- hide 後（standby からのソフトフォールト）の q1 は両版で同等
- **別件: 2 文字目（kana のマスクを読むクエリ）の正味が、温かい状態でも v11 で 13〜20% 遅い**（3.22 → 3.65、hide 後 3.59 → 4.30）。
  #1563 で記録した「パスクエリの 1〜3%」より大きく、本 issue の範囲（冷えと追い出し）の外

## 未解決の疑問

1. 冷えたキャッシュで `index_load` と最初の検索がどれだけ伸びるか（v0.20.0 との差）
2. hide → show 後の最初の検索は、製品でもスパイクどおり差が無いか
3. standby からも追い出したあとの最初の検索の差。追い出す手段（管理者権限での purge か、メモリ圧か）
4. 先読みを入れるなら、どの契機で読むか（起動の検証のあとは既にキャッシュに在るので、効くのは追い出し後の show の契機）
