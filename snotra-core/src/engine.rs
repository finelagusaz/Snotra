//! 検索・履歴・設定を単一ロック下に統合する facade（`Engine`）。
//!
//! `SearchEngine` + `HistoryStore` + `Config` を1つの `Mutex<Engine>` にまとめ、Tauri 側の
//! 多重ロックを解消する。ロック保持時間を最小化するため、ロック外で扱うスナップショット/
//! 構築物 `FolderListContext`・`PrebuiltIndex`・`PreparedHistorySave` を公開する。
//!
//! **config 変更と index 再構築のコヒーレンシ判断は `index_stale` ledger に閉じる**——
//! [`Engine::mark_index_stale`] / [`Engine::request_rescan`] / [`Engine::begin_index_drain`]（snapshot）/
//! [`Engine::complete_index_drain`]（swap + re-diff で stale をクリア）/ [`Engine::is_index_stale`]。
//! **走査が要るかも同じ ledger が決める**（#1456）——走査の要求の世代と、`index.bin` が
//! いまの索引と同じ走査の結果か（`cache_in_sync`）を持ち、[`IndexDrain::must_scan`] で返す。
//! 外側の `Mutex<Engine>` の内側に閉じることが、config 変更→index 再構築の lost-update を塞ぐ
//! 根拠である（#347/#348-A）。消費者は `snotra` crate の `indexing.rs` と `config_watcher.rs` で、
//! そちらの `AtomicBool` 2 つ（`indexing` / `index_build_started`）は二重ビルド防止と UI 表示専用
//! であり、コヒーレンシ判断をそこから導かない。
//!
//! **設定だけは外側の `Mutex` を経ずに読める**（#1032・[`Engine::config_handle`] の doc が正本）。検索は `&mut self` を要求するので外側の `Mutex` を長く握り（実運用点での保持時間も同 doc が持つ）、その間 UI が同じ `Mutex` 越しに設定を読んでいたのが #1032 の主因だった。

use crate::config::{Config, ExcludeRule, ScanPath};
use crate::folder;
use crate::history::{HistoryStore, PreparedHistorySave};
use crate::indexer::{AppEntry, IndexMaterial, ScanTarget};
use crate::search::{SearchEngine, SearchMode, SearchOptions};
use crate::ui_types::SearchResult;
use std::path::Path;
// `RwLockReadGuard` は `use` へ載せない——唯一の使い手 `config()` が `#[cfg(test)]` で
// 閉じており（#1123）、載せると非テストビルドで未使用 import になる。
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy)]
pub struct FolderListContext {
    mode: SearchMode,
    show_hidden_system: bool,
    max_results: usize,
}

impl FolderListContext {
    pub fn read_dir_entries(
        &self,
        dir: &Path,
        filter: &str,
    ) -> std::io::Result<Vec<folder::DirEntryData>> {
        folder::read_dir_entries(dir, filter, self.mode, self.show_hidden_system)
    }

    /// キャッシュ済みソート結果を現フィルタで同期に絞る（#532 SU3 M2）。SearchMode を
    /// 呼び出し側（src-tauri driver）へ露出させないためのラッパー。
    pub fn filter_sorted(&self, cached: &[SearchResult], filter: &str) -> Vec<SearchResult> {
        folder::filter_sorted(cached, filter, self.mode, self.max_results)
    }
}

/// `SearchEngine` を Mutex 外で事前構築するためのラッパー型。
/// `Engine::complete_index_drain` でロック保持時間を最小化したスワップが可能。
pub struct PrebuiltIndex(SearchEngine);

impl PrebuiltIndex {
    /// `Vec<AppEntry>` から建てる。**製品経路は通らない。**
    ///
    /// **`#[cfg(test)]` で締めてある。** かつては「`snotra-core/tests/` の統合テストが外部クレートとしてリンクするため締められない」と書いていたが、**その呼び出し元は 1 つも存在しなかった**（grep 実測）。締めていなかったせいで「製品コードから新たに呼ばないこと」という規約だけが残り、破ってもツリーを建て直すぶん静かに遅くなるだけで、型は同じ `PrebuiltIndex` を返すのでレビューでも実行結果でも差が見えなかった。
    ///
    /// **「今はコンパイラが拒む」と書いてはならない**（かつてそう書いていた）——`#[cfg(test)]` が閉じるのはこのシンボル名だけで、同じ障害（`Vec<AppEntry>` から建て直す）は `from_material(IndexMaterial::from_tree(IndexTree::build(entries)))` として書けていた。**塞いだのは `IndexTree::build` を `pub(crate)` へ下げたことである**——crate 外から手に入るツリーは `IndexTree::empty()` だけになり、その連鎖は今はコンパイルを通らない。**crate 内では今も書ける。**
    #[cfg(test)]
    pub fn new(entries: Vec<AppEntry>, migemo_enabled: bool) -> Self {
        Self(SearchEngine::new_with_migemo(entries, migemo_enabled))
    }

    /// [`IndexMaterial`] から構築する。**製品はこの 1 つだけを通る。**
    ///
    /// 材料の形で分岐しない（分岐は `SearchEngine::from_material` の 1 か所に閉じている）。
    pub fn from_material(material: IndexMaterial, migemo_enabled: bool) -> Self {
        Self(SearchEngine::from_material(material, migemo_enabled))
    }
}

