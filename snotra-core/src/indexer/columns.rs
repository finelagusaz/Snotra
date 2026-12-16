//! 索引の派生データ——文字ビットマスク 2 本と、小文字化した派生文字列 2 本の列——の型と導出。
//!
//! 1 件ぶんの導出（[`derive_entry_collapsed`]）を、記録側（[`derive_columns`]）と、旧版の列ファイルからの
//! 導き直し（[`rederive_derived_columns`]・#1640）と、列ファイルを解析した索引への PATH エントリの追記
//! （`SearchEngine::extend_with_path_entries`）が共に通る。同じ経路で潰しの
//! 判定（`crate::query::measure_derived_sharing`）を通ることが、ディスクとメモリで潰れ方が一致する根拠である
//! （正本は [`CachedMasks`] の doc）。

use serde::{Deserialize, Serialize};

use crate::columns::SegVec;
use crate::index_tree::{IndexTree, raw_path_into};
use crate::query::{
    file_char_mask, lower_file_name, measure_derived_sharing, name_char_mask, normalize_for_match,
};
use crate::str_arena::{LowerFileColumn, LowerFileSlot, LowerNameColumn};

use super::AppEntry;
use super::colfile::EngineColumns;
use crate::search::names_have_path_sep;

#[cfg(test)]
mod tests;

/// 事前計算済みの派生データ。SearchEngine の構築時に渡すことで起動時の計算をスキップする。
///
/// [`DerivedColumns::into_cached_masks`] が、[`derive_columns`] がこの場で導いた列を畳んで作る。
/// ディスクから読んだ派生の列は運ばない（旧版の派生の列は今と違う照合の規則で書かれている・
/// `indexer/cache.rs` の `LegacyRead` の doc）。ゆえに 4 本は常に揃っていて、派生文字列は常に
/// `query::measure_derived_sharing` で潰してある（`assemble` は測り直さない）。
///
/// `normalized_keys` は持たない——`target_path` からの導出へ移して索引・オンディスクの
/// 双方から外した（`PERFORMANCE.md`「パスクエリ全走査のコスト — `normalized_keys` を保持するか導出するか」）。
/// `PartialEq` は**テストのときだけ**持つ。「返した組と `index.bin` へ書いた組が同一である」
/// を 1 行で言うためであり、製品はこの型を比べない。
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq))]
pub struct CachedMasks {
    pub char_masks: Vec<u64>,
    pub file_name_char_masks: Vec<u64>,
    /// 潰し済みの照合用の名前。`None` = `entries[i].name` と同一。`SearchEngine` は Wave 1 を飛ばす。
    pub lower_names: LowerNameColumn,
    pub lower_file_names: LowerFileColumn,
}

/// `lower_file_names` のオンディスク表現（v6）。
///
/// **`Option<String>` では足りない。** `None` には「file name 成分が無い」という先客がおり、
/// そこへ「`lower_names[i]` と同一」を重ねると 2 つの意味が同じ表現に乗る。メモリ側は
/// `CompactEntry::file_name_is_lower_name`（構造体の空きパディング）で解いたが、**ディスクに
/// 空きパディングは無い**——フラグを別の `Vec<bool>` で持つと 0.30 MiB 余分にかかり、しかも
/// 2 本の Vec の対応がずれても型は何も言わない。3 状態を 1 つの enum に閉じると、
/// postcard のタグ 1 バイトだけで済み**意味も型に載る**（実測 1.11 MiB 対 1.41 MiB）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LowerFileName {
    /// file name 成分が無い（`query::lower_file_name` が `None` を返した）。
    Absent,
    /// 解決後の `lower_name` とバイト一致する。
    SameAsLowerName,
    /// 独自の文字列。
    Text(String),
}

