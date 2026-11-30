//! 索引の材料を組のまま運ぶ器（[`IndexMaterial`]）と、スキャン・`index.bin` 入出力・PATH 走査を
//! 責務ごとに分けた子モジュールの索引。
//!
//! ツリーと派生データを 1 つの型へ束ねるのはこのファイルの責務である——**両者の長さが揃うこと**
//! を、消費側の規約ではなく型で持つ（`index.bin` から来た組は `IndexMaterial::from_untrusted`
//! が検証し、揃わなければ全走査へ落とす）。索引を建てる側は `crate::search` にあり、そちらは組を
//! ほどかずに受け取る（理由は [`IndexMaterial`] の doc）。
//!
//! **crate の外から見える名前はここの re-export が決める。** 子モジュールは private ゆえ、
//! `snotra_core::indexer::X` という呼び出しの形はこのファイルを通って保たれる。子モジュールの
//! 責務はそれぞれの `//!` が正本であり、ここでは数え上げない（下の `mod` 宣言が一覧である）。

use serde::{Deserialize, Serialize};

use crate::index_tree::IndexTree;

mod cache;
pub(crate) mod colfile;
mod columns;
mod keys;
mod path_env;
mod scan;

pub(crate) use cache::INDEX_MAGIC;
pub use cache::{
    CacheByteBreakdown, CacheByteRow, CachedEntriesMiss, INDEX_CACHE_VERSION, LoadOrScanResult,
    LoadOrScanStats, RebuildStats, cache_byte_breakdown_in, index_built_at_in,
    load_cache_with_stats, load_cached_entries, load_cached_material, load_or_scan_with_stats,
    rebuild_and_save, scan_identity_hash,
};
pub use columns::{CachedLower, CachedMasks, LowerFileName};
pub(crate) use columns::{derive_columns, derive_entry_collapsed, extend_cached_masks};
pub(crate) use keys::normalize_file_name_key_into;
pub use keys::{normalize_entry_key, normalize_entry_key_into};
pub(crate) use path_env::reject_path_candidates_over;
pub use path_env::{PathCandidates, enumerate_path_env, scan_path_env};
pub use scan::scan_all;
pub(crate) use scan::{is_hidden_or_system, sort_entries_canonical};

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub name: String,
    pub target_path: String,
    pub is_folder: bool,
}

/// 索引の材料。**ツリーと、そのツリーに対して導出した派生データを組のまま運ぶ。**
///
/// **ほどいて 2 つの値として持ち回してはならない。** 束ねる理由は [`CachedMasks`] が 4 本を束ねるのと同じ（`SearchEngine::new_with_cached_masks` の doc「境界を跨ぐ手前でほどかない」）で、こちらが消すのは「**ツリーを伸ばしたのにマスクへ追記し忘れる**」誤りである。フィールドが private ゆえツリーだけを伸ばす経路は書けない——その誤りは `SearchEngine` の長さ検証が `debug_assert` ゆえ **release で沈黙し**、再構築を終えた後の初回検索で並列 Vec の添字外 panic として出る（`panic = "abort"` ゆえプロセスごと終了）。
///
/// **`Option` を消費側へ配らない。** かつては呼び出し点が `match` で `Some` / `None` を捌き、同じ分岐が `PrebuiltIndex` / `Engine` / `SearchEngine` の **3 層 5 か所**へ写っていた。`PrebuiltIndex::from_parts` を足すだけの案は**そのうち 1 か所しか直せない**（根は最下層の 2 コンストラクタで、上の 2 層はその写しだから）ので採らなかった。
///
/// **ディスクから来た組は `from_untrusted` を通す**（列長を検証する）。構成上正しいのは `derive_columns` の出力だけである。
///
/// **形は 2 つある**（#1563）。ツリーとマスクの組（走査した直後・旧版を読んだとき）と、列ファイルを
/// 解析して全件を検証した索引（`index.bin` v11 をメモリマップしたもの）である。後者は PATH エントリを
/// 組み立てまで持ち、`SearchEngine::from_material` が末尾へ足す。
pub struct IndexMaterial {
    inner: Material,
}