/// [`Engine::complete_index_drain`] が差し替えで外した索引。**呼び出し側は `Mutex<Engine>` を
/// 外してから drop する**——列ファイルのマップの解除や大きな所有の列の解放（#1563 の実測で数 ms）を、
/// 検索が待つロックの保持時間に入れないため。
#[must_use = "束縛せずに捨てると、外した索引の解放がロックの中で走る"]
pub struct RetiredIndex {
    _engine: SearchEngine,
}

impl RetiredIndex {
    #[cfg(test)]
    fn entry_count(&self) -> usize {
        self._engine.entry_count()
    }
}

/// インデックス（`SearchEngine`）の構築入力。config から焼き込まれるカテゴリ B の入力一式（issue #347）。
/// `config_watcher` の再構築要否判定（old/new 差分）と `complete_index_drain` の re-diff
/// （ビルド開始時スナップショット/現在）で**この単一定義を共有**する（needs_reindex と in-flight
/// needs_rebuild の二重メンテを解消）。
///
/// **ここに載せてよいのは「変わったら索引を建て直さねばならない入力」だけである。**
/// `appearance.show_icons` は長らく例外で（icon-stale を index-stale に相乗りさせていた）、
/// #996 で索引照合の剪定が消えた後は「アイコンキャッシュを落とす契機」としてしか残って
/// いなかった。**契機を運ぶために全再構築を kick するのは対価が釣り合わない**——判定は
/// この構造体の不一致ゆえ**向きを持たず**、`false → true` でも 313,028 件を建て直したうえで
/// 破棄側は何もしない。ゆえに `show_icons` は外し、破棄は `config_watcher` が
/// true → false のエッジで直接撃つ形へ移した（`snotra` の `icon::drop_icon_cache` が正本）。
#[derive(Debug, Clone, PartialEq)]
pub struct IndexInputs {
    pub scan: Vec<ScanPath>,
    /// 走査の除外。変えたら走査し直す（`index.bin` の `config_hash` も変わるので、読み直しでは済まない）。
    pub exclude: Vec<ExcludeRule>,
    pub show_hidden_system: bool,
    pub include_path_env: bool,
    pub migemo_enabled: bool,
}

impl IndexInputs {
    pub fn from_config(config: &Config) -> Self {
        Self {
            scan: config.paths.scan.clone(),
            exclude: config.paths.exclude.to_vec(),
            show_hidden_system: config.search.show_hidden_system,
            include_path_env: config.search.include_path_env,
            migemo_enabled: config.search.migemo_enabled,
        }
    }

    /// 走査対象（走査と `index.bin` の照合に渡す組）。
    pub fn scan_target(&self) -> ScanTarget<'_> {
        ScanTarget {
            scan: &self.scan,
            exclude: &self.exclude,
            show_hidden_system: self.show_hidden_system,
        }
    }
}

/// 1 回の drain の基準（[`Engine::begin_index_drain`] が返し、[`Engine::complete_index_drain`] へ戻す）。
#[derive(Debug, Clone, PartialEq)]
pub struct IndexDrain {
    /// ビルド開始時の index 入力。complete の re-diff の相手。
    pub inputs: IndexInputs,
    /// 走査しなければならないか。**private にしてある**——書き換えられると、呼び出し側が ledger の
    /// 判定を飛ばせる（`/s` と初回構築が黙って走査しなくなる）。読む口は [`IndexDrain::must_scan`]。
    must_scan: bool,
    /// begin の時点の走査要求の世代。complete が「走査でどこまで満たしたか」を記録するのに使う。
    rescan_generation: u64,
}

impl IndexDrain {
    /// 走査しなければならないか。偽なら、`index.bin` を読み直して建ててよい（読めなければ走査する）。
    pub fn must_scan(&self) -> bool {
        self.must_scan
    }
}

/// drain が索引をどう建てたか（[`Engine::complete_index_drain`] へ渡す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrainOutcome {
    /// 走査せず、`index.bin` を読み直して建てた。
    Loaded,
    /// 走査して建てた。`saved` は `index.bin` へ書けたか。
    Scanned { saved: bool },
}

pub struct Engine {
    search_engine: SearchEngine,
    history: HistoryStore,
    /// 設定。**外側の `Mutex<Engine>` とは別の錠の内側にある**（#1032）。
    ///
    /// 書き手は `update_config` の 1 本だけで、それは `&mut self` を要求する——**つまり
    /// 書き込みは外側の `Mutex` の内側でしか起きない**。この非対称が意図である: 読みは
    /// 外側の錠を要らないが、書きは要る。`complete_index_drain` が
    /// 「index を swap してから現在の `IndexInputs` と照合する」を原子に行えるのは
    /// この性質による（#347/#348-A の lost-update 対策）。**`update_config` を
    /// `&self` へ変えてはならない**——変えた瞬間にその原子性が崩れる。
    config: Arc<RwLock<Config>>,
    /// インデックスが現在の config の `IndexInputs` を反映していない可能性を表す（issue #347/#348-A）。
    /// `start_index_build`（ビルド要求）が `mark_index_stale` で立て、`complete_index_drain` が
    /// 「ビルド開始時スナップショット == 現在」のときだけ落とす。コヒーレンシ判断を engine Mutex
    /// （軸1）に閉じ、lost-update ウィンドウを塞ぐための単一の真実。
    index_stale: bool,
    /// 走査の要求の世代。[`Engine::request_rescan`] が 1 つ進める（#1456）。走査を要求しない
    /// 再構築では、走査が要るかは `index.bin` との照合で決まる。
    rescan_requested: u64,
    /// 走査で満たした要求の世代。`rescan_requested` に追いつくまで stale を落とさない。
    rescan_done: u64,
    /// `index.bin` が、いまの索引と同じ走査の結果だと言えるか（#1456）。偽なら、走査を要求しない
    /// 再構築でも `index.bin` を読まずに走査する。走査の complete が保存の成否で置き直す。
    cache_in_sync: bool,
}

