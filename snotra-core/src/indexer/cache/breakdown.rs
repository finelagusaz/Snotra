//! 計測専用——`index.bin` のオンディスク内訳を、読める版ごとに項目別のバイト数へ分解する。
//!
//! **親（`super`）の private なオンディスク構造体を直接読む。** 別 crate の統合テストからは
//! 届かず、代用すると測る対象が製品からずれる（`crate::search` の `footprint` と同じ配置理由）。
//! 分解は読んだ組から postcard の線上長を数え直す形で行い、`index.bin` を書かない。

use serde::Serialize;
use std::path::Path;

use crate::binfmt::{peek_version, try_deserialize_with_header};
use crate::str_arena::{LowerFileColumn, LowerNameColumn};

use super::super::AppEntry;

use super::{
    INDEX_CACHE_VERSION, INDEX_MAGIC, INDEX_V11, IndexCacheV4, IndexCacheV5, IndexCacheV6,
    cache_bin_file_in,
};

/// `index.bin` の 1 項目が占めるオンディスクのバイト数。
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct CacheByteRow {
    pub label: &'static str,
    pub bytes: usize,
    pub items: usize,
}

/// `index.bin` のバイト内訳。
///
/// **`residual` が 0 でなければ帰属が誤っている。** postcard は struct に枠を持たず、
/// フィールドの連結がそのまま payload になる——ゆえに項目別の長さの和は payload 長と
/// **一致しなければならない**。この検算が無い内訳は、正しい帰属と誤った帰属を区別できない
/// （`tests/memory_footprint.rs` のフェーズ内訳が残余を出すのと同じ理由）。
#[doc(hidden)]
#[derive(Debug)]
pub struct CacheByteBreakdown {
    /// 実際に読めた形式のバージョン。**現行版とは限らない。**
    ///
    /// この計測コードはファイルを直接読むだけで、旧版を現行版へ書き戻さない（それをするのは
    /// `load_cache_in` の旧版の分岐である・[`LegacyUpgrade`] の doc）。ゆえに製品がまだ一度も
    /// ロードしていない `index.bin` はここでは旧版のまま現れる。かつては書き戻しの契機が
    /// 索引の中身の変化に括り付いており、**旧版が何日でも残った**——2026-08-07 に実測した
    /// （v5 導入後の実 `index.bin` が v4 のままで、`normalized_keys` を毎起動で読んで捨てて
    /// いた）。**この値を読まずに内訳を解釈しないこと。**
    pub version: u32,
    /// `index.bin` のファイル長（ヘッダ 8 バイトを含む）。
    pub file_len: usize,
    /// postcard payload の長さ（`file_len` − ヘッダ）。
    pub payload_len: usize,
    /// 項目別のバイト数（列ファイルなら列ごと、postcard の版ならフィールドごと）。
    pub rows: Vec<CacheByteRow>,
    /// `payload_len` − Σ`rows`。**0 でなければ帰属が誤っている。**
    pub residual: i64,
    /// `entries` の内部内訳（`name` / `target_path` / `is_folder`）。
    pub entry_rows: Vec<CacheByteRow>,
    /// `entries` のバイト数 − Σ`entry_rows`。**0 でなければ帰属が誤っている。**
    pub entry_residual: i64,
}

/// `entries`（`AppEntry` の列を丸ごと持つ v6 以下の形）が占めるバイト数の 1 行。
fn entries_top_row(entries: &[AppEntry]) -> Option<CacheByteRow> {
    Some(CacheByteRow {
        label: "entries",
        bytes: serialized_len(&entries)?,
        items: entries.len(),
    })
}

/// 上の 1 行をさらに割った内訳。**算術で出すが、和が上の実測値と一致することで
/// 裏打ちされる**（一致しなければ `entry_residual` に現れる）。
fn entries_sub_rows(entries: &[AppEntry]) -> Vec<CacheByteRow> {
    let n = entries.len();
    vec![
        CacheByteRow {
            label: "entries: 長さプレフィックス",
            bytes: varint_len(n),
            items: 1,
        },
        CacheByteRow {
            label: "entries[].name",
            bytes: entries.iter().map(|e| postcard_str_len(&e.name)).sum(),
            items: n,
        },
        CacheByteRow {
            label: "entries[].target_path",
            bytes: entries
                .iter()
                .map(|e| postcard_str_len(&e.target_path))
                .sum(),
            items: n,
        },
        CacheByteRow {
            label: "entries[].is_folder",
            bytes: n,
            items: n,
        },
    ]
}

/// postcard の LEB128 varint が `v` を表すのに使うバイト数。
fn varint_len(mut v: usize) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

/// 文字列 1 件を postcard へ書いたときの長さ（長さの varint + 本体）。
#[inline]
fn postcard_str_len(s: &str) -> usize {
    varint_len(s.len()) + s.len()
}