impl LowerFileName {
    /// 列（[`LowerFileColumn`]）へ積むための借用の形。
    ///
    /// **この対応が 1 対 1 であることが、線上表現が変わっていないことの前提である**
    /// ——3 状態のどれかを別の状態へ写すと、`entry_view` の読み替えが静かにずれる。
    pub(crate) fn as_slot(&self) -> LowerFileSlot<'_> {
        match self {
            Self::Absent => LowerFileSlot::Absent,
            Self::SameAsLowerName => LowerFileSlot::SameAsLowerName,
            Self::Text(s) => LowerFileSlot::Text(s),
        }
    }
}

/// ツリーと派生 4 本を導出しただけの中間の姿。**I/O もロック契約も持たない。**
///
/// 分けてあるのは、`index.bin` を書く関数と「潰しの導出」を突き合わせたい検知器が別物だから
/// である——書き込みごと公開すると、検知器がファイルシステムと、型に無いロック契約
/// （→「index.bin 書き込みの排他」）を巻き込む。
///
/// **タプルにしてはならない。** `Vec<u64>` が 2 本隣接するので、名前の無い並びでは取り違えて
/// も型検査を通る（同じ理由で [`CachedMasks`] は組のまま渡す）。
pub(crate) struct DerivedColumns {
    pub(crate) tree: IndexTree,
    pub(crate) char_masks: Vec<u64>,
    pub(crate) file_name_char_masks: Vec<u64>,
    pub(crate) lower_names: LowerNameColumn,
    pub(crate) lower_file_names: LowerFileColumn,
}

impl DerivedColumns {
    /// 列を [`CachedMasks`] へ畳む。列は `collapse_lower_pair`（= `measure_derived_sharing`）を
    /// 通してあり、`assemble` はこれを測り直さない。
    pub(crate) fn into_cached_masks(self) -> (IndexTree, CachedMasks) {
        let masks = CachedMasks {
            char_masks: self.char_masks,
            file_name_char_masks: self.file_name_char_masks,
            lower_names: self.lower_names,
            lower_file_names: self.lower_file_names,
        };
        (self.tree, masks)
    }
}

/// エントリからツリーと派生 4 本を導出する。**I/O を持たない。**
pub(crate) fn derive_columns(entries: Vec<AppEntry>) -> DerivedColumns {
    // マスクをここで計算するのは、受け取った側が再計算せずに索引の表現へそのまま使うためである（受け取る経路をここで数えない）。
    //
    // **per-entry の導出そのものは [`derive_entry_collapsed`] が持つ。** PATH の追記
    // （`SearchEngine::extend_with_path_entries`）と同じ関数を通ることだけが、ディスクとメモリで潰れ方と
    // マスクが一致する根拠である。ここに列ごとの別実装を書き起こしてはならない。4 本への積み方は
    // [`DerivedColumnsBuilder`] が持つ。
    let mut derived = DerivedColumnsBuilder::with_capacity(entries.len());
    for entry in &entries {
        derived.push(entry);
    }

    // **ツリーを建てるのは派生文字列を導出し終えた後である。** 建てる段が `target_path` を
    // 吸い上げるので、順序を入れ替えると `lower_file_name(&e.target_path)` の材料が消える。
    let tree = IndexTree::build(entries);

    let DerivedColumnsBuilder {
        char_masks,
        file_name_char_masks,
        lower_names,
        lower_file_names,
    } = derived;
    DerivedColumns {
        tree,
        char_masks,
        file_name_char_masks,
        lower_names,
        lower_file_names,
    }
}

/// 派生 4 本を、エントリ 1 件ずつ [`derive_entry_collapsed`] を通して積む。
///
/// 記録側（[`derive_columns`]）と、旧版の列ファイルからの導き直し（[`rederive_derived_columns`]）が
/// 共に使う。4 本への積み方をここ 1 つに置き、写しを作らない。
///
/// **4 本を 1 周で埋める。** 列ごとの `collect` に分けると、潰す前の `Vec<String>` /
/// `Vec<Option<String>>` の spine が潰した後の spine と重なって生きる区間ができる。
/// **派生文字列 2 本はアリーナ（`crate::str_arena`）へ直に積む。** `derive_entry_collapsed`
/// が返す `String` はここで写して落ちるので、記録側に per-entry の spine は残らない
/// （`String` そのものの一時確保は残る——それを消すのは別反復である）。
struct DerivedColumnsBuilder {
    char_masks: Vec<u64>,
    file_name_char_masks: Vec<u64>,
    lower_names: LowerNameColumn,
    lower_file_names: LowerFileColumn,
}

