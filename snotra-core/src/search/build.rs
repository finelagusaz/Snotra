//! `SearchEngine` の構築（インデックス構築時のみ実行される責務を search.rs から分離・#598）。
//!
//! Wave 1（文字列正規化）→ Wave 2（文字ビットマスク）→ kana マスクの並列構築と、
//! IndexCache 復元経路（派生文字列が在れば Wave 1 スキップ、無ければ通常構築）を担う。
//! **版の番号を書かない**——版と variant の対応は [`CachedLower`] / [`DerivedStrings`] が持ち、
//! 番号を書くと版を上げるたびにこの散文だけが古くなる（[`crate::indexer::INDEX_CACHE_VERSION`] の
//! doc が名指しで禁じている）。全コンストラクタは
//! `assemble` に集約し、並列 Vec 長・kana 系 2 本の {0, entries.len()} 不変条件を一元検証する。
//! 検索ホットパス（`search_with_options` 系）は親 `search.rs` に残す。
//!
//! **kana 系 2 本（`kana_lower_names` / `kana_char_masks`）は `migemo_enabled` が true のときだけ
//! 構築し、無効時は空である**（migemo 無効ユーザーの死蔵メモリと構築時間を削る・#337）。
//! 2 本は必ず同時に空か同長（`assemble` の debug_assert が検証）。空のとき検索ループは
//! `kana_available` の空ガードで `kana_lower_names.get(i)` を回避し、bitmask pre-filter は
//! `kana_char_masks.is_empty()` で kana 経路を棄却する（構築時 OFF → 検索時 ON のウィンドウでの panic 防止）。

use rayon::prelude::*;

use std::sync::Arc;

use crate::columns::SegVec;
use crate::index_tree::{IndexTree, NameArena};
use crate::indexer::colfile::{self, ColumnsRef, EngineColumns};
use crate::indexer::{
    AppEntry, CachedLower, CachedMasks, IndexMaterial, Material, derive_entry_collapsed,
};
use crate::query::{
    contains_path_sep, file_char_mask, lower_file_name, measure_derived_sharing, name_char_mask,
    normalize_for_match, to_kana,
};
use crate::str_arena::{LowerFileColumn, LowerFileSlot, LowerNameColumn};

use super::{IncrementalCache, PathStore, SearchEngine, kana_char_mask};

/// `assemble` へ渡す派生文字列。**測定が済んでいるかを型で区別する。**
///
/// **分ける理由は「測り直しが無駄だから」であって、「測り直すと壊れるから」ではない。**
/// 潰し済みの列を測定ループへ流しても結果は変わらない——`measure_derived_sharing` が
/// `lower_name: &str`（`Option` ではない）を取るため、潰れた要素はループの `let Some(..) else`
/// で検出されないからである。**「`None` どうしの一致で file name 成分の無いエントリにフラグが立つ」
/// という危険は、判定を一元化する前の `Option<&str>` どうしの比較に固有のものだった**
/// （2026-08-08 に、測り直す実装へ戻す実験で確かめた——検知器は落ちなかった）。
///
/// 分ける実益は 2 つある: **全件の比較を丸ごと省ける**ことと、**呼び出し点から
/// 「この版は測り直さない」が読めること**である。**件数も額も**
/// `PERFORMANCE.md`「潰し済みかどうかを型で区別する」が正本——**ここへ写さない**
/// （写していた版は開始値が向こうと食い違っていた・#1185）。
// 1 回の構築に 1 つしか作らない値ゆえ、variant の大きさの差は問題にならない。
#[allow(clippy::large_enum_variant)]
enum DerivedStrings {
    /// Wave 1 の出力、または**潰していない**キャッシュ（[`CachedLower::Raw`]）。全要素が実体を
    /// 持つので `assemble` が測って潰す。
    Measured {
        lower_names: Vec<Box<str>>,
        lower_file_names: Vec<Option<Box<str>>>,
    },
    /// **潰し済み**のキャッシュ（[`CachedLower::Collapsed`]）。記録時に `measure_derived_sharing` で
    /// 測って潰してある。**測り直さない。**
    ///
    /// **列はアリーナである**（`crate::str_arena`）——ディスクから読んだ形がそのまま索引の
    /// 表現になるので、`assemble` は詰め替えない。
    Collapsed {
        lower_names: LowerNameColumn,
        lower_file_names: LowerFileColumn,
    },
}

impl DerivedStrings {
    /// エントリ数。**2 本の長さは一致していなければならない**ので、片方だけを返す形にはしない
    /// ——食い違いをここで潰すと、`assemble` の長さ検証がその食い違いでは検出されない。
    fn len(&self) -> usize {
        let (names, files) = match self {
            Self::Measured {
                lower_names,
                lower_file_names,
            } => (lower_names.len(), lower_file_names.len()),
            Self::Collapsed {
                lower_names,
                lower_file_names,
            } => (lower_names.len(), lower_file_names.len()),
        };
        debug_assert_eq!(
            names, files,
            "DerivedStrings: lower_names と lower_file_names の長さが違う"
        );
        names
    }
}

/// Wave 1 の出力: `(lower_names, lower_file_names, kana_lower_names)`。
/// 前 2 者は構築後に伸長しないため `Box<str>` で保持する（容量ワード 8B/要素を節約）。
///
/// **kana だけ表現が違う。** `assemble` が潰し判定を通す前 2 者と違い、kana は測る相手を
/// 持たないので（`to_kana` はローマ字も変換するため `lower_name` と一致しない）、
/// ここで既に最終形——[`NameArena`]——になっている。
///
/// **`normalized_keys` はここに無い**——`target_path` からの導出に置き換えて索引から外した
/// （実測 35.56 MiB。経緯は `PERFORMANCE.md`「パスクエリ全走査のコスト — `normalized_keys` を保持するか導出するか」）。
type Wave1Strings = (Vec<Box<str>>, Vec<Option<Box<str>>>, NameArena);