/// 値を postcard へ書いたときの長さ（バッファは即座に捨てる）。
fn serialized_len<T: Serialize>(value: &T) -> Option<usize> {
    postcard::to_allocvec(value).ok().map(|v| v.len())
}

/// `dir` の `index.bin` を読み、フィールド別のバイト内訳を返す。
///
/// **オンディスク形式を変える判断の唯一の一次証拠である。** 常駐の内訳
/// （`SearchEngine::footprint_rows`）はメモリが「持たない」ことを学んだ後の姿を映すので、
/// ディスクが何を持ち続けているかは**そちらからは原理的に見えない**（`target_path` は
/// 常駐 0.01 MiB に対しディスクは全文を持つ）。
///
/// **現行版だけでなく旧版も読む。ただし製品のフォールバックチェーン（`load_cache_in`）より
/// 狭い**——最古の版まではたどらない（読める版の一覧はこの関数の分岐が正本。書き写すと
/// 版を足したときに片方だけ古くなる）。現行版だけを読む形にしてはならない——実運用点の
/// ファイルが旧版のまま留まることは実際に起きるので、そこで `None` を返す計測コードは
/// **一番測りたい相手にだけ黙る**。
///
/// **この関数が読めないほど古い版では、今もそう黙る。** 製品が読めて計測コードが読めない版の
/// 幅がその盲点であり、`None` は「壊れている」ではなく「この計測コードの適用範囲の外」を意味する。
/// 読める版を増やすときは `load_cache_in` のチェーンと揃えること。読めた版は
/// [`CacheByteBreakdown::version`] が返す。
///
/// **postcard のツリーの版（v7〜v10）も読まない**（#1597）。製品も読まない版で、書いたのは v0.20.0
/// までである。読む型ごと消したので、旧版の側の範囲と列ファイルの側の範囲の間に、この穴がある。
///
/// **撤去条件**: オンディスク形式の削減を打ち切ったとき（＝`INDEX_CACHE_VERSION` をこれ以上
/// 形式縮小のために上げないと決めたとき）。それまでは各反復の前後で天井と実績を突き合わせる。
#[doc(hidden)]
pub fn cache_byte_breakdown_in(dir: &Path) -> Option<CacheByteBreakdown> {
    let bf = cache_bin_file_in(dir);
    let bytes = bf.load_bytes()?;
    let file_len = bytes.len();

    // **列ファイル（v11 から）は目次から列ごとに数える**（`super::super::colfile`）。v11 は線上表現が
    // 現行版と同じで、製品は読まない（派生の列の意味が違う・#1593）が、バイトは同じく数えられる。
    if let Some(version) =
        peek_version(&bytes).filter(|&v| v == INDEX_CACHE_VERSION || v == INDEX_V11)
    {
        let rows = super::super::colfile::byte_rows(&bytes)?;
        let payload_len = file_len.checked_sub(8)?;
        let rows: Vec<CacheByteRow> = rows
            .into_iter()
            .map(|(label, bytes, items)| CacheByteRow {
                label,
                bytes,
                items,
            })
            .collect();
        let sum: usize = rows.iter().map(|r| r.bytes).sum();
        return Some(CacheByteBreakdown {
            version,
            file_len,
            payload_len,
            residual: payload_len as i64 - sum as i64,
            rows,
            entry_rows: Vec::new(),
            entry_residual: 0,
        });
    }

    // **v6 を落とさない。** v7 が現行になったとき、v6 は「実運用点に実際に置かれている版」に
    // なった——旧版を飛ばすと、置き換えようとしている当の形式でだけ計測コードが黙る
    // （実測で踏んだ: 実 `index.bin` が v6 のとき「読めなかったためスキップ」と出た）。
    if let Ok(c) = try_deserialize_with_header::<IndexCacheV6>(&bytes, INDEX_MAGIC, 6) {
        drop(bytes);
        return build_breakdown(
            6,
            file_len,
            c.built_at,
            c.config_hash,
            &c.entries,
            &c.char_masks,
            &c.file_name_char_masks,
            LowerRepr::Collapsed {
                names: &c.lower_names,
                files: &c.lower_file_names,
            },
            None,
        );
    }

    if let Ok(c) = try_deserialize_with_header::<IndexCacheV5>(&bytes, INDEX_MAGIC, 5) {
        drop(bytes);
        return build_breakdown(
            5,
            file_len,
            c.built_at,
            c.config_hash,
            &c.entries,
            &c.char_masks,
            &c.file_name_char_masks,
            LowerRepr::Raw {
                names: &c.lower_names,
                files: &c.lower_file_names,
            },
            None,
        );
    }

    if let Ok(c) = try_deserialize_with_header::<IndexCacheV4>(&bytes, INDEX_MAGIC, 4) {
        drop(bytes);
        return build_breakdown(
            4,
            file_len,
            c.built_at,
            c.config_hash,
            &c.entries,
            &c.char_masks,
            &c.file_name_char_masks,
            LowerRepr::Raw {
                names: &c.lower_names,
                files: &c.lower_file_names,
            },
            Some(&c.normalized_keys),
        );
    }

    None
}