impl DerivedColumnsBuilder {
    fn with_capacity(n: usize) -> Self {
        Self {
            char_masks: Vec::with_capacity(n),
            file_name_char_masks: Vec::with_capacity(n),
            lower_names: LowerNameColumn::with_capacity(n),
            lower_file_names: LowerFileColumn::with_capacity(n),
        }
    }

    /// 1 件ぶんを積む。**返り値は照合用のファイル名が照合用の名前と同一か**
    /// （[`LowerFileName::SameAsLowerName`]）——索引はそれを `CompactEntry` の bit1 で持つ
    /// （`search/build.rs` の `assemble` の `Collapsed` 分岐）。
    fn push(&mut self, entry: &AppEntry) -> bool {
        let (char_mask, file_mask, lower_name, lower_file) = derive_entry_collapsed(entry);
        self.char_masks.push(char_mask);
        self.file_name_char_masks.push(file_mask);
        self.lower_names.push(lower_name.as_deref());
        self.lower_file_names.push(lower_file.as_slot());
        matches!(lower_file, LowerFileName::SameAsLowerName)
    }
}

/// 旧版の列ファイルを解析した列から、派生の列を今の規則で 1 件ずつ導き直す（#1640）。
///
/// 導き直すのは、照合用の名前 2 本・マスク 2 本・`entries` の bit1
/// （`CompactEntry::file_name_is_lower_name`）・`any_name_has_path_sep` である。kana は捨てる
/// （`None`）。建て直すのは呼び出し側（`SearchEngine::set_kana`）である。ツリー・表示名・表・
/// 整列済みの範囲はそのまま使う（ツリーと名前の線上表現が現行版と同じ版だけがここへ来る・
/// `indexer/cache.rs` の `rederive_plan`）。
///
/// **全件の [`AppEntry`] を同時に持たない。** 1 件ずつ [`raw_path_into`] でフルパスを組み、
/// 一時の [`AppEntry`] を [`derive_entry_collapsed`] へ渡す（確保は使い回す）。全件を実体化して
/// から導く形は、全エントリの複製をロード直後に戻す（`snotra-core/CLAUDE.md`「indexer.rs の索引
/// 更新の契機」）。ツリー専用の導出も書き起こさない（`search/build.rs` の `wave1_from_tree` の doc）。
///
/// **`entries` は所有の列へ写す。** bit1 は本体（ファイルのマップ）に載っているので、その場では
/// 書き換えられない。旧い規則で立った bit1 を落とす向きもあるので、全件を立て直す。
/// `any_name_has_path_sep` は導き直した列から測り直す（`parse` が旧い列を測った真を持ち越さない）。
pub(super) fn rederive_derived_columns(cols: EngineColumns) -> EngineColumns {
    let n = cols.entries.len();
    let mut derived = DerivedColumnsBuilder::with_capacity(n);
    let mut entries = Vec::with_capacity(n);
    // 表示名とフルパスの確保は使い回す（1 件ごとに確保し直さない）。
    let mut entry = AppEntry {
        name: String::new(),
        target_path: String::new(),
        is_folder: false,
    };
    for i in 0..n {
        raw_path_into(&cols, &mut entry.target_path, i);
        entry.name.clear();
        entry.name.push_str(cols.names.get(i));
        let compact = cols.entries[i];
        entry.is_folder = compact.is_folder();
        let same = derived.push(&entry);
        entries.push(compact.with_file_name_is_lower_name(same));
    }
    let DerivedColumnsBuilder {
        char_masks,
        file_name_char_masks,
        lower_names,
        lower_file_names,
    } = derived;
    // **`..` を書かない。** 派生の列を足すと、ここで導き直すかを決めるまでコンパイルが通らない——
    // 書き忘れた列は旧い意味のまま現行版として書き戻される。
    let EngineColumns {
        entries: _,
        names,
        table,
        sorted_prefix_len,
        lower_names: _,
        lower_file_names: _,
        char_masks: _,
        file_name_char_masks: _,
        kana: _,
        any_name_has_path_sep: _,
    } = cols;
    let any_name_has_path_sep =
        names_have_path_sep(names.blobs(), &lower_names, &lower_file_names, ["", ""]);
    EngineColumns {
        entries: SegVec::from_vec(entries),
        names,
        table,
        sorted_prefix_len,
        lower_names,
        lower_file_names,
        char_masks: SegVec::from_vec(char_masks),
        file_name_char_masks: SegVec::from_vec(file_name_char_masks),
        kana: None,
        any_name_has_path_sep,
    }
}