/// Wave 1: entries から文字列正規化データを並列構築する。
/// lower_names / lower_file_names / kana_lower_names は entries への純粋な map であり
/// 相互依存がないため rayon::join で並列構築する。
/// `migemo_enabled` が false の場合、kana_lower_names は空のアリーナ（migemo 無効ユーザーの
/// 死蔵メモリを削るため、issue #337）。空のときの検索ループ側ガードは search_with_options 参照。
/// ツリーから Wave 1 を導出する（実体へ戻してから [`compute_wave1`] を通す）。
///
/// **ツリー専用の導出を書き起こさない**——`lower_file_name` は `target_path` を取るので材料は
/// フルパスを要求する。規則が 2 つになると、片方の経路だけが静かにすれる。
///
/// 通るのは [`SearchEngine::new_from_tree`] と、[`SearchEngine::new_with_cached_masks`] の
/// 派生文字列を持たない分岐（`cached_lower` が `None`）である。**1 本に寄せてあるのは、実体化するという判断を 2 部出荷しないためである**——コメントごと二重化していると、片方だけ直したときに文面の食い違いが「説明の違い」に見えてしまう。
fn wave1_from_tree(tree: &IndexTree, migemo_enabled: bool) -> Wave1Strings {
    let materialized = tree.materialize();
    compute_wave1(&materialized, migemo_enabled)
}

fn compute_wave1(entries: &[AppEntry], migemo_enabled: bool) -> Wave1Strings {
    let ((lower_names, lower_file_names), kana_lower_names) = rayon::join(
        || {
            rayon::join(
                || {
                    entries
                        .iter()
                        .map(|e| normalize_for_match(&e.name).into_owned().into_boxed_str())
                        .collect::<Vec<_>>()
                },
                || {
                    entries
                        .iter()
                        .map(|e| lower_file_name(&e.target_path).map(String::into_boxed_str))
                        .collect::<Vec<_>>()
                },
            )
        },
        || {
            // migemo 無効時は kana を構築しない（空のアリーナ）。
            if migemo_enabled {
                // **ここは逐次のままでよい。** キャッシュヒット起動と、保存が派生データを返した
                // cache-miss は `new_with_cached_masks` の `kana_for_cached` を通る——**あちらは並列を保つ**
                // （そちらの doc が理由を持つ）。ここへ来るのは派生データを持たない材料だけである
                // （どの分岐がそれを返すかの正本は `indexer::save_cache_sorted` の分岐と
                // `SearchEngine::new_from_tree` の doc）。並列化の額と却下の理由は
                // `PERFORMANCE.md`「却下: `compute_wave1` の kana 分岐を並列にする（#1526）」。
                //
                // 合計バイト数は見込まない（`with_capacity` の第 2 引数が 0）——先に知るには
                // 全件を `to_kana` して数えるしかなく、この分岐ではその 1 パスのほうが高くつく。
                let mut arena = NameArena::with_capacity(entries.len(), 0);
                for e in entries {
                    arena.push(&entry_kana(&e.name));
                }
                arena
            } else {
                NameArena::new()
            }
        },
    );
    (lower_names, lower_file_names, kana_lower_names)
}

/// Wave 2: lower_names / lower_file_names からビットマスクを並列構築する。
/// normalize_for_match が主要な Latin アクセントを ASCII へ折り畳み済み（é→e）のため、
/// ここで非 ASCII として残る name は典型的には CJK・アラビア文字など。
/// u64::MAX は任意の query_mask に対して (query_mask & u64::MAX) == query_mask を
/// 満たすため、これらのエントリはクエリに依らず bitmask pre-filter を常に通過する。
///
/// **不変条件:** name / file_name の照合で当たる候補を、pre-filter は棄却しない。論証の正本は
/// `formal/Snotra/Search/Prefilter.lean` の `prefilter_sound` である。
fn compute_wave2(
    lower_names: &[Box<str>],
    lower_file_names: &[Option<Box<str>>],
) -> (Vec<u64>, Vec<u64>) {
    rayon::join(
        || {
            lower_names
                .iter()
                .map(|n| name_char_mask(n))
                .collect::<Vec<_>>()
        },
        || {
            // None → 0: entries without a file_name cannot match via the file_name path,
            // so failing the bitmask check (and being skipped when the name also fails) is correct.
            lower_file_names
                .iter()
                .map(|n| file_char_mask(n.as_deref()))
                .collect::<Vec<_>>()
        },
    )
}

/// `kana_for_cached` が添字を割る塊の大きさ。
///
/// **テストから参照できる位置に置いてある。** 塊併合の結線を守る
/// `kana_column_survives_chunked_parallel_merge` は「これを跨ぐ件数」で fixture を組む必要が
/// あり、値を写すとこの定数を増やしたときに**テストが黙って適用範囲を失う**（塊が 1 つに戻り、
/// 順序保存も底上げも検証されなくなる）。
pub(super) const KANA_CHUNK: usize = 4096;

/// エントリ 1 件の kana（表示名を照合用に正規化してからひらがなへ）。**kana 列の 1 件の導出はここだけ**
/// ——全件の並列構築・Wave 1・PATH の末尾が、どれもここを通る（規則がずれると、同じ名前が経路によって
/// 別の kana を持ち、migemo の一致が経路で変わる）。
fn entry_kana(name: &str) -> String {
    to_kana(&normalize_for_match(name))
}

