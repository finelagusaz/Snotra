//! 索引の材料を組のまま運ぶ器（[`IndexMaterial`]）と、スキャン・`index.bin` 入出力・PATH 走査を
//! 責務ごとに分けた子モジュールの索引。
//!
//! ツリーと派生データを 1 つの型へ束ねるのはこのファイルの責務である——**両者の長さが揃うこと**
//! を、消費側の規約ではなく型で持つ（組を作るのは導出だけで、`index.bin` から派生の列を読んだ組は
//! 作らない）。索引を建てる側は `crate::search` にあり、そちらは組を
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
pub use columns::{CachedMasks, LowerFileName};
pub(crate) use columns::{derive_columns, derive_entry_collapsed};
pub(crate) use keys::normalize_file_name_key_into;
pub use keys::{normalize_entry_key, normalize_entry_key_into};
pub(crate) use path_env::reject_path_candidates_over;
pub use path_env::{PathCandidates, enumerate_path_env};
pub use scan::scan_all;
pub(crate) use scan::{is_hidden_or_system, sort_entries_canonical};

#[cfg(test)]
mod test_support;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub name: String,
    pub target_path: String,
    pub is_folder: bool,
}

/// 索引の材料。**形は 2 つある**（#1563）。
///
/// - ツリー: 派生データを持たない。組み立て（`SearchEngine::from_material`）がツリーから導く。
///   空の材料・保存先の無い走査・旧版の `index.bin` を読んだとき（`indexer/cache.rs` の `LegacyRead`）が作る
/// - 列ファイルを解析して全件を検証した索引（`index.bin` の列ファイルをメモリマップしたもの）。PATH エントリは
///   組み立てまで持ち越し、`SearchEngine::from_material` が末尾へ足す
///
/// **ツリーに派生データを添えた形は無い。** 製品は導出した派生データを列ファイルの形で返すので、その形は
/// 製品から届かなかった（#1567 の後で外した）。
pub struct IndexMaterial {
    inner: Material,
}

/// [`IndexMaterial`] の中身。**ほどくのは索引を組む側だけである**（`SearchEngine::from_material`）。
// 1 回のロードに 1 つしか作らない値ゆえ、variant の大きさの差は問題にならない。
#[allow(clippy::large_enum_variant)]
pub(crate) enum Material {
    Tree {
        tree: IndexTree,
    },
    /// 列ファイルを解析した索引と、組み立てで末尾へ足す PATH エントリ。
    Prepared {
        engine: Box<crate::search::SearchEngine>,
        path_entries: Vec<AppEntry>,
    },
}

impl IndexMaterial {
    /// 派生データを持たない材料。
    pub fn from_tree(tree: IndexTree) -> Self {
        Self {
            inner: Material::Tree { tree },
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

    /// PATH スキャンが見つけたエントリをマージする。
    ///
    /// 起動経路（`src-tauri` の `main`）と背景の再構築（同 `drain_index`）が同じここを通る。
    ///
    /// **スキャンは呼び出し側に残してある。** 実 PATH 環境変数を読む [`Self::scan_path_env`] を内側へ入れると、この操作が決定的なユニットテストに乗らない。スキャンの呼び忘れは `entries` が手元に無いという形で目に見えるので、閉じる価値があるのはマージの側だけである。
    ///
    /// **列ファイルを解析した索引では、ここで足さずに組み立てまで持ち越す**——kana の要否（migemo）は
    /// 組み立ての入力であり、ここでは分からない。足すのは `SearchEngine::from_material` である。
    pub fn extend_with_path_entries(&mut self, entries: Vec<AppEntry>) {
        match &mut self.inner {
            Material::Tree { tree } => tree.extend_with_roots(entries),
            Material::Prepared { path_entries, .. } => path_entries.extend(entries),
        }
    }

    /// 既存の索引に無い PATH 上の実行ファイルを列挙する（[`enumerate_path_env`] →
    /// [`Self::reject_path_candidates`]）。
    pub fn scan_path_env(&self, show_hidden_system: bool) -> Vec<AppEntry> {
        self.reject_path_candidates(enumerate_path_env(show_hidden_system))
    }

    /// PATH の列挙（[`enumerate_path_env`]）から、この材料に在るものを落とす。起動の経路は、列挙を
    /// 索引のロードと並行させるので、列挙と照合を分けて呼ぶ（#1563）。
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

    /// 列ファイルを解析した索引の形か（テストと計測が形を確かめるため）。
    #[doc(hidden)]
    pub fn is_prepared(&self) -> bool {
        matches!(self.inner, Material::Prepared { .. })
    }

    /// 索引を建てる側だけがほどく。**crate 外へ出さない**——ほどいた値を持ち回せるようになると、この型の存在理由が消える。
    pub(crate) fn into_inner(self) -> Material {
        self.inner
    }

    /// ツリーの形をほどく（テストが中身を確かめるため）。列ファイルの形なら panic。
    #[cfg(test)]
    pub(crate) fn into_tree(self) -> IndexTree {
        match self.inner {
            Material::Tree { tree } => tree,
            Material::Prepared { .. } => panic!("列ファイルを解析した材料はツリーを持たない"),
        }
    }
}