/// 派生文字列 2 本の、版ごとの表現。**`build_breakdown` へは表現だけを渡す**——行の生成を
/// 呼び出し側へ出すと、フィールドの並び順が文書の申し合わせに落ちる。postcard は struct に
/// 枠を持たないので、**2 行を入れ替えても長さの和は変わり**、残余 0 の検算はその誤りを
/// 検出しない（検出するのは項目の欠落と重複だけである）。
enum LowerRepr<'a> {
    /// v6: 潰し済み。**列の型で受ける**（線上表現は `Vec<Option<String>>` /
    /// `Vec<LowerFileName>` のままだが、手に持っている物体は列である）。
    Collapsed {
        names: &'a LowerNameColumn,
        files: &'a LowerFileColumn,
    },
    /// v5 / v4: 全件が実体を持つ。**両版で型も数え方も同一**ゆえ 1 つの variant で足りる
    /// （版そのものは [`CacheByteBreakdown::version`] が正本として持つ）。
    Raw {
        names: &'a [String],
        files: &'a [Option<String>],
    },
}

/// postcard の版（v4〜v6）を、読めた版によらず同じ帰属で組む。
#[allow(clippy::too_many_arguments)]
fn build_breakdown(
    version: u32,
    file_len: usize,
    built_at: u64,
    config_hash: u64,
    entries: &[AppEntry],
    char_masks: &[u64],
    file_name_char_masks: &[u64],
    lower: LowerRepr<'_>,
    normalized_keys: Option<&[String]>,
) -> Option<CacheByteBreakdown> {
    let (lower_names_row, lower_file_names_row) = match lower {
        LowerRepr::Collapsed { names, files } => (
            CacheByteRow {
                label: "lower_names（潰し済み）",
                bytes: serialized_len(&names)?,
                // **実体を持つ件数を出す**（列の長さではない）。潰れた分は 1 バイトの
                // タグにしかならないので、件数と長さの比が共有の効きを表す。
                items: names.count_present(),
            },
            CacheByteRow {
                label: "lower_file_names（3 状態）",
                bytes: serialized_len(&files)?,
                items: files.count_text(),
            },
        ),
        LowerRepr::Raw { names, files } => (
            CacheByteRow {
                label: "lower_names（全件実体）",
                bytes: serialized_len(&names)?,
                items: names.len(),
            },
            CacheByteRow {
                label: "lower_file_names（全件実体）",
                bytes: serialized_len(&files)?,
                items: files.iter().filter(|s| s.is_some()).count(),
            },
        ),
    };
    // **バイト数はここで読んでおく。** `rows` へ move した行を後からラベルの文字列照合で
    // 探し直す形も書けるが、それは「行を作る側と探す側で版ごとのラベルが一致し続ける」という
    // 不変条件を新設し、外したときは `?` の無言の `None` として出る。`usize` は `Copy` なので
    // move の前に読めば、その不変条件ごと要らなくなる。
    let top_row = entries_top_row(entries)?;
    let entries_bytes = top_row.bytes;
    let mut rows = vec![
        CacheByteRow {
            label: "built_at",
            bytes: serialized_len(&built_at)?,
            items: 1,
        },
        top_row,
        CacheByteRow {
            label: "config_hash",
            bytes: serialized_len(&config_hash)?,
            items: 1,
        },
        CacheByteRow {
            label: "char_masks",
            bytes: serialized_len(&char_masks)?,
            items: char_masks.len(),
        },
        CacheByteRow {
            label: "file_name_char_masks",
            bytes: serialized_len(&file_name_char_masks)?,
            items: file_name_char_masks.len(),
        },
        lower_names_row,
        lower_file_names_row,
    ];
    if let Some(keys) = normalized_keys {
        rows.push(CacheByteRow {
            label: "normalized_keys（v4 のみ・読んで捨てる）",
            bytes: serialized_len(&keys)?,
            items: keys.len(),
        });
    }

    let payload_len = file_len - 8;
    let attributed: usize = rows.iter().map(|r| r.bytes).sum();
    let residual = payload_len as i64 - attributed as i64;

    let entry_rows = entries_sub_rows(entries);
    let entry_attributed: usize = entry_rows.iter().map(|r| r.bytes).sum();
    let entry_residual = entries_bytes as i64 - entry_attributed as i64;

    Some(CacheByteBreakdown {
        version,
        file_len,
        payload_len,
        rows,
        residual,
        entry_rows,
        entry_residual,
    })
}