/// `n` 件の表示名から kana 列を、[`KANA_CHUNK`] の塊ごとに並列で組んで併合する。
///
/// **逐次化してはならない**——キャッシュヒット起動と列ファイルの kana の補完が通る経路であり、
/// `to_kana` の全件適用が秒オーダーで起動に乗る（額は `PERFORMANCE.md`「採用: `kana_lower_names` も
/// 文字列アリーナで持つ」が正本）。`chunks` + `collect` は順序を保つので、併合は受け取った順に
/// 繋ぐだけでよい（結線を守るのは `kana_column_survives_chunked_parallel_merge`）。
fn kana_arena_par<'a>(n: usize, name_at: impl Fn(usize) -> &'a str + Sync) -> NameArena {
    let chunks: Vec<(String, Vec<u32>)> = (0..n)
        .into_par_iter()
        .chunks(KANA_CHUNK)
        .map(|idxs| {
            let mut blob = String::new();
            let mut offsets = Vec::with_capacity(idxs.len());
            for i in idxs {
                blob.push_str(&entry_kana(name_at(i)));
                offsets.push(blob.len() as u32);
            }
            (blob, offsets)
        })
        .collect();
    NameArena::from_chunks(chunks)
}

/// migemo 有効時の kana pre-filter 用マスクを構築する。kana 未構築時は空を保つ。
fn compute_kana_char_masks(kana_lower_names: &NameArena) -> Vec<u64> {
    (0..kana_lower_names.len())
        .map(|i| kana_char_mask(kana_lower_names.get(i)))
        .collect()
}