impl Engine {
    /// 履歴のビット列（#1664）はここでは組まない（製品は空の索引でしか呼ばない）。最初の検索の
    /// 入口が同期する（`SearchEngine::search_with_options`）。
    pub fn new(entries: Vec<AppEntry>, history: HistoryStore, config: Config) -> Self {
        let search_engine = SearchEngine::new_with_migemo(entries, config.search.migemo_enabled);
        Self {
            search_engine,
            history,
            config: Arc::new(RwLock::new(config)),
            index_stale: false,
            rescan_requested: 0,
            rescan_done: 0,
            cache_in_sync: false,
        }
    }

    /// [`IndexMaterial`] から構築する。**起動経路が通る唯一の入口である。**
    ///
    /// **材料の形で入口を分けない**（かつては `new_from_tree` / `new_from_cache` の 2 本があり、呼び出し側が `match` で捌いていた）。分岐は `SearchEngine::from_material` の 1 か所に閉じており、**どちらの分岐が選ばれるかの正本は `IndexMaterial::from_tree` の呼び出し元（`IndexMaterial` の doc）である**。
    ///
    /// **版の番号を書かない。** 番号を書くと版を上げるたびにこの散文だけが古くなる（`INDEX_CACHE_VERSION` の doc が「現行は v5・実運用点は v6 のまま」というそれ自体矛盾した文が残った事例を記録している）。
    ///
    /// **履歴のビット列（#1664）をここで組む**——組まないと、最初の打鍵の検索が全件の走査を払う
    /// （額は `PERFORMANCE.md`）。
    pub fn from_material(material: IndexMaterial, history: HistoryStore, config: Config) -> Self {
        let mut search_engine = SearchEngine::from_material(material, config.search.migemo_enabled);
        search_engine.sync_history_bits(&history);
        Self {
            search_engine,
            history,
            config: Arc::new(RwLock::new(config)),
            index_stale: false,
            rescan_requested: 0,
            rescan_done: 0,
            cache_in_sync: false,
        }
    }

    pub fn search(&mut self, query: &str) -> Vec<SearchResult> {
        // **3 つの値を 1 つの読みから取る。** `&mut self` ゆえ外側の `Mutex` は保持されており、
        // 書き手（`update_config`）はそれを要求するので途中で入れ替わることはない——ここで
        // guard を分けても壊れはしないが、分けない形が「同じ config から導いた 3 つ」である
        // ことを表す（#1032）。
        let cfg = self.config.read().unwrap();
        let mode = SearchMode::from(cfg.search.normal_mode);
        let boost = SearchOptions::from(&cfg.search);
        // result_limit が取得上限。visible_rows はウィンドウ可視行数のみを制御する。
        let fetch_limit = cfg.search.effective_result_limit();
        drop(cfg);
        self.search_engine
            .search_with_options(query, fetch_limit, &self.history, mode, boost)
    }

    pub fn recent_history(&self) -> Vec<SearchResult> {
        let max = self.config.read().unwrap().search.effective_recent_limit();
        self.search_engine.recent_history(&self.history, max)
    }

    pub fn capture_folder_list_context(&self) -> FolderListContext {
        let cfg = self.config.read().unwrap();
        FolderListContext {
            mode: SearchMode::from(cfg.search.folder_mode),
            show_hidden_system: cfg.search.show_hidden_system,
            max_results: cfg.search.effective_result_limit(),
        }
    }

    /// folder ナビゲーション時に全件を全順序でソート（上限なし）して返す。driver がキャッシュし、
    /// 打鍵フィルタは `FolderListContext::filter_sorted` で同期に行う（#532 SU3 M2 B）。
    /// history は呼んだ時点の最新状態を使う。`ctx` は I/O の前にロックの外で取ったスナップショットなので、
    /// 設定と history の時点は揃わないが、history が効くのは並び順だけである。
    pub fn finalize_folder_list_unlimited(
        &self,
        entries: Vec<folder::DirEntryData>,
    ) -> Vec<SearchResult> {
        folder::sort_entries_unlimited(entries, &self.history)
    }

    /// 起動を記録し、履歴のビット列（#1664）を合わせる。新しい末尾セグメントが増えたときだけ
    /// 全件の走査が乗る（打鍵の後の検索ではなく、起動の記録の時点で払う。増えなければ集合の引きだけで戻る）。
    pub fn record_launch(&mut self, path: &str, query: &str) {
        self.history.record_launch(path, query);
        self.search_engine.sync_history_bits(&self.history);
    }

    /// フォルダの展開を記録する。**履歴のビット列はここで合わせない**——呼び出し側はロックを
    /// 握ったまま、この後でフォルダを読む。次の検索の入口が同期する（#1664）。
    pub fn record_folder_expansion(&mut self, path: &str) {
        self.history.record_folder_expansion(path);
    }

