# 調査: #1712 検索対象のフォルダを `/` 区切りで書くと、アイコンが 1 つも出ない

起点: `origin/main` = `47f4c492`

## issue の要約

`[[paths.scan]]` の `path` を `/` 区切りで書くと、そこから登録した項目のアイコンがすべて失敗する。検索はできる。`\` で書いたときと同じアイコンが出ればよい。

## 事実

### 原因（実測）

`SHGetFileInfoW` を単独で呼んだ（pwsh -STA・`SHGFI_ICON | SHGFI_SMALLICON`・2 周・2027-01-02）。2 周とも同じ結果だった。

| 入力 | 戻り値 | HICON |
|---|---|---|
| `C:\Windows\System32\notepad.exe` | 1 | あり |
| `C:/Windows/System32\notepad.exe`（走査が作る形） | 0 | 無し |
| `C:/Windows/System32/notepad.exe` | 0 | 無し |
| `C:\Windows/System32\notepad.exe` | 0 | 無し |
| `C:/Windows` | 0 | 無し |
| `C:\Windows` | 1 | あり |
| `\\localhost\C$\Windows\notepad.exe` | 1 | あり |
| `//localhost/C$/Windows\notepad.exe` | 0 | 無し |
| `C:\Windows\\System32\notepad.exe`（`\` の重複） | 0 | 無し |

- `/` が 1 つでもあると失敗した。失敗の種類は戻り値 0、つまり `IconFailure::ShellQueryFailed`（`src-tauri/src/icon.rs` の `shell_icon`）である。`GetLastError` の値は、成功時にも 0 以外が残るので根拠にしない。
- `ShellQueryFailed` は `is_transient()` が偽なので、再試行されない。失敗は `icons.bin` へ書かれない（`load_icon_pngs_with` が `insert` するのは `Ok` の分岐だけ）。直した版を起動すれば取り直される。

### アイコンのキーの出所（`SearchResult::icon_key` を通るもの）

| 出所 | `/` が入りうるか |
|---|---|
| 走査の根（`indexer/scan.rs` の `scan_directory`。`DirEntry::path()` は根の綴りへ連ねる） | 入る（`dedup_scan_paths` は `path` の綴りを残す） |
| インスタントコマンドの `exe`（`instant.rs` の `icon_source_of`。展開した `exe` をそのままキーにする） | 入る |
| ユーザーの `PATH`（`indexer/path_env.rs` の `enumerate_path_candidates`。書かれたディレクトリへ連ねる） | 入る |
| フォルダ展開（`folder.rs`。開いたフォルダの綴りへ連ねる） | 入る（上の行から開いたとき） |

どれも `extract_png` → `extract_icon` → `extract_icon_once` を通り、`SHGetFileInfoW` へ渡る。

### 同じパスを受け取るほかの API

- `ShellExecuteW`（`commands/launch.rs` の `launch_item_core`）: `/` だけ・混在のどちらの `.cmd` も起動できた（印のファイルで確認・実測）
- `GetFileAttributesW`（`uses_generic_folder`）: Win32 のファイル API なので `/` を受け付ける。`may_look_generic` は両方の区切りを扱う
- `ExtractIconW`（`platform/tray.rs`）: 渡すのは `current_exe()` だけで、設定のパスは通らない。対象外

## 再利用できる既存のパターン

- `compute_parent_dir`（`egui_shell/search_state.rs`・#841）: 使う場所で `replace('/', "\\")` してから扱い、設定の表記は変えない
- `may_look_generic`（`icon.rs`）: 同じ置き換えを関数の中で行う

## 技術的な制約

- キャッシュ（`icons.bin`）・テクスチャ・剪定のキーは、行の `icon_key()` の綴りで一致させている。キーの側を変えず、API へ渡す文字列だけを変える
- `compute_config_hash`（`indexer/cache.rs`）は根の `path` を綴りのまま足す。設定側で綴りを変えると、`/` で書いている利用者の `index.bin` が無効になり、全走査が 1 回走る
- `apply_migrations` が真を返すと `config.toml` が書き戻される。設定側でそろえると、手で書いた表記がファイルごと変わる

## 案の比較

1. 設定を読むときにそろえる: 覆うのは走査の根だけで、インスタントコマンドの `exe` と `PATH` は残る。全走査 1 回と `config.toml` の書き換えも伴う
2. `SHGetFileInfoW` へ渡す直前にそろえる: 表の 4 つの出所をすべて覆う。永続形式も設定の表記も変わらない → **採る**

## 未解決の疑問

- CI の Windows ランナーで `SHGetFileInfoW` が絵を返すかは測っていない。テストは「`\` で書いたときと同じ結果」を比べる形にし、環境の前提を assert しない
- `\` の重複（`C:\Windows\\System32\…`）でも失敗する。issue の範囲外（`/` ではない）なので、直さず報告に留める

## 敵対的調査（`workspace/adversarial-1712.txt`）の採否

壊せなかった: `/` があると失敗する・抽出はすべて `extract_icon_once` を通る・失敗は永続化されない・設定側でそろえる案の難点・置き換えで成功から失敗へ転じる入力は無い（試した範囲）・`ShellExecuteW` は `/` の `.cmd` を起動する・`GetFileAttributesW` は `/` を受ける。

壊せた（本文と食い違うときは、この節が正しい）:

- B1 置き換えるだけで成功する、は一般には偽（`\` の重複・`.`/`..`・ドライブ無しは残る）: 採る。主張を「`/` が原因の失敗だけを直す」へ狭める
- B2 `\` の重複はこの PC の `PATH` にある（`nvm\\.nodejs`・`include_path_env = true` を再確認）: 事実として採る。issue の範囲外なので直さず、利用者へ報告する
- B3 ふつうのフォルダの行は、標準の絵で描くので失敗しない（`commands/icon.rs` の `is_generic` の分岐）: 採る。失敗するのはファイルの行と、個別に取るフォルダの行
- B4 キーの出所に、ツール選択の行（`search_state.rs` の `enter_tool`。`openers.tools` の `exe`）が抜けていた: 採る。同じ経路を通るので、案 2 が覆う
- B5 第 3 の案（`std::path::absolute` で重複や `..` も直す）: 採らない。相対パスを CWD 起点にするなど、issue が求めない挙動まで変える
- B6・B7 CI の runner では `SHGetFileInfoW` が `ShellQueryFailed(1008)` を返す記録がある（`scripts/lib/SnotraSmoke.psm1`・#872）。両辺を比べるテストは CI で空振りしうる: 採る。`resolve_to_full_path` の中でそろえ、戻り値の文字列も検査する
- B8 外部ツールへ渡す `{path}` には混在した綴りが残る: 事実として採る。アイコンの issue の範囲外