/// エントリ 1 件の派生（**潰す前**）。マスク 2 本と、潰す前の派生文字列 1 組を返す。
///
/// **マスクは潰す前の完全な文字列から導出する。** 潰した後に取ると
/// `file_char_mask(None) == 0` になり、pre-filter が false negative を出す
/// （`search/build.rs` の `compute_wave2` と同じ不変条件——あちらは「ビットマスクより後に
/// 潰す」という順序で守っており、ここでは「潰す前に導出する」という順序で守る）。
///
/// 呼ぶのは [`derive_entry_collapsed`] だけである（潰す前の値を外へ出さない）。
fn derive_entry_lowers(entry: &AppEntry) -> (u64, u64, String, Option<String>) {
    let lower_name = normalize_for_match(&entry.name).into_owned();
    let lower_file = lower_file_name(&entry.target_path);
    let char_mask = name_char_mask(&lower_name);
    let file_mask = file_char_mask(lower_file.as_deref());
    (char_mask, file_mask, lower_name, lower_file)
}

/// エントリ 1 件の派生（**潰した形**）。マスク 2 本と、畳んだ派生文字列 1 組を返す。
///
/// **潰す前にマスクを取るという順序は、この 1 か所にしかない。**（`derive_entry_lowers` が
/// 返した後でだけ `collapse_lower_pair` を当てる。）記録側（[`derive_columns`]）と PATH の追記
/// （`SearchEngine::extend_with_path_entries`）が同じここを通ることが、ディスクとメモリで
/// 潰れ方とマスクが一致する根拠である。検知器は `derived_masks_come_from_the_uncollapsed_strings`。
pub(crate) fn derive_entry_collapsed(
    entry: &AppEntry,
) -> (u64, u64, Option<String>, LowerFileName) {
    let (char_mask, file_mask, lower_name, lower_file) = derive_entry_lowers(entry);
    let (lower_name, lower_file) = collapse_lower_pair(&entry.name, lower_name, lower_file);
    (char_mask, file_mask, lower_name, lower_file)
}

/// 派生文字列 1 組を、`measure_derived_sharing` の判定に従って潰した形へ畳む。
///
/// **唯一の呼び出し元は [`derive_entry_collapsed`] である**（記録側と PATH の追記はそこを通る）。
/// 別実装で書き起こすと、その経路の分だけが索引の読み替えとずれる——`assemble` は
/// 潰し済みの列を測り直さないので、ずれは**検索結果のスコアという形で静かに現れる**。
fn collapse_lower_pair(
    name: &str,
    lower_name: String,
    lower_file: Option<String>,
) -> (Option<String>, LowerFileName) {
    let sharing = measure_derived_sharing(name, &lower_name, lower_file.as_deref());
    let file = match (sharing.file_name_is_lower_name, lower_file) {
        (true, _) => LowerFileName::SameAsLowerName,
        (false, None) => LowerFileName::Absent,
        (false, Some(s)) => LowerFileName::Text(s),
    };
    let name = if sharing.lower_name_is_name {
        None
    } else {
        Some(lower_name)
    };
    (name, file)
}
