# #1662 調査: 読めない除外を設定画面に出す

## 要約

`paths.exclude` の読めない要素は走査に使われず、stderr に出るだけで設定画面に現れない。利用者は効いていないことに気づけない。

## 事実

- `snotra-core/src/exclude.rs` の `ExcludeList` が、読めない要素を書かれたままの文字列で持つ。`ExcludeList::unreadable()` は pub で、`snotra-settings` から呼べる。理由は保持していないが、`ExcludeRule::parse` を同じ文字列へもう一度当てれば同じ `ExcludeRuleError` が返る（純粋関数で、読み込みと同じもの）
- 読めない要素が画面へ届くのは、設定アプリが `config.toml` を読んだときと、バックアップをインポートしたとき（`tabs/backup.rs` の `handle_import_result` → `app.rs` で `draft` と `saved` へ入る）である。モーダルと候補は `ExcludeRule` しか足さない
- 除外の画面は `snotra-settings/src/tabs/index.rs` の `exclusions_view`。絞り込み欄 → 説明 → `style::tab_scroll_area` の中に行、の順
- `ExcludeRuleError` → 文言は `exclude_error_label`。モーダルの入力欄を前提にした言い方（「入力してください」）を含む。`UnknownKind` は `ExcludeRule::parse` だけが返し、モーダル（`ExcludeRule::new`）は返さないので、`TrKey::ErrExcludeUnknownKind` は今どの画面にも出ない
- 「初期設定に戻す」は `draft` を `Config::normalized_default()` に置き換えるので、読めない要素も draft から消える。保存するまで `config.toml` は変わらず、「破棄」で戻せる
- サブタブの「除外 N」と「N 件中 M 件」の N は、読めた除外だけを数える（`Deref` で `Vec<ExcludeRule>` として数えるため）
- `SPEC.md`「13.1 設定データ」は「設定画面には表示しない」と書いている。仕様変更である

## 再利用するもの

`style::list_item`（actions を空にすれば読み取り専用の行になる）、`style::hint`、`exclude_error_label` は、入力欄の操作を促す文を返すので、読み取り専用の行には使わない

## 制約

- 行の id は `push_id` で分ける。ScrollArea の先頭に置く行の数は、開いている間は「初期設定に戻す」「破棄」でしか変わらない
- ScrollArea の先頭に置く。末尾に置くと、除外が多いとき気づけない

## 未解決の疑問

なし

## 敵対的調査（`workspace/adversarial-1662.txt`）の採否

- 採用: インポートの経路（上に反映。表示の実装は `draft` を見るので変わらない）
- 採用: 理由の文言を読み取り専用の行に合わせて別に持つ
- 採用: 読めない要素だけのとき「除外が設定されていません。」を出さない
- 採用: `SPEC.md` 13.1 に「既定値に戻して保存すると消える」を足す
- 見送り: 「対象」を開いている間は気づけない。裁定は「除外」に出すことなので、サブタブの見出しは変えない
- 見送り: 前置の行数が変わると後続の行の id が変わる。変わるのは「初期設定に戻す」「破棄」とインポートのときだけで、行は入力の状態を持たない
