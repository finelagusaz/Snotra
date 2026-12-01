# 調査: #1566 起動の path_merge（13〜14 ms）を縮める

## issue の要約

#1563 の後、起動の区間で最も大きいのは `path_merge`（13〜14 ms）である。中身は PATH の列挙（`enumerate_path_env`）・
既存の索引との照合（`reject_path_candidates`）・末尾への追記である。内訳を測り、効く手を採る。PATH エントリが検索に
現れることは変えない。

## 関連するファイル・シンボル

- `src-tauri/src/main.rs` — 列挙を `path-enumeration` スレッドで索引のロードと並行させ、ロードの後に `join` して
  `IndexMaterial::reject_path_candidates` → `extend_with_path_entries` を呼ぶ。`startup::mark(Phase::PathMerge)` は
  この 3 つの後。**`path_merge` の区間は「列挙の残り（join の待ち）+ 照合 + 追記」である**
- `snotra-core/src/indexer/path_env.rs`
  - `enumerate_path_env` → `read_user_path`（レジストリ）→ `enumerate_path_candidates`
  - `enumerate_path_candidates`: PATH の各ディレクトリを `read_dir` し、拡張子 → `entry.metadata()` の hidden →
    `path.is_dir()` の順に判定する（#1447 で並べ替えた）。`path.is_dir()` はリンクを辿る（`fs::metadata` の syscall）
  - `reject_path_candidates_over` / `reject_existing` — 照合（#1563 で rayon の並列にした）
- `snotra-core/src/indexer/path_env/tests.rs` — `scan_path_dirs_skips_directories_with_executable_extensions` ほか
- `PERFORMANCE.md`「採用: PATH の列挙で `is_dir()` を最後に置く（#1447）」と、その上の候補表の行
  「`path.is_dir()` をやめて `entry.metadata()` の属性語を読む」（中間の形として「リパースポイントのときだけ
  `path.is_dir()`」を挙げ、未実測）

## 実測（2026-12-01・HAL9000・release・実 config の写し・784,020 件・v11・PATH +252 件）

一時の計装（スクラッチの作業ツリー・コミットしない）で、起動の `path_merge` の内訳を 6 回取った。

| 項目 | 値（6 回） |
|---|---|
| `post_main` | 45〜55 ms |
| `index_load` | 7〜11 ms |
| `path_merge` | 15〜20 ms |
| 列挙（スレッドの中の `enumerate_path_env`） | 19.7〜25.6 ms |
| join の待ち | 11.3〜17.1 ms |
| 照合（`reject_path_candidates`） | 2.9〜3.6 ms |
| 追記（`extend_with_path_entries`） | 0.01〜0.02 ms |

**列挙が索引のロードより長く、その残りを join で待っている。** 列挙の中では `read_dir` は 1 ディレクトリ 0.05〜0.2 ms で、
`path.is_dir()` が大半を占める（エントリごとに 0.02〜0.2 ms）。実 PATH は 22 項目で、WindowsApps（181 エントリ・
実行エイリアスはリパースポイント）が 2 回載っている。

一時のテストで列挙の別の形を試した（3 回・結果はどれも現行と同じ 252 件・同じ順）。

| 形 | 列挙 |
|---|---:|
| 現行 | 14.9〜15.4 ms |
| A: `entry.metadata().file_type()` が `is_symlink()`（シンボリックリンク・ジャンクション）のときだけ `path.is_dir()` で辿り、それ以外は属性の `is_dir()` | **1.9〜2.0 ms** |
| A + 同じディレクトリを 2 度読まない | 1.6〜1.7 ms |
| B: 属性が `FILE_ATTRIBUTE_REPARSE_POINT` のときだけ辿る | 11.6〜12.2 ms |
| B + 同じディレクトリを 2 度読まない | 6.4〜6.8 ms |

B が縮まないのは、WindowsApps の実行エイリアス（`IO_REPARSE_TAG_APPEXECLINK`）がリパースポイントだからである。
std の `FileType::is_symlink()`（Windows）は、名前の代理（name surrogate）のリパースタグ（シンボリックリンク・
ジャンクション）でだけ真になる。実行エイリアスは名前の代理ではなく、属性にディレクトリのビットを持たない。

## 再利用できる既存のパターン

- `DirEntry::metadata()` は Windows では `FindFirstFile` のデータから作られ、syscall を払わない（#1447 の記録）
- 拡張子を持つディレクトリを弾く検知器（`scan_path_dirs_skips_directories_with_executable_extensions`）

## 技術的な制約

- `path.is_dir()` の意味論（リンクを辿る）は保つ（#1447 の記録が「挙動差は仕様の判断」としている）。A は
  名前の代理のリンクでは辿るので、リンクとジャンクションの扱いは変わらない
- 名前の代理でないリパースポイント（実行エイリアス・クラウドのプレースホルダなど）は、A では辿らず属性で判定する。
  実行エイリアスはファイルで、辿っても（`CreateFileW` が開けなければ）`false` になる。プレースホルダは属性が実体を表す
- ジャンクションは管理者権限なしで作れる（`mklink /J`）。シンボリックリンクは開発者モードか特権が要る

## 未解決の疑問

1. A で起動の `post_main` がどれだけ縮むか（列挙が 2 ms になれば、索引のロード 7〜8 ms の陰に隠れ、`path_merge` は
   照合の約 3 ms になる見込み）
2. 同じディレクトリを 2 度読まない形を足す価値（A の上では 0.3 ms）
3. 照合の約 3 ms を削る余地（issue の候補 C）

## 敵対的調査（`workspace/adversarial-1566.txt`）の採否

- 5 命題とも壊せなかった（std 1.100 の `sys/fs/windows.rs` で `DirEntry::metadata()` が find data から作られ、`is_symlink()` が名前の代理のタグでだけ真になることを確かめた）
- **採る: リンクの検知器が無い。** 今のテストは通常のディレクトリだけで、A の辿る分岐を外す変異が落ちない。`.exe` 名のジャンクション（ディレクトリを指す）を弾くテストを足す（ジャンクションはファイルを指せないので、ファイルを指すリンクのテストは特権が要り、足さない）
- **採る（不変条件に書く）: 理屈の上で食い違う入力。** 名前の代理でないリパースポイントで、ディレクトリの属性が立ち、開けず、名前が対象の拡張子で終わるもの（クラウドのプレースホルダのフォルダなど）。現行は開けずに `false`（候補に残る）、A は属性で `true`（弾く）。除外する側に倒れ、実在性はほぼ無い。実 PATH には 0 件
- 採る: 起動中の列挙は単体の 1.3〜1.7 倍に膨らむ。A でも 3 ms 前後で、ロードの陰に隠れる見込みは変わらない。起動の前後は実装の段で測る
- 採る: 同じ変更で `PERFORMANCE.md` の候補表と、`enumerate_path_candidates` の「リンクを辿る意味論は保つ」のコメントを直す
- 測定環境: 実 config は `include_path_env = true`・`show_hidden_system = true`。既定はどちらも false で、既定の利用者には path_merge が走らない