impl SearchEngine {
    /// 全並列 Vec の長さが entries と一致することを検証し、Self を組み立てる。
    ///
    /// 組み立て前に全 Vec を [`Vec::shrink_to_fit`] する。**索引は構築後に伸長しないため
    /// 余剰容量は最後まで解放されない常駐**であり、`index.bin` 経由の Vec はそれを大量に持つ:
    /// serde の `size_hint` は DoS 防止のため事前確保を 1 MiB 相当で頭打ちにし、以降を Vec の
    /// 倍々成長に委ねるため、確保が実使用の約 2 倍で着地する（312,377 エントリの実測で
    /// `char_masks` は 2^19 = 524,288 要素分を確保して 312,377 しか使っていなかった）。
    /// 余剰は `SearchEngine` へそのまま持ち越される——`new_with_cached_masks` の
    /// `Vec<String>` → `Vec<Box<str>>` 変換は確保ブロックを再利用するため、要素サイズが
    /// 縮んでも確保バイト数が動かない。
    ///
    /// **合流点はここ 1 箇所である。** 3 つのコンストラクタがすべて通るため、
    /// 個々の経路へ `shrink_to_fit` を配ると漏れが生じる。実測は `PERFORMANCE.md`「索引の常駐の内訳」。
    fn assemble(
        tree: IndexTree,
        derived: DerivedStrings,
        char_masks: Vec<u64>,
        file_name_char_masks: Vec<u64>,
        kana: (NameArena, Vec<u64>),
    ) -> Self {
        let (kana_lower_names, kana_char_masks) = kana;
        // **長さの検証は展開より前に行う。** 下の `debug_assert` は `PathStore` に対して測るので、
        // 派生文字列の長さはここで見ておかないと、ずれた入力が展開の添字 panic として先に出る。
        debug_assert!(
            derived.len() == tree.len(),
            "SearchEngine: 派生文字列の長さが entries と一致しない"
        );
        // `target_path` の `String` はここでツリーの接頭辞共有へ組み替えられ、`Vec<AppEntry>` ごと
        // 解放される（`path_store` の `//!`）。長さの検証は組み替え後の `PathStore` に対して行う
        // ——組み替えは全件を 1 対 1 で写すが、そう**信じる**のではなく測るのがこの節の役目である。
        let n_before = tree.len();
        // **ツリーは建て直さない。** `index.bin` から読んだツリーは親も拡張子も解決済みで、
        // ここは索引側の並べ方へ移すだけである（`PathStore::adopt`）。
        let mut paths = PathStore::adopt(tree);
        paths.shrink_to_fit();
        debug_assert_eq!(
            paths.len(),
            n_before,
            "PathStore: 組み替えでエントリ数が変わってはならない"
        );
        let mut entries = paths;

        // ここから先の `lower_names` の `None` は「`entries[i].name` と同一」を意味する
        // （`SearchEngine::lower_names` の doc）。**`Measured` の時点では全要素が `Some` である**
        // ——下の共有判定はその前提に乗っており、だから `Collapsed` を同じ入口へ流せない。`Option<Box<str>>` は `Box<str>` と同じ 16 B ゆえ、
        // 包んでも Vec 本体は動かない。
        //
        // **展開を `PathStore::build` より後に置くのは、フラグをその場で立てるためである。**
        // `mark_file_name_is_lower_name` は `CompactEntry` の空きパディングへ書くので、ツリーが
        // 建つ前には呼べない。位置を控える `Vec<usize>` を挟む形もあるが、**制約に足場で
        // 応えるより、制約が満たされる場所まで展開を遅らせるほうが構造が 1 段浅くなる**
        // （`PathStore::build` は派生文字列を一切見ないので、遅らせる障害は無い）。
        // **どちらの分岐も、出口では同じ 2 本の列（`crate::str_arena`）になる。** 潰す判定を
        // 通すかどうかだけが違い、`Collapsed` は記録側が測った結果をそのまま表現として使う
        // ——ここで測り直しても結果は変わらず、費用だけが掛かる。
        //
        // **`match` の中で分ける。** 外で `matches!` を取ると、variant を足したときに既定値へ
        // 黙って落ちる——「測らない」側に誤れば削減だけが減り、「測る」側に誤れば結果が
        // 壊れる。どちらも沈黙するので、コンパイラに列挙させる。
        let (lower_names, lower_file_names) = match derived {
            // **フラグはここで立てる**（`mark_file_name_is_lower_name` は `CompactEntry` の空き
            // パディングへ書くので、ツリーが建った後でしか呼べない）。ディスクは 3 状態を
            // `LowerFileName` で運び、メモリは「フラグ + `Absent`」で表す——**その 2 状態を
            // 混ぜてはならない**（`crate::indexer::LowerFileName` の doc）。
            DerivedStrings::Collapsed {
                lower_names,
                lower_file_names,
            } => {
                for i in 0..lower_file_names.len() {
                    if matches!(lower_file_names.get(i), LowerFileSlot::SameAsLowerName) {
                        entries.mark_file_name_is_lower_name(i);
                    }
                }
                (lower_names, lower_file_names)
            }
            // 重複する派生文字列を落としながら列へ積む。**共有はチェーンになっている**:
            //
            //   `lower_file_names[i]` → `lower_names[i]` → `entries[i].name`
            //
            // **判定を全部済ませてから落とす。** 先に `lower_name` を潰すと、前段の比較相手が
            // 消えて file name 側の共有を取りこぼす（結果は正しいまま削減だけが減るので、
            // **挙動テストでは検出されない**種類の誤りである）。両方を同時に返す
            // `measure_derived_sharing` と、元の列を書き換えずに新しい列へ積むこの形が、
            // その順序を構造として保っている。
            //
            // **判定は `query::measure_derived_sharing` が正本である。** 記録側
            // （`indexer::save_cache_sorted_in`）と同じ関数を通ることだけが、ディスクとメモリで
            // 潰れ方が一致する根拠になる——片方だけ書き換えると、索引はディスクの潰し方を
            // 信じて読み替えるので**結果が静かにずれる**。
            //
            // **`is_folder` で分岐しない。** 一致は indexer の名前導出規則の帰結として実データの
            // folder 100% に成り立つが、`SearchEngine::new` は任意の `AppEntry` を受け取れる。
            // 測って落とすので、外れた入力は文字列を持ち続けるだけで**結果は変わらない**。
            DerivedStrings::Measured {
                lower_names,
                lower_file_names,
            } => {
                let n = lower_names.len();
                let mut names = LowerNameColumn::with_capacity(n);
                let mut files = LowerFileColumn::with_capacity(n);
                for i in 0..n {
                    let file = lower_file_names[i].as_deref();
                    let sharing =
                        measure_derived_sharing(entries.name_at(i), &lower_names[i], file);
                    if sharing.file_name_is_lower_name {
                        entries.mark_file_name_is_lower_name(i);
                        files.push(LowerFileSlot::SameAsLowerName);
                    } else {
                        files.push(match file {
                            Some(s) => LowerFileSlot::Text(s),
                            None => LowerFileSlot::Absent,
                        });
                    }
                    names.push((!sharing.lower_name_is_name).then_some(&*lower_names[i]));
                }
                (names, files)
            }
        };
        // **合流点は `assemble` の末尾そのものである。** 両経路の分岐は上の `match` だけに
        // 絞ってあり、組み立てを別関数へ切り出すと「長さの検証と `shrink_to_fit` を迂回して
        // 直接呼ぶ」経路が表現できてしまう（doc で禁じるより構造で消すほうが強い）。
        let mut engine = Self {
            entries,
            lower_names,
            lower_file_names,
            char_masks: SegVec::from_vec(char_masks),
            file_name_char_masks: SegVec::from_vec(file_name_char_masks),
            kana_lower_names,
            kana_char_masks: SegVec::from_vec(kana_char_masks),
            // **保守側で組んでから測る。** `true` は「飛ばさない」＝現行どおりの経路であり、
            // 測り損ねても結果は変わらず速さだけが落ちる（`SearchEngine::any_name_has_path_sep`
            // の doc）。`false` で初期化すると、測る前に読む経路が生まれたとき**結果が壊れる側**
            // になる。
            any_name_has_path_sep: true,
            // incremental cache は Default（空 query / 空候補 / mode 未設定）で初期化し、
            // 構築直後の初回検索は必ず full scan になる（#601）。
            incremental_cache: IncrementalCache::default(),
        };
        // **`..` を書かない。** 列を足すと、ここで `shrink_to_fit` と長さの検証に入れるまで
        // コンパイルが通らない——この網羅パターンが余剰容量と長さずれのガードである。
        // `SegVec::from_vec` は全要素を末尾に置くので、組み立て後に縮めても `Vec` を縮めるのと同じである。
        let Self {
            // `PathStore` は組み替え直後に縮め、件数も測ってある（上の `debug_assert_eq`）。
            entries,
            lower_names,
            lower_file_names,
            char_masks,
            file_name_char_masks,
            kana_lower_names,
            kana_char_masks,
            // 下で測る `bool` で、確保も長さも持たない。
            any_name_has_path_sep: _,
            // `Default` の空で、検索ごとの一時状態である。
            incremental_cache: _,
        } = &mut engine;
        lower_names.shrink_to_fit();
        lower_file_names.shrink_to_fit();
        char_masks.shrink_to_fit();
        file_name_char_masks.shrink_to_fit();
        kana_lower_names.shrink_to_fit();
        kana_char_masks.shrink_to_fit();
        debug_assert!(
            lower_names.len() == entries.len()
                && lower_file_names.len() == entries.len()
                && char_masks.len() == entries.len()
                && file_name_char_masks.len() == entries.len(),
            "SearchEngine: all parallel Vecs must have the same length as entries"
        );
        // kana 系の 2 列は {0, entries.len()} を許す（migemo 無効時は空、issue #337）。
        debug_assert!(
            (kana_lower_names.is_empty() && kana_char_masks.is_empty())
                || (kana_lower_names.len() == entries.len()
                    && kana_char_masks.len() == entries.len()),
            "SearchEngine: kana parallel Vecs must both be empty or match entries length"
        );
        // **連結バイト列を舐める。** `entry_view` で 1 件ずつ解決する形は、オフセット表と blob の
        // 2 読みが 31 万件ぶん走って**構築を数倍に伸ばす**。額の正本は
        // `PERFORMANCE.md`「採用: パスクエリで name の Fuzzy スコアリングを行わない」
        // の「対価」節である（**ここへ写さない**）。取りこぼさない根拠は `names_have_path_sep` の doc。
        engine.any_name_has_path_sep = super::names_have_path_sep(
            engine.entries.names_blobs(),
            &engine.lower_names,
            &engine.lower_file_names,
            engine.kana_lower_names.blobs(),
        );
        engine
    }