/// [`IndexMaterial`] の中身。**ほどくのは索引を組む側だけである**（`SearchEngine::from_material` と、v10 を昇格させる `indexer/cache.rs` の `load_cache_in_with`）。
// 1 回のロードに 1 つしか作らない値ゆえ、variant の大きさの差は問題にならない。
#[allow(clippy::large_enum_variant)]
pub(crate) enum Material {
    Tree {
        tree: IndexTree,
        masks: Option<CachedMasks>,
    },
    /// 列ファイルを解析した索引と、組み立てで末尾へ足す PATH エントリ。
    Prepared {
        engine: Box<crate::search::SearchEngine>,
        path_entries: Vec<AppEntry>,
    },
}

impl IndexMaterial {
    /// 派生データを持たない材料（初回起動と、保存側がマスクを返さなかったとき）。
    pub fn from_tree(tree: IndexTree) -> Self {
        Self {
            inner: Material::Tree { tree, masks: None },
        }
    }

    /// 導出した直後の組。**長さを検証しない**——[`derive_columns`] が 1 周で 4 本を埋めるので構成上一致する。
    pub(crate) fn derived(tree: IndexTree, masks: CachedMasks) -> Self {
        Self {
            inner: Material::Tree {
                tree,
                masks: Some(masks),
            },
        }
    }

    /// 列ファイルを解析して全件を検証した索引（`colfile::parse` を通ったもの）。
    pub(crate) fn prepared(engine: crate::search::SearchEngine) -> Self {
        Self {
            inner: Material::Prepared {
                engine: Box::new(engine),
                path_entries: Vec::new(),
            },
        }
    }

    /// **ディスクから読んだ組を検証してから受け取る。** 列長がツリーと揃わなければ `None` を返し、呼び出し側は全走査へ落ちる。
    ///
    /// **見るのは列の長さだけである。** マスクの中身が正しいかは検証できない（正しさの定義が「そのツリーから導出した値と一致する」であり、それを確かめるには導出し直すことになる——検証のために削減を捨てる形になる）。検証をここに置くのは、`load_cache_in` が [`IndexTree::from_parts`] で**ツリーの整合しか**見ていなかったためである——切り詰められた `index.bin` は「ツリーより短いマスク」として起動経路へ入り、`SearchEngine` の長さ検証は `debug_assert` ゆえ release で消えて初回検索の添字外 panic になっていた。**版が読めたことは中身が健全であることを意味しない**（`from_parts` の doc と同じ理屈）。
    pub(crate) fn from_untrusted(tree: IndexTree, masks: CachedMasks) -> Option<Self> {
        let n = tree.len();
        if masks.char_masks.len() != n || masks.file_name_char_masks.len() != n {
            return None;
        }
        let lower_ok = match &masks.lower {
            None => true,
            Some(CachedLower::Collapsed {
                lower_names,
                lower_file_names,
            }) => lower_names.len() == n && lower_file_names.len() == n,
            Some(CachedLower::Raw {
                lower_names,
                lower_file_names,
            }) => lower_names.len() == n && lower_file_names.len() == n,
        };
        lower_ok.then_some(Self::derived(tree, masks))
    }

    /// PATH スキャンが見つけたエントリをマージする。**マスクへの追記とツリーへの追加を対で行う唯一の場所である。**
    ///
    /// 起動経路（`src-tauri` の `main`）と背景の再構築（同 `drain_index`）が同じここを通る。片方だけ書く形は**この型の外からは書けない**——それがフィールドを private にしてある理由である。検知器は `search/tests/build.rs` の `path_merge_after_cache_miss_agrees_with_deriving_over_the_extended_tree` と `path_merge_extends_the_tree_even_without_derived_data`（**どちらも変異を注入して落ちることを実測してある**）。
    ///
    /// **スキャンは呼び出し側に残してある。** 実 PATH 環境変数を読む [`scan_path_env`] を内側へ入れると、この操作が決定的なユニットテストに乗らない。スキャンの呼び忘れは `entries` が手元に無いという形で目に見えるので、閉じる価値があるのはマージの側だけである。
    ///
    /// **列ファイルを解析した索引では、ここで足さずに組み立てまで持つ**——kana の要否（migemo）は
    /// 組み立ての入力であり、ここでは分からない。足すのは `SearchEngine::from_material` である。
    pub fn extend_with_path_entries(&mut self, entries: Vec<AppEntry>) {
        match &mut self.inner {
            Material::Tree { tree, masks } => {
                // **追記が先に来るのは所有権の帰結であって規約ではない。** `extend_with_roots` は `entries` を move で取るため、逆順に書くと clone が要る——順序の取り違えは「うっかり」では書けない。ゆえにこの順序に検知器を置いていない。
                if let Some(masks) = masks.as_mut() {
                    extend_cached_masks(masks, &entries);
                }
                tree.extend_with_roots(entries);
            }
            Material::Prepared { path_entries, .. } => path_entries.extend(entries),
        }
    }

