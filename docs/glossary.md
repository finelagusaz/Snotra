# 用語集

このリポジトリの文書とコメントで、意図して使い続けている語の意味を書く。読み手が知らない語でつまずかないようにするためのものである。

## 使い方

- ここにある語は、そのまま使ってよい。意味をずらして使わない。
- 新しい語が要るときは、まずその分野の標準の語を使う（判定は `docs/comment-guidelines.md`「言語（日英）」）。標準の語で言えない語を初めて書くときは、括弧で原語か一言の説明を添える。その語を 2 つ目のファイルに書くときに、ここへ足す（その語がほかのファイルに既にあるかは `git grep` で分かる）。
- ここは使う語の一覧であり、使わない語の一覧ではない。直してきた直訳語の記録は置かない。

## 語

| 語 | 原語 | 意味 |
|---|---|---|
| 正本 | source of truth | ある事実を正式に持つ、ただ 1 つの場所。ほかの場所はここを指す |
| 写し | copy | 正本の事実を、ほかの場所に書き写したもの。正本が変わると古くなる |
| 母集団 | population | 検査や列挙が、漏れなく見るべき対象の全体 |
| 述語 | predicate | 検査で、対象が条件に当たるかどうかを決める判定 |
| 照合 | verification | 写しや参照を、正本と突き合わせて確かめること |
| 親の照合状態 | parent match state | パスクエリの needle に対する、親フォルダの正規化キーの照合の結果。親のキーが needle を含むか、needle の最後の区切りを親と子の間の区切りに重ねて（境界の照合）一致しうるか、どちらでもないかを持ち、子の一致を子のキーを組み立てずに決める（`search/scoring.rs` の `ParentMatch`・#1631） |
| 照合キー | match key | 2 つの文字列が一致するかを比べるために正規化した形。ここでの「照合」は上の verification ではなく文字列の比較（collation）の意味である。走査の除外では小文字化してから NFC にした形（`query::lower_composed`）で、識別用のパスキー（`normalize_entry_key`）とは別の規則である（`exclude.rs` の `ExcludeRule::match_key`・#1632） |
| 照合オートマトン | string-matching automaton | パスクエリの needle を 1 バイトずつ照合する KMP の DFA。キーのバイトを流した状態が「needle の接頭辞のうち、ここまでの接尾辞である最長のもの」を表し、親の段の状態に子の 1 段を流すだけで子の段の状態が求まる（`search/path_store.rs` の `PathAutomaton`・#1635） |
| 前順 | pre-order | ツリーを歩いた順に並べた列で、各ディレクトリのエントリを列挙順に置き、フォルダの直後にその中身を置くもの（索引の走査が返す列の順。`snotra-core/src/indexer/scan.rs`） |
| 分離プロファイル | isolated profile | `SNOTRA_CONFIG_DIR` が実プロファイル（`%APPDATA%\Snotra`）以外を指す起動。単一インスタンス・スタートアップ登録・既定ホットキーが普段使いの Snotra から分かれる（`SPEC.md` §13）。スクリプトが作る検証用プロファイルは、その一種である |
| 着地 | resolve | 参照（intra-doc link など）が、実在する対象に当たること |
| 規範（規範文書） | norm | 作業の決まりを書いた文書。ルート `CLAUDE.md`・`AGENTS.md`・`.claude/rules/`・`.claude/skills/` |
| セーフティネット | safety net | 誤りを止める仕組みの総称。hook・CI・`.githooks/`・`.claude/settings.json`・規範。対象の正本は `AGENTS.md`「条件別チェック（トリガー → 参照先）」 |
| 常時ロード | always loaded | 毎セッション文脈に入ること。ルート `CLAUDE.md` と `AGENTS.md` が当たる。`.claude/rules/` は、編集するファイルのパスに応じて読み込まれる |
| 機構 | mechanism | 散文の決まりではなく、自動で働く検査や hook |
| 検知器・検出器 | detector | 誤りがあれば赤になるテストや検査。2 つの語は同じ意味 |
| 変異・変異注入・フォールトインジェクション | mutation / fault injection | 検知器が効くかを、対象を故意に壊して確かめること。壊すのは複製に限る（`.claude/rules/safety-nets.md`） |
| カナリア | canary | 検査の前提（母集団など）が壊れたら赤になるように置いた、見張りのテスト |
| 偽陰性 | false negative | 赤になるべきところで、緑のまま通る誤り |
| 偽陽性 | false positive | 問題が無いのに赤になる誤り |
| 受容する残余 | accepted residual risk | 承知のうえで塞がずに残す欠点。残す理由とあわせて書く |
| 実測 | measured | 推論ではなく、実機や実データで測って確かめたこと |
| 適用範囲 | scope | 決まりや検査が当てはまる範囲 |
| 足場 | scaffold | 調査や測定のための一時的なコード。作るときに、撤去する時期も決める（`docs/development-principles.md`「観測するとき」） |
| fail-closed／fail-open | — | 判定できないときに、止める側を選ぶ設計／通す側を選ぶ設計 |
| 委譲先 | delegate | 作業を任せたサブエージェント |
| 自己承認 | self-approval | 計画の承認を、人に問わずにエージェントが記録するもの。人にしか答えられない問いが残らない計画にだけ許す（基準の正本は `/start-issue`「5c. 承認」） |
| （裁定） | — | 計画の未確定欄で、要求の解釈・好み・範囲のように人にしか答えられない項目に付ける印。1 件でもあれば、その計画は人間承認になる |
| 対称ペア | symmetric pair | show／hide のように、片方を変えたらもう片方も見直す組 |
| 証人・証人型 | witness | ある条件が成り立つことを、コンパイラが確かめる形で示す値・型・構文。例: イベントループスレッド上でしか作れない `EventLoopProof`（引数に要求すると、スレッドの外からの呼び出しがコンパイルできなくなる）、variant の足し忘れを compile-fail にする網羅 `match` |
| 列ファイル | columnar file | `index.bin` の v11 からの形（#1563）。`SearchEngine` の列を列ごとに 8 バイト境界の固定幅で並べたファイル。読むときはメモリマップし、そのまま索引の列にする（`snotra-core` の `indexer/colfile.rs`） |
| 本体・末尾 | base / tail | 索引の列の記憶域を成す 2 つの部分。本体は列ファイルのマップか所有バッファを指す。末尾は、PATH エントリなどロードの後で足した要素を所有で持つ（`snotra-core` の `columns.rs`） |
| 地・パネル・文字・控えめな文字・選択（色の役割） | canvas / surface / ink / muted ink / selection | 検索 UI の config の 5 色（`[visual]`）を、使う場所ではなく役割として呼ぶ名前。地 = 背景色、パネル = 地の上に載る入力欄背景色、文字 = テキスト色、控えめな文字 = ヒント文字色、選択 = 選択行色。どの場所のどの要素がどれを使うかの正本は `src-tauri/src/egui_shell/visual.rs` の `//!`（`SPEC.md` §11） |
| 間隔の段・面の余白・文字の余白・縦の線（面の線・文字の線）（余白と文字の位置の文法） | spacing step / surface inset / text inset / vertical line | 検索 UI の余白と文字の位置を導く語。間隔の段 = 余白を導く元になる少数の値で、面の余白と文字の余白の 2 つ。面の余白 = バー内余白を整数 px へ丸めた値（縁から面まで・面と面の間・アイコン枠と文字の間）。文字の余白 = 面の端から文字までの距離（4px）。縦の線 = この 2 段から引く、要素を揃える列。面の線は縁から面の余白の列（面の端を置く）、文字の線は縁から面の余白 + 文字の余白の列（文字の左端を置く）。正本は `src-tauri/src/egui_shell/layout.rs` の `//!`「余白と文字の位置の文法」（`SPEC.md` §11） |
| 入れ子・ピル（角丸の文法） | nested / pill | 検索 UI の角丸を導く 2 つの規則。入れ子 = 外側の形の中に置く形を外側と同心にする（半径は「外側 − 余白」、下限は外側の半分）。ピル = 細い形の両端を半円にする（半径は短辺の半分）。どの形にどちらを当てるかの正本は `src-tauri/src/egui_shell/layout.rs` の `//!`「角丸の文法」（`SPEC.md` §11） |
| 発行の間隔・armed の窓（検索 debounce） | fire interval / armed window | 検索 debounce（`Debouncer`）が持つ 2 つの時間（#1599）。発行の間隔 = 最後の打鍵からこれが過ぎると、予約した trailing の検索を出す（その前に次の打鍵が来たら、その打鍵の leading が代わる）。過ぎた後の次の打鍵は、また leading で即座に検索を出せる。armed の窓 = 最後の打鍵からこれが過ぎるまで armed（打鍵がまだ続いている、の信号）が立つ。読み手は `Debouncer::is_armed` の呼び出し点である。長さの正本は `LauncherController::new_search_debounce` |