    /// kana_lower_names を**常に**構築する（migemo 有効相当）。テスト・ベンチ・convenience 用。
    /// 本番のインデックス構築は config 由来の migemo フラグを渡す [`Self::new_with_migemo`] /
    /// [`Self::new_with_cached_masks`] を使い、migemo 無効時は kana を構築しない（issue #337）。
    pub fn new(entries: Vec<AppEntry>) -> Self {
        Self::new_with_migemo(entries, true)
    }

    /// `migemo_enabled` に応じて kana_lower_names の構築要否を決めて構築する。
    /// false のとき kana は空（migemo 無効ユーザーの死蔵メモリ ~2.1–2.7MB/50k を削る）。
    pub fn new_with_migemo(entries: Vec<AppEntry>, migemo_enabled: bool) -> Self {
        let (lower_names, lower_file_names, kana_lower_names) =
            compute_wave1(&entries, migemo_enabled);
        let (char_masks, file_name_char_masks) = compute_wave2(&lower_names, &lower_file_names);
        let kana_char_masks = compute_kana_char_masks(&kana_lower_names);
        Self::assemble(
            IndexTree::build(entries),
            DerivedStrings::Measured {
                lower_names,
                lower_file_names,
            },
            char_masks,
            file_name_char_masks,
            (kana_lower_names, kana_char_masks),
        )
        .into_column_file_form()
    }

    /// [`IndexMaterial`] から構築する。**crate 外から索引を建てる入口はこれだけである**——`new_from_tree` / `new_with_cached_masks` は `pub(crate)` へ下げてある（`new` / `new_with_migemo` は `Vec<AppEntry>` から建てる別系統で、テストと計測ハーネスが使う）。**「唯一の入口」と無条件に書いてはならない**（かつてそう書いていた）: 下げる前はツリーとマスクをほどいた組を crate 外から渡せ、**長さの検証は `assemble` の `debug_assert` だけ＝release では何も守っていなかった**。
    ///
    /// **派生データの有無で分岐するのはここだけである。** かつては同じ `match` が `PrebuiltIndex` / `Engine` / `SearchEngine` の 3 層・5 か所の呼び出し点へ写っていた（そのうち 1 か所だけを直す案を却下した経緯は [`IndexMaterial`] の doc）。
    ///
    /// **列ファイルを解析した材料は組み直さない**——kana を migemo に合わせ
    /// （[`Self::set_kana`]）、PATH エントリを末尾へ足すだけである（#1563）。
    pub fn from_material(material: IndexMaterial, migemo_enabled: bool) -> Self {
        match material.into_inner() {
            Material::Tree {
                tree,
                masks: Some(masks),
            } => Self::new_with_cached_masks(tree, masks, migemo_enabled).into_column_file_form(),
            Material::Tree { tree, masks: None } => {
                Self::new_from_tree(tree, migemo_enabled).into_column_file_form()
            }
            Material::Prepared {
                engine,
                path_entries,
            } => {
                let mut engine = *engine;
                engine.set_kana(migemo_enabled);
                engine.extend_with_path_entries(&path_entries, migemo_enabled);
                engine
            }
        }
    }

    /// エントリの数。
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// 派生文字列を持たないツリーから構築する。**入口は [`Self::from_material`] であり、ここはその「派生データ無し」側の実装である。**
    ///
    /// **「cache-miss はもうここを通らない」と無条件に書いてはならない**（かつてそう書いていた）。保存側が派生データを返さなかった cache-miss は今もここへ来る——条件の正本は `indexer::save_cache_sorted` の分岐である。
    ///
    /// **Wave 1 の材料はフルパスを要求する**（`lower_file_name` は `target_path` を取る）ため、
    /// 導出のあいだだけ実体へ戻す。**ツリー専用の導出を書き起こさない**——規則が 2 つになると
    /// 片方の経路だけが静かにすれる。**この根拠は「ここが遅くてよい」に依存しない**
    /// ——実体化の対価は `IndexTree::materialize` の doc が持つ。
    pub(crate) fn new_from_tree(tree: IndexTree, migemo_enabled: bool) -> Self {
        let (lower_names, lower_file_names, kana_lower_names) =
            wave1_from_tree(&tree, migemo_enabled);
        let (char_masks, file_name_char_masks) = compute_wave2(&lower_names, &lower_file_names);
        let kana_char_masks = compute_kana_char_masks(&kana_lower_names);
        Self::assemble(
            tree,
            DerivedStrings::Measured {
                lower_names,
                lower_file_names,
            },
            char_masks,
            file_name_char_masks,
            (kana_lower_names, kana_char_masks),
        )
    }