    /// 既存の索引に無い PATH 上の実行ファイルを列挙する（[`enumerate_path_env`] →
    /// [`Self::reject_path_candidates`]）。
    pub fn scan_path_env(&self, show_hidden_system: bool) -> Vec<AppEntry> {
        self.reject_path_candidates(enumerate_path_env(show_hidden_system))
    }

    /// PATH の列挙（[`enumerate_path_env`]）から、この材料に在るものを落とす。列挙を索引のロードと
    /// 並行させる起動の経路が、列挙と照合を分けて呼ぶ（#1563）。
    pub fn reject_path_candidates(&self, candidates: PathCandidates) -> Vec<AppEntry> {
        match &self.inner {
            Material::Tree { tree, .. } => reject_path_candidates_over(candidates, tree),
            Material::Prepared { engine, .. } => engine.reject_path_candidates(candidates),
        }
    }

    /// エントリの数（PATH エントリを含む）。
    pub fn len(&self) -> usize {
        match &self.inner {
            Material::Tree { tree, .. } => tree.len(),
            Material::Prepared {
                engine,
                path_entries,
            } => engine.len() + path_entries.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 全エントリを `AppEntry` へ戻す（実データを corpus として読む入口・[`load_cached_entries`]）。
    pub(crate) fn materialize(&self) -> Vec<AppEntry> {
        match &self.inner {
            Material::Tree { tree, .. } => tree.materialize(),
            Material::Prepared {
                engine,
                path_entries,
            } => {
                let mut out = engine.materialize();
                out.extend(path_entries.iter().cloned());
                out
            }
        }
    }

    /// ツリーとマスクの組の形なら、そのツリー（テストと計測が形を確かめるため）。
    #[doc(hidden)]
    pub fn tree(&self) -> Option<&IndexTree> {
        match &self.inner {
            Material::Tree { tree, .. } => Some(tree),
            Material::Prepared { .. } => None,
        }
    }

    /// 列ファイルを解析した索引の形か（テストと計測が形を確かめるため）。
    #[doc(hidden)]
    pub fn is_prepared(&self) -> bool {
        matches!(self.inner, Material::Prepared { .. })
    }

    /// 索引を建てる側だけがほどく。**crate 外へ出さない**——ほどいた値を持ち回せるようになると、この型の存在理由が消える。
    pub(crate) fn into_inner(self) -> Material {
        self.inner
    }

    /// ツリーとマスクの組の形をほどく（テストが組の中身を確かめるため）。列ファイルの形なら panic。
    #[cfg(test)]
    pub(crate) fn into_parts(self) -> (IndexTree, Option<CachedMasks>) {
        match self.inner {
            Material::Tree { tree, masks } => (tree, masks),
            Material::Prepared { .. } => panic!("列ファイルを解析した材料はツリーを持たない"),
        }
    }

    /// 派生データを持っているか。**検知器と計測ハーネスのためだけに在る**（`SearchEngine::footprint_rows` と同じ `#[doc(hidden)] pub` の扱い）。
    ///
    /// **製品コードはこれを読んで分岐してはならない。** 建て方の分岐は `SearchEngine::from_material` の 1 か所に閉じており、そこへ戻すために `Option` を外へ出していない。ここが要るのは 2 つの理由による: (1) `extend_with_path_entries` が**マスクを取り落とさない**ことを検知器が名指しで測れるようにする——落とすと `from_material` が黙ってツリーからの導出へ切り替わり、A/B 一致は**成立したまま**削減だけが消える（挙動テストでは検出されない類の退行）。(2) `tests/memory_footprint.rs` が「どちらの分岐を測ったか」を出力に添える——添えないとその数字は読めない。
    #[doc(hidden)]
    pub fn has_masks(&self) -> bool {
        match &self.inner {
            Material::Tree { masks, .. } => masks.is_some(),
            // 列ファイルはマスクを必ず持つ。
            Material::Prepared { .. } => true,
        }
    }
}