    pub fn prepare_history_save_if_dirty(&mut self, threshold: u32) -> Option<PreparedHistorySave> {
        // top_n は現在の config から live-read で渡す（焼き込まない、issue #348）。
        let top_n = self.config.read().unwrap().search.effective_result_limit();
        self.history.prepare_save_if_dirty(threshold, top_n)
    }

    pub fn prepare_history_flush(&mut self) -> Option<PreparedHistorySave> {
        let top_n = self.config.read().unwrap().search.effective_result_limit();
        self.history.prepare_flush(top_n)
    }

    /// 現在の設定を読む。**guard を返す**（#1032 で `&Config` から変わった）。
    ///
    /// **保持したまま `update_config` を呼ばないこと**——同じ `RwLock` を読みと書きで
    /// 二重に取ることになり、同一スレッドで自己デッドロックする。値を使い終えたら落とすか、
    /// 必要な値をコピーしてから手放す。
    ///
    /// **`#[cfg(test)]` で閉じてある**（#1123）。外側の `Mutex<Engine>` 越しに config を読むと
    /// フレームが検索の完了まで返らないため、製品はこの綴りを使ってはならない。かつては
    /// `src-tauri/clippy.toml` の lint がそれを禁じ、例外地点が `#[expect]` で分類を記録して
    /// 開けていたが（#1122）、**読み手が 1 つも残らなくなったので lint ごと撤去し、規範を
    /// コンパイラへ移した**——`src-tauri` は `AppState::read_config` を通す。
    ///
    /// **`pub(crate)` では足りない**——製品の読み手が居なくなると `dead_code` が立ち、
    /// `-D warnings` の下で赤くなる。**公開面を減らすほうが、禁止を 1 つ足すより強い**
    /// （同じ判断の先例は `search.rs` の `sorted_prefix_len`）。
    #[cfg(test)]
    pub(crate) fn config(&self) -> std::sync::RwLockReadGuard<'_, Config> {
        self.config.read().unwrap()
    }

    /// 設定を差し替える。**`&mut self` である**（外側の `Mutex<Engine>` を要求する）。
    ///
    /// この非対称の理由と、`&self` へ変えてはならない理由は `config` フィールドの doc。
    pub fn update_config(&mut self, config: Config) {
        *self.config.write().unwrap() = config;
    }

    /// 設定の共有ハンドルを渡す（#1032）。
    ///
    /// **UI が毎フレーム行う live-read を、外側の `Mutex<Engine>` の外へ出すための口である。** 検索の worker は `search` の間じゅう外側の `Mutex` を握るため、UI が同じ錠越しに設定を読むと、そのフレームは worker の走査が終わるまで返らない（`read_window_width` の読み max の実測値は `PERFORMANCE.md`「設定の読みを engine lock の外へ出す」）。
    ///
    /// **実運用点での保持時間は 40〜95 ms である**（#1032 実測）。**この値の正本はここであり、他の箇所はここを指す**——`PERFORMANCE.md` に記録の在る `read_window_width` の読み max と違って、この値は #1032 の計装（撤去済み）でしか測られておらず、寄せる先が他に無い。
    ///
    /// **返すのは同じ `Arc` であって写しではない**——`update_config` の書き込みは、この
    /// ハンドルを持つ読み手へそのまま届く。別々に持って両方へ書く形にすると、書き手が
    /// 片方を忘れた瞬間に UI と検索が違う設定で動く。
    pub fn config_handle(&self) -> Arc<RwLock<Config>> {
        Arc::clone(&self.config)
    }

    /// テスト専用。本番コードは `complete_index_drain` を使う（H-1）。
    #[cfg(test)]
    pub(crate) fn replace_entries(&mut self, entries: Vec<AppEntry>) {
        self.search_engine = SearchEngine::new(entries);
    }

    /// 事前構築した SearchEngine へ差し替える（**テスト専用**）。外した索引をその場で捨てるので、
    /// 製品の差し替えは外した索引を返す `complete_index_drain` を通す（[`RetiredIndex`]）。
    #[cfg(test)]
    pub(crate) fn apply_prebuilt_index(&mut self, index: PrebuiltIndex) {
        self.search_engine = index.0;
    }

    /// インデックスを stale とマークする（ビルドが必要＝要求された）。**走査は要求しない**——
    /// 走査が要るかは `index.bin` との照合で決まる（#1456）。走査の要求は [`Self::request_rescan`]。
    pub fn mark_index_stale(&mut self) {
        self.index_stale = true;
    }

    /// インデックスが stale か。`start_index_build` の finish 後再チェック（finish ウィンドウの取りこぼし回収）に使う。
    pub fn is_index_stale(&self) -> bool {
        self.index_stale
    }

    /// 走査を要求する。stale を立て、走査要求の世代を 1 つ進める。
    pub fn request_rescan(&mut self) {
        self.index_stale = true;
        self.rescan_requested += 1;
    }

    /// `index.bin` が、いまの索引と同じ走査の結果かを置く（索引を載せた直後に呼ぶ）。
    pub fn set_cache_in_sync(&mut self, in_sync: bool) {
        self.cache_in_sync = in_sync;
    }

    /// stale なら現在の `IndexInputs` スナップショットと、走査が要るかを返す（ロック外ビルドの基準）。
    /// stale でなければ None。
    pub fn begin_index_drain(&self) -> Option<IndexDrain> {
        if self.index_stale {
            Some(IndexDrain {
                inputs: IndexInputs::from_config(&self.config.read().unwrap()),
                must_scan: self.rescan_requested > self.rescan_done || !self.cache_in_sync,
                rescan_generation: self.rescan_requested,
            })
        } else {
            None
        }
    }

    /// ロック外で構築した index をスワップし、ビルド開始時スナップショット（`built_from`）と
    /// 現在 config の `IndexInputs` が一致するときだけ stale を落とす。ビルド中に config が
    /// 変わっていれば stale を残し、次の `begin_index_drain` で再ビルドさせる（lost-update を塞ぐ）。
    ///
    /// **swap と照合の原子性は外側の `Mutex<Engine>` が守る**（#1032）。この関数は `&mut self`
    /// を取り、唯一の書き手 `update_config` も `&mut self` を取るので、両者が交錯する並びは
    /// 構築できない。**config を `RwLock` に移してもこの性質は変わらない**——読みだけが錠の
    /// 外へ出ており、書きは外側の `Mutex` の内側に留めてある。
    ///
    /// 外した索引を返す。呼び出し側はロックを外してから drop する（[`RetiredIndex`]）。
    ///
    /// **新しい索引の履歴のビット列（#1664）はここで組まない**——全件の走査をロックの中へ足すことに
    /// なり、外した索引をロックの外へ出した設計と逆向きになる。差し替えの後の最初の検索の入口が組む。
    pub fn complete_index_drain(
        &mut self,
        index: PrebuiltIndex,
        drain: &IndexDrain,
        outcome: DrainOutcome,
    ) -> RetiredIndex {
        debug_assert!(
            !(drain.must_scan && outcome == DrainOutcome::Loaded),
            "走査が要る drain を、読み直しで済ませてはならない"
        );
        let retired = RetiredIndex {
            _engine: std::mem::replace(&mut self.search_engine, index.0),
        };
        if let DrainOutcome::Scanned { saved } = outcome {
            // 満たしたのは begin の時点までの要求である。begin の後に来た要求は、走査が
            // それより前のファイルシステムを見ているかもしれないので満たさない。drain は CAS で
            // 1 本しか走らず、世代は増える一方なので、代入で前の値を下回ることはない。
            self.rescan_done = drain.rescan_generation;
            self.cache_in_sync = saved;
        }
        // ビルド開始時スナップショットと現在の index 入力が一致し、走査の要求も満たしたときだけ
        // stale を落とす。ビルド中に config が変わっていれば（!=）、または走査の要求が残っていれば、
        // stale を残し、次の begin_index_drain で再ビルドさせる。
        if IndexInputs::from_config(&self.config.read().unwrap()) == drain.inputs
            && self.rescan_done >= self.rescan_requested
        {
            self.index_stale = false;
        }
        retired
    }

    /// 索引の件数。**`&[AppEntry]` を貸す `entries()` は無い**——索引は `target_path` を
    /// 圧縮して持ち、`AppEntry` の形では存在しない（`search/path_store.rs` の `//!`）。
    pub fn entry_count(&self) -> usize {
        self.search_engine.entry_count()
    }

    /// 索引 `i` の表示名。
    pub fn entry_name(&self, i: usize) -> &str {
        self.search_engine.entry_name(i)
    }

    /// 索引が `target_path` のバイト順に並んでいるか（**計測ハーネス専用の観測口**）。
    /// 契約と「製品はこれを読んで分岐しない」理由は `SearchEngine::sorted_by_path` の doc。
    #[doc(hidden)]
    pub fn sorted_by_path(&self) -> bool {
        self.search_engine.sorted_by_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::history::HistoryStore;
    use crate::indexer::AppEntry;

    fn make_entries(names: &[&str]) -> Vec<AppEntry> {
        names
            .iter()
            .map(|n| AppEntry {
                name: n.to_string(),
                target_path: format!("C:\\fake\\{}.lnk", n),
                is_folder: false,
            })
            .collect()
    }

    fn make_folder_entries(names: &[&str]) -> Vec<AppEntry> {
        names
            .iter()
            .map(|n| AppEntry {
                name: n.to_string(),
                target_path: format!("C:\\fake\\{}", n),
                is_folder: true,
            })
            .collect()
    }

    fn empty_history() -> HistoryStore {
        HistoryStore::empty()
    }

    /// `empty_history()` は名前どおり空でなければならない（#963）。
    ///
    /// **この検査は CI では常に緑で、開発機でだけ落ちる。** ランナーには
    /// `%APPDATA%\Snotra` が無いので `HistoryStore::load()` も空を返すためで、
    /// だからこそ食い違いを CI が構造的に検出できない。ここで固定する。
    #[test]
    fn empty_history_fixture_is_actually_empty() {
        assert!(
            empty_history().recent_launches(usize::MAX).is_empty(),
            "empty_history() が空でない — 実 history.bin を読んでいる"
        );
    }

    fn default_config() -> Config {
        Config::default()
    }

    #[test]
    fn new_creates_engine() {
        let engine = Engine::new(
            make_entries(&["Firefox"]),
            empty_history(),
            default_config(),
        );
        assert_eq!(engine.entry_count(), 1);
        assert_eq!(engine.entry_name(0), "Firefox");
    }

    #[test]
    fn search_returns_matching_results() {
        let mut engine = Engine::new(
            make_entries(&["Firefox", "Chrome", "Notepad"]),
            empty_history(),
            default_config(),
        );
        let results = engine.search("fire");
        assert!(!results.is_empty());
        assert_eq!(results[0].name, "Firefox");
    }

    #[test]
    fn search_empty_query_returns_empty() {
        let mut engine = Engine::new(
            make_entries(&["Firefox"]),
            empty_history(),
            default_config(),
        );
        let results = engine.search("");
        assert!(results.is_empty());
    }

    #[test]
    fn search_returns_up_to_result_limit_regardless_of_visible_rows() {
        let mut config = default_config();
        config.appearance.visible_rows = Some(2);
        // result_limit はデフォルト 200 → 4 件全部取得できる。
        // visible_rows はウィンドウ可視行数のみを制御する。
        let mut engine = Engine::new(
            make_entries(&["app1", "app2", "app3", "app4"]),
            empty_history(),
            config,
        );
        let results = engine.search("app");
        assert_eq!(results.len(), 4);
    }

    #[test]
    fn recent_history_empty_when_no_launches() {
        let engine = Engine::new(
            make_entries(&["Firefox"]),
            empty_history(),
            default_config(),
        );
        let results = engine.recent_history();
        assert!(results.is_empty());
    }

    #[test]
    fn record_launch_and_search_boost() {
        let mut engine = Engine::new(
            make_entries(&["Alpha", "Alpaca"]),
            empty_history(),
            default_config(),
        );
        // Record many launches for Alpaca to boost it
        for _ in 0..20 {
            engine.record_launch("C:\\fake\\Alpaca.lnk", "alp");
        }
        let results = engine.search("alp");
        assert!(!results.is_empty());
        // Alpaca should be boosted above Alpha due to history
        assert_eq!(results[0].name, "Alpaca");
    }

    #[test]
    fn record_folder_expansion_increments() {
        let mut engine = Engine::new(
            make_folder_entries(&["Projects"]),
            empty_history(),
            default_config(),
        );
        engine.record_folder_expansion("C:\\fake\\Projects");
        // No panic, and the engine still works
        let results = engine.search("proj");
        assert!(!results.is_empty());
    }

    #[test]
    fn config_returns_current_config() {
        let config = default_config();
        let engine = Engine::new(Vec::new(), empty_history(), config.clone());
        assert_eq!(engine.config().hotkey.key, config.hotkey.key);
    }

    #[test]
    fn update_config_changes_config() {
        let mut engine = Engine::new(Vec::new(), empty_history(), default_config());
        let mut new_config = default_config();
        new_config.appearance.visible_rows = Some(42);
        engine.update_config(new_config);
        assert_eq!(engine.config().appearance.visible_rows, Some(42));
    }

    #[test]
    fn replace_entries_updates_search() {
        let mut engine = Engine::new(make_entries(&["OldApp"]), empty_history(), default_config());
        assert_eq!(engine.entry_count(), 1);
        assert_eq!(engine.entry_name(0), "OldApp");

        engine.replace_entries(make_entries(&["NewApp1", "NewApp2"]));
        assert_eq!(engine.entry_count(), 2);
        assert_eq!(engine.entry_name(0), "NewApp1");
    }

    #[test]
    fn apply_prebuilt_index_rebuilds_kana_per_migemo() {
        // migemo 有効 config の Engine に migemo ON で構築した PrebuiltIndex をスワップ
        // → kana が eager 構築されローマ字検索がヒットする（必須条件 #1 の eager 経路）。
        let mut config = default_config();
        // migemo_min_chars は default_config() で既に 2。クエリ "dokyu" は min_chars 境界に触れない。
        config.search.migemo_enabled = true;
        let mut engine = Engine::new(Vec::new(), empty_history(), config);
        engine.apply_prebuilt_index(PrebuiltIndex::new(make_entries(&["ドキュメント"]), true));
        let results = engine.search("dokyu");
        assert!(
            results.iter().any(|r| r.name == "ドキュメント"),
            "migemo ON の PrebuiltIndex スワップ後、ローマ字検索がヒット: {:?}",
            results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn prebuilt_index_migemo_disabled_no_kana_match_no_panic() {
        // migemo 有効 config でも、migemo OFF で構築した PrebuiltIndex をスワップすると
        // kana 未構築のため panic せず、ローマ字検索はヒットしない（必須条件 #2 の空ガード）。
        let mut config = default_config();
        // migemo_min_chars は default_config() で既に 2。クエリ "dokyu" は min_chars 境界に触れない。
        config.search.migemo_enabled = true;
        let mut engine = Engine::new(Vec::new(), empty_history(), config);
        engine.apply_prebuilt_index(PrebuiltIndex::new(make_entries(&["ドキュメント"]), false));
        let results = engine.search("dokyu");
        assert!(
            results.is_empty(),
            "migemo OFF 構築の PrebuiltIndex では kana 検索がヒットしない（panic せず）: {:?}",
            results.iter().map(|r| r.name.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn replace_entries_search_uses_new_entries() {
        let mut engine = Engine::new(make_entries(&["OldApp"]), empty_history(), default_config());
        let results = engine.search("old");
        assert_eq!(results.len(), 1);

        engine.replace_entries(make_entries(&["NewApp"]));
        let results = engine.search("old");
        assert!(results.is_empty());
        let results = engine.search("new");
        assert_eq!(results.len(), 1);
    }

    // --- Phase 2: index_stale ledger / drain（issue #347 中核 + #348-A）---

    #[test]
    fn fresh_engine_is_not_index_stale() {
        // 構築直後は現在 config を反映済み＝stale でない。begin は None。
        let engine = Engine::new(make_entries(&["x"]), empty_history(), default_config());
        assert!(!engine.is_index_stale());
        assert!(engine.begin_index_drain().is_none());
    }

    #[test]
    fn mark_index_stale_makes_begin_return_current_inputs() {
        let mut config = default_config();
        config.search.migemo_enabled = true;
        config.search.show_hidden_system = true;
        let mut engine = Engine::new(make_entries(&["x"]), empty_history(), config);
        engine.mark_index_stale();
        assert!(engine.is_index_stale());
        let drain = engine
            .begin_index_drain()
            .expect("stale なら snapshot を返す");
        assert!(drain.inputs.migemo_enabled);
        assert!(drain.inputs.show_hidden_system);
    }

    fn rebuilt() -> PrebuiltIndex {
        PrebuiltIndex::new(make_entries(&["x"]), false)
    }

    /// 起動経路が `index.bin` と同期した索引を載せた後の engine（#1456）。
    fn synced_engine() -> Engine {
        let mut engine = Engine::new(make_entries(&["x"]), empty_history(), default_config());
        engine.set_cache_in_sync(true);
        engine
    }

    #[test]
    fn complete_index_drain_clears_stale_when_config_stable() {
        // ビルド中に config が変わらなければ、complete で stale が落ちる→ begin None。
        let mut engine = synced_engine();
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        let _ = engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Loaded);
        assert!(!engine.is_index_stale(), "config 安定→stale クリア");
        assert!(engine.begin_index_drain().is_none());
    }

    /// **外した索引は返す**（呼び出し側がロックの外で drop する・`RetiredIndex`）。新しい索引を
    /// 返す取り違えや、ロックの中で捨てて空を返す退行では、件数が外した索引と合わない。
    #[test]
    fn complete_index_drain_returns_the_index_it_replaced() {
        let mut engine = Engine::new(make_entries(&["a", "b"]), empty_history(), default_config());
        engine.set_cache_in_sync(true);
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        let retired = engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Loaded);
        assert_eq!(retired.entry_count(), 2, "外した索引ではない");
        assert_eq!(engine.entry_count(), 1, "新しい索引が載っていない");
    }

    // --- #1456: 走査の要否を ledger に載せる ---

    #[test]
    fn rebuild_request_does_not_require_a_scan_when_cache_is_in_sync() {
        let mut engine = synced_engine();
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        assert!(
            !drain.must_scan,
            "設定変更だけなら index.bin を読み直してよい"
        );
    }

    #[test]
    fn rescan_request_requires_a_scan_and_a_scan_satisfies_it() {
        let mut engine = synced_engine();
        engine.request_rescan();
        assert!(engine.is_index_stale());
        let drain = engine.begin_index_drain().expect("snapshot");
        assert!(drain.must_scan, "/s と初回構築は必ず走査する");
        let _ =
            engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Scanned { saved: true });
        assert!(!engine.is_index_stale(), "走査で満たした");
        assert!(engine.begin_index_drain().is_none());
    }

    #[test]
    fn rescan_requested_during_a_loaded_drain_survives_its_completion() {
        // 設定変更の drain（走査しない）の最中に /s が来た。
        let mut engine = synced_engine();
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        assert!(!drain.must_scan);
        engine.request_rescan();
        let _ = engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Loaded);
        assert!(engine.is_index_stale(), "/s を取りこぼさない");
        assert!(
            engine.begin_index_drain().expect("次の反復").must_scan,
            "次の反復が走査する"
        );
    }

    #[test]
    fn rescan_requested_during_a_scanning_drain_survives_its_completion() {
        // /s の drain が走査を始めた後に、もう一度 /s が来た（ファイルシステムは走査の後に変わりうる）。
        let mut engine = synced_engine();
        engine.request_rescan();
        let drain = engine.begin_index_drain().expect("snapshot");
        engine.request_rescan();
        let _ =
            engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Scanned { saved: true });
        assert!(
            engine.is_index_stale(),
            "begin の後の要求は、この走査では満たされない"
        );
        assert!(engine.begin_index_drain().expect("次の反復").must_scan);
    }

    #[test]
    fn rescan_request_survives_a_mark_without_rescan() {
        // finish 後の自己再 kick は `mark_index_stale` だけを呼ぶ。走査の要求を消してはならない。
        let mut engine = synced_engine();
        engine.request_rescan();
        engine.mark_index_stale();
        assert!(engine.begin_index_drain().expect("snapshot").must_scan);
    }

    #[test]
    fn out_of_sync_cache_requires_a_scan_until_a_scan_saves() {
        // 起動で index.bin と同期していない（first-run・保存失敗）なら、設定変更でも走査する。
        let mut engine = Engine::new(make_entries(&["x"]), empty_history(), default_config());
        engine.set_cache_in_sync(false);
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        assert!(
            drain.must_scan,
            "同期していない index.bin を読んではならない"
        );

        // 走査したが保存に失敗した → 同期していないまま。
        let _ =
            engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Scanned { saved: false });
        assert!(!engine.is_index_stale(), "要求そのものは満たした");
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        assert!(
            drain.must_scan,
            "保存に失敗した走査の後も、index.bin は読まない"
        );

        // 走査して保存できた → 同期した。
        let _ =
            engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Scanned { saved: true });
        engine.mark_index_stale();
        assert!(
            !engine.begin_index_drain().expect("snapshot").must_scan,
            "保存できた走査の後は読み直してよい"
        );
    }

    #[test]
    fn loaded_drain_keeps_the_cache_in_sync() {
        let mut engine = synced_engine();
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        let _ = engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Loaded);
        engine.mark_index_stale();
        assert!(
            !engine.begin_index_drain().expect("snapshot").must_scan,
            "読み直して建てた索引は index.bin と同じ走査の結果のまま"
        );
    }

    #[test]
    fn complete_index_drain_keeps_stale_when_config_changed_during_build() {
        // lost-update の核（#348-A「前」）: ビルド開始時スナップショットと現在 config が異なれば
        // complete は stale を残し、次の begin が再び snapshot を返す（取りこぼさない）。
        let mut engine = synced_engine();
        engine.mark_index_stale();
        let drain = engine.begin_index_drain().expect("snapshot");
        // ビルド中の config 変更を模倣（index 入力キーを 1 つ反転）
        let mut changed = engine.config().clone();
        changed.search.show_hidden_system = !changed.search.show_hidden_system;
        engine.update_config(changed);
        // 古いスナップショットで complete
        let _ = engine.complete_index_drain(rebuilt(), &drain, DrainOutcome::Loaded);
        assert!(
            engine.is_index_stale(),
            "ビルド中に config が変わったら stale を残す（lost-update 回避）"
        );
        assert!(
            engine.begin_index_drain().is_some(),
            "再ビルドのため begin が再び snapshot を返す"
        );
    }

    #[test]
    fn index_inputs_differ_on_each_index_key() {
        let base = default_config();
        let b = IndexInputs::from_config(&base);

        let mut c = base.clone();
        c.search.show_hidden_system = !base.search.show_hidden_system;
        assert_ne!(b, IndexInputs::from_config(&c), "show_hidden_system");

        let mut c = base.clone();
        c.search.include_path_env = !base.search.include_path_env;
        assert_ne!(b, IndexInputs::from_config(&c), "include_path_env");

        let mut c = base.clone();
        c.search.migemo_enabled = !base.search.migemo_enabled;
        assert_ne!(b, IndexInputs::from_config(&c), "migemo_enabled");

        let mut c = base.clone();
        c.paths.scan.push(crate::config::ScanPath {
            path: "C:\\new".into(),
            extensions: vec![".exe".into()],
            include_folders: false,
        });
        assert_ne!(b, IndexInputs::from_config(&c), "scan");

        let mut c = base.clone();
        c.paths
            .exclude
            .push(crate::config::ExcludeRule::Name(".git".into()));
        assert_ne!(b, IndexInputs::from_config(&c), "exclude");
    }

    /// 走査と `index.bin` の照合へ渡す組が、設定の除外をそのまま運ぶ（渡し忘れると黙って除外の無い
    /// 走査とハッシュになる）。設定から組む 2 つの入口を両方見る。
    #[test]
    fn scan_targets_built_from_config_carry_the_exclusions() {
        let mut c = default_config();
        c.paths.exclude = vec![
            crate::config::ExcludeRule::Name(".git".into()),
            crate::config::ExcludeRule::Path("%TEMP%".into()),
        ]
        .into();
        c.search.show_hidden_system = !c.search.show_hidden_system;

        let inputs = IndexInputs::from_config(&c);
        for (what, target) in [
            ("IndexInputs::scan_target", inputs.scan_target()),
            ("ScanTarget::from_config", ScanTarget::from_config(&c)),
        ] {
            assert_eq!(target.exclude, c.paths.exclude.as_slice(), "{what}");
            assert_eq!(target.scan, c.paths.scan.as_slice(), "{what}");
            assert_eq!(
                target.show_hidden_system, c.search.show_hidden_system,
                "{what}"
            );
        }
    }

    #[test]
    fn index_inputs_equal_when_unrelated_key_changes() {
        // index 入力でないキー（visible_rows）の変更は IndexInputs を変えない＝再構築不要。
        let base = default_config();
        let mut c = base.clone();
        c.appearance.visible_rows = Some(base.appearance.effective_visible_rows() + 10);
        assert_eq!(
            IndexInputs::from_config(&base),
            IndexInputs::from_config(&c)
        );
    }

    /// **`show_icons` は索引を変えないので index 入力ではない**（#996 follow-up）。
    ///
    /// **この 1 本が守るのは「アイコン表示の切替で 313,028 件の全再構築が走らない」ことである。**
    /// 戻すと壊れ方が静かである——検索結果もアイコン表示も正しいまま、チェックボックスを
    /// 触るたびに全走査と `index.bin` の書き直しが走る。しかも `false → true` の向きでは
    /// **払って効果が 0** になる（破棄は `true → false` でしか仕事をしない）。
    #[test]
    fn index_inputs_ignore_show_icons_in_both_directions() {
        for start in [false, true] {
            let mut base = default_config();
            base.appearance.show_icons = start;
            let mut c = base.clone();
            c.appearance.show_icons = !start;
            assert_eq!(
                IndexInputs::from_config(&base),
                IndexInputs::from_config(&c),
                "show_icons {start} → {} は索引を変えない（アイコンの破棄は config_watcher の\
                 エッジ検出が担う）",
                !start
            );
        }
    }
}