    /// キャッシュから読み込んだデータを使って SearchEngine を構築する。
    ///
    /// - `char_masks` / `file_name_char_masks`: Wave 2 の再計算をスキップ
    /// - `cached_lower`: `Some` なら Wave 1 の再計算もスキップ。**variant が意味を分ける**
    ///   ——`Collapsed` は共有判定もスキップし、`Raw` は `assemble` が測って潰す。
    ///   `None`（派生文字列を持たない旧版からのフォールバック）は Wave 1 を通常通り並列実行する
    /// - `migemo_enabled`: false のとき kana_lower_names を構築しない（空、issue #337）。
    ///   **全経路で**このフラグを反映する
    ///
    /// 不変条件: **`kana_lower_names` をアリーナへの逐次 push で組み直してはならない**（#1056）——
    /// ここはキャッシュヒット起動が毎回通る経路であり、逐次化すると `to_kana` の全件適用が秒オーダーで
    /// 起動に乗る（額は `PERFORMANCE.md`「採用: `kana_lower_names` も文字列アリーナで持つ」が正本）。
    /// v11 の列ファイルは、migemo が有効で
    /// 建てたときだけ kana を連結バイト列のまま持つ（#1563）。ここ（ツリーとマスクの材料から建てる
    /// 経路）は毎回組む。塊併合の結線（順序保存と底上げ）を
    /// 守るのは `kana_column_survives_chunked_parallel_merge` である——A/B 突き合わせの fixture は
    /// 数件しか無く [`KANA_CHUNK`] に届かないので、塊の順序を反転しても緑のまま通る（実測）。
    /// 規模を持つ fixture を別に置くことが要件で、[`KANA_CHUNK`] を増やすときはそのテストが
    /// 跨げているかを確かめる。
    ///
    /// **`normalized_keys` は受け取らない。** v5 でオンディスク形式から落とし、検索時に
    /// `target_path` から導出する形へ移した。v4 バイト列を読んだ場合も当該フィールドは
    /// 捨てるだけで、`lower_names` / `lower_file_names` が揃っていれば Wave 1 は
    /// スキップされたままである（v4 ユーザーの初回起動が遅くならない）。
    pub(crate) fn new_with_cached_masks(
        tree: IndexTree,
        masks: CachedMasks,
        migemo_enabled: bool,
    ) -> Self {
        // **組のまま受け取る。** 3 引数へほどく形だと `char_masks` と `file_name_char_masks` が
        // 同型（`Vec<u64>`）で隣接し、**取り違えてもコンパイルが通る**——そして誤ったマスクを
        // 持つ索引は panic せず、bitmask pre-filter の false negative（検索結果が静かに欠ける）
        // としてしか現れない。`CachedMasks` はこの 4 本を「同じ導出から出た組」として束ねる
        // ためにある型なので、境界を跨ぐ手前でほどかない。
        let CachedMasks {
            char_masks,
            file_name_char_masks,
            lower: cached_lower,
        } = masks;
        // kana は毎起動再計算する（キャッシュに持たない）。migemo 無効時は空のアリーナのまま。
        let kana_for_cached = |tree: &IndexTree| {
            if migemo_enabled {
                // **添字で並列化する。** 名前はアリーナの切り出しゆえ `par_iter` を持たない
                // （持たせるには `IndexedParallelIterator` を自前で書くことになり、
                // 得るものは同じ分割である）。
                //
                // **塊ごとに組んでから併合する。** アリーナへの push は逐次だが、
                // **ここを逐次化してはならない**——この経路はキャッシュヒット起動が毎回通り、
                // `to_kana` の全件適用が秒オーダーで**毎起動に**乗る（額は `PERFORMANCE.md`「採用: `kana_lower_names` も文字列アリーナで持つ」が正本）。
                // `chunks` + `collect` は順序を保つので、併合は受け取った順に繋ぐだけでよい。
                //
                // **この結線を守るのは `kana_column_survives_chunked_parallel_merge` である**
                // （`search/tests/build.rs`）。既存の A/B 突き合わせでは足りない——あちらの
                // fixture は数件しか無く、[`KANA_CHUNK`] に対して塊が 1 つしか出ないので、
                // **塊の順序を反転する変異を当てても緑のまま通る**（2026-08-12 実測）。
                kana_arena_par(tree.len(), |i| tree.name_at(i))
            } else {
                NameArena::new()
            }
        };

        let (derived, kana_lower_names) = match cached_lower {
            // 潰し済み。`assemble` は測り直さない。
            Some(CachedLower::Collapsed {
                lower_names,
                lower_file_names,
            }) => {
                let kana = kana_for_cached(&tree);
                (
                    DerivedStrings::Collapsed {
                        lower_names,
                        lower_file_names,
                    },
                    kana,
                )
            }
            // 潰していない: Wave 1 はスキップできるが、共有判定は `assemble` が行う。
            // postcard デシリアライズ後の String は capacity == len のため
            // into_boxed_str は再アロケーションを伴わない。
            Some(CachedLower::Raw {
                lower_names,
                lower_file_names,
            }) => {
                let kana = kana_for_cached(&tree);
                (
                    DerivedStrings::Measured {
                        lower_names: lower_names
                            .into_iter()
                            .map(String::into_boxed_str)
                            .collect(),
                        lower_file_names: lower_file_names
                            .into_iter()
                            .map(|o| o.map(String::into_boxed_str))
                            .collect(),
                    },
                    kana,
                )
            }
            // 派生文字列を持たない版からのフォールバック: Wave 1 を並列実行（migemo フラグを反映）。
            None => {
                // 派生文字列が一切無いので Wave 1 を走らせる（実体へ戻す理由は
                // [`wave1_from_tree`] の doc）。**ロードの旧版の分岐が現行版へ書き戻すまでの
                // 1 回だけ通る経路である**（書き戻しの契機は `indexer` の `load_cache_in`）。
                let (lower_names, lower_file_names, kana) = wave1_from_tree(&tree, migemo_enabled);
                (
                    DerivedStrings::Measured {
                        lower_names,
                        lower_file_names,
                    },
                    kana,
                )
            }
        };

        let kana_char_masks = compute_kana_char_masks(&kana_lower_names);
        Self::assemble(
            tree,
            derived,
            char_masks,
            file_name_char_masks,
            (kana_lower_names, kana_char_masks),
        )
    }
}

// ---------------------------------------------------------------------------
// 列ファイルとの受け渡し（#1563）
// ---------------------------------------------------------------------------

impl SearchEngine {
    /// 列ファイルへ書く列を借りる（`crate::indexer::colfile::write`）。
    ///
    /// kana は持っていれば書く（migemo 無効で建てた索引は kana を持たないので書かない）。
    pub(crate) fn columns_ref(&self) -> ColumnsRef<'_> {
        // **`..` を書かない。** 列を足すと、ここで列ファイルへ書くか（`ColumnsRef` へ足すか）を
        // 決めるまでコンパイルが通らない——この網羅パターンが書き出し漏れのガードである。
        let Self {
            entries: paths,
            lower_names,
            lower_file_names,
            char_masks,
            file_name_char_masks,
            kana_lower_names,
            kana_char_masks,
            // ファイルに持たず、`colfile::parse` が検証のついでに測り直す。
            any_name_has_path_sep: _,
            // 検索ごとの一時状態で、索引の列ではない。
            incremental_cache: _,
        } = self;
        let (entries, names, table, sorted_prefix_len) = paths.columns();
        ColumnsRef {
            entries,
            names,
            table,
            sorted_prefix_len,
            lower_names,
            lower_file_names,
            char_masks,
            file_name_char_masks,
            kana: (!kana_lower_names.is_empty()).then_some((kana_lower_names, kana_char_masks)),
        }
    }

    /// 解析した列から組む。kana はファイルが持っていればそのまま使い、持たなければ空で組む
    /// （migemo の設定に合わせるのは呼び出し側・`Self::from_material`）。
    pub(crate) fn from_columns(cols: EngineColumns) -> Self {
        let EngineColumns {
            entries,
            names,
            table,
            sorted_prefix_len,
            lower_names,
            lower_file_names,
            char_masks,
            file_name_char_masks,
            kana,
            any_name_has_path_sep,
        } = cols;
        let (kana_lower_names, kana_char_masks) =
            kana.unwrap_or_else(|| (NameArena::new(), SegVec::new()));
        Self {
            entries: PathStore::from_parts(entries, names, table, sorted_prefix_len),
            lower_names,
            lower_file_names,
            char_masks,
            file_name_char_masks,
            kana_lower_names,
            kana_char_masks,
            any_name_has_path_sep,
            incremental_cache: IncrementalCache::default(),
        }
    }

    /// kana 列を migemo の設定に合わせる。無効なら捨て、有効なのに持たなければ表示名から建てる
    /// （列ファイルが kana の節を持たないとき・#1563。建てた列は所有の末尾に置く）。
    pub(crate) fn set_kana(&mut self, migemo_enabled: bool) {
        let n = self.entries.len();
        if !migemo_enabled {
            self.kana_lower_names = NameArena::new();
            self.kana_char_masks = SegVec::new();
            return;
        }
        if self.kana_lower_names.len() == n {
            return;
        }
        let arena = kana_arena_par(n, |i| self.entries.name_at(i));
        // 足した列を測ってフラグへ OR する（下げない・測り方の正本は `names_have_path_sep` の doc）。
        self.any_name_has_path_sep |= arena.blobs().into_iter().any(contains_path_sep);
        let masks = compute_kana_char_masks(&arena);
        self.kana_lower_names = arena;
        self.kana_char_masks = SegVec::from_vec(masks);
    }

    /// PATH エントリを根として末尾へ足す（列ファイルを指す索引の上・#1563）。
    ///
    /// 1 件ぶんの導出は記録側と同じ `derive_entry_collapsed` を通し、`SameAsLowerName` は
    /// `assemble` の `Collapsed` 分岐と同じくフラグへ移す。**kana は [`Self::set_kana`] を済ませて
    /// から呼ぶこと**（`migemo_enabled` が真なら kana 列も同じ長さで伸ばす）。
    pub(crate) fn extend_with_path_entries(&mut self, entries: &[AppEntry], migemo_enabled: bool) {
        if entries.is_empty() {
            return;
        }
        // **`..` を書かない。** 列を足すと、ここで PATH の末尾ぶん伸ばすまでコンパイルが通らない
        // ——この網羅パターンが並列の列の長さずれのガードである。
        let Self {
            entries: paths,
            lower_names,
            lower_file_names,
            char_masks,
            file_name_char_masks,
            kana_lower_names,
            kana_char_masks,
            any_name_has_path_sep,
            // 検索ごとの一時状態で、索引の列ではない。
            incremental_cache: _,
        } = self;
        let start = paths.len();
        paths.extend_with_roots(entries);
        for (k, entry) in entries.iter().enumerate() {
            let (char_mask, file_mask, lower, file) = derive_entry_collapsed(entry);
            char_masks.push(char_mask);
            file_name_char_masks.push(file_mask);
            lower_names.push(lower.as_deref());
            let slot = file.as_slot();
            if slot == LowerFileSlot::SameAsLowerName {
                paths.mark_file_name_is_lower_name(start + k);
            }
            let sep = contains_path_sep(&entry.name)
                || lower.as_deref().is_some_and(contains_path_sep)
                || matches!(slot, LowerFileSlot::Text(s) if contains_path_sep(s));
            *any_name_has_path_sep |= sep;
            lower_file_names.push(slot);
            if migemo_enabled {
                let kana = entry_kana(&entry.name);
                *any_name_has_path_sep |= contains_path_sep(&kana);
                kana_char_masks.push(kana_char_mask(&kana));
                kana_lower_names.push(&kana);
            }
        }
    }

    /// PATH の列挙から、既存の索引に在るものを落とす（列ファイルを指す索引の上で動く）。
    pub(crate) fn reject_path_candidates(
        &self,
        candidates: crate::indexer::PathCandidates,
    ) -> Vec<AppEntry> {
        crate::indexer::reject_path_candidates_over(candidates, &self.entries)
    }

    /// 全エントリを `AppEntry` へ戻す（実データを corpus として読むテストの入口・`load_cached_entries`）。
    pub(crate) fn materialize(&self) -> Vec<AppEntry> {
        (0..self.entries.len())
            .map(|i| {
                let mut path = String::new();
                self.entries.raw_into(&mut path, i);
                AppEntry {
                    name: self.entries.name_at(i).to_owned(),
                    target_path: path,
                    is_folder: self.entries.get(i).is_folder(),
                }
            })
            .collect()
    }

    /// 所有で組んだ索引を、列ファイルのバイト列へ書き出して解析し直した索引に替える。
    ///
    /// **所有の経路も列ファイルを通す**——所有とマップで表現を分けず、検索の読み口が本体だけを
    /// 読む形に揃える（既存のテストがその経路を通る）。`colfile::write` が返した 8 バイト境界の
    /// 所有バッファ（`crate::columns::Backing::Owned`）を写さずに解析する。所有の索引は解析の前に捨てる。
    pub(crate) fn into_column_file_form(self) -> Self {
        let owned = colfile::write(&self.columns_ref(), 0, 0);
        drop(self);
        let parsed = colfile::parse(Arc::new(owned)).expect("書いたばかりの列ファイルは検証を通る");
        Self::from_columns(parsed.columns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **長さがずれた入力では、添字の panic ではなく名前つきの診断が先に出る。**
    ///
    /// `assemble` の潰しの `match` は `lower_names[i]` / `lower_file_names[i]` /
    /// `entries.name_at(i)` を引くので、長さの検証がそれより後ろへ落ちると**添字 panic が
    /// 診断を追い越す**——出るのは「index out of bounds」だけになり、どの列がずれたのかを
    /// 報せない。
    ///
    /// **この順序は散文ではなくここが持つ。** かつては `assemble` の中のコメントが
    /// 「長さの `debug_assert` より後でもある」と書いて守っていたが、潰しの位置を動かす
    /// 変更でそのコメントごと消え、順序を検算する手段が残らなかった（2026-08-12 のレビューで
    /// 論点になった）。落として文言を見る形なら、位置を動かした瞬間に落ちる。
    #[test]
    #[should_panic(expected = "派生文字列の長さが entries と一致しない")]
    fn mismatched_derived_length_reports_the_diagnostic_not_an_index_panic() {
        let tree = IndexTree::build(vec![AppEntry {
            name: "a".to_string(),
            target_path: "C:\\a".to_string(),
            is_folder: false,
        }]);
        // ツリーは 1 件、派生文字列は 0 件。
        let _ = SearchEngine::assemble(
            tree,
            DerivedStrings::Measured {
                lower_names: Vec::new(),
                lower_file_names: Vec::new(),
            },
            Vec::new(),
            Vec::new(),
            (NameArena::new(), Vec::new()),
        );
    }

    /// 2 本の派生文字列の長さが**互いに**違うときも、添字ではなく診断が出る
    /// （こちらは [`DerivedStrings::len`] が撃つ——`assemble` の入口で `len()` を呼ぶことが
    /// その検査を通す唯一の経路であり、片方の長さを直接読む形へ変えると検出されない）。
    #[test]
    #[should_panic(expected = "lower_names と lower_file_names の長さが違う")]
    fn mismatched_pair_length_reports_the_diagnostic_not_an_index_panic() {
        let tree = IndexTree::build(vec![AppEntry {
            name: "a".to_string(),
            target_path: "C:\\a".to_string(),
            is_folder: false,
        }]);
        let _ = SearchEngine::assemble(
            tree,
            DerivedStrings::Measured {
                lower_names: vec!["a".into()],
                lower_file_names: Vec::new(),
            },
            Vec::new(),
            Vec::new(),
            (NameArena::new(), Vec::new()),
        );
    }
}
