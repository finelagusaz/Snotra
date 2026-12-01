//! `PATH` 環境変数のディレクトリから実行可能ファイルを拾い、**既存の索引に無いものだけ**を返す。
//!
//! 既存判定は 2 段である——末尾セグメントのプレフィルタ（`super::keys::normalize_file_name_key_into`）で
//! 候補を絞り、フルパスの正規化キーで確定する。プレフィルタは判定ではなく、照合する両辺が同じ手順を通ること
//! だけが「偽陰性を出さない」の根拠である（論証の全文は [`reject_existing`] の doc）。

use std::path::Path;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::index_tree::{TreeNodes, file_key_into, raw_path_into};

use super::AppEntry;
use super::keys::{normalize_entry_key, normalize_entry_key_into, normalize_file_name_key_into};
use super::scan::is_hidden_or_system;

#[cfg(test)]
mod tests;

/// ユーザー環境変数の PATH を読み取る（HKCU\Environment\Path）。
/// システム PATH（System32 等）は含まない。
/// REG_EXPAND_SZ の場合は環境変数を展開して返す。
#[cfg(windows)]
fn read_user_path() -> Option<String> {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    use windows::Win32::System::Registry::*;
    use windows::core::w;

    let key = crate::win_registry::open_hkcu(w!("Environment"), KEY_READ).ok()?;

    unsafe {
        let mut data_type = REG_VALUE_TYPE::default();
        let mut buf_size: u32 = 0;

        // サイズ取得
        let status = RegQueryValueExW(
            key.key(),
            w!("Path"),
            None,
            Some(&mut data_type),
            None,
            Some(&mut buf_size),
        );
        if status.is_err() || buf_size == 0 {
            return None;
        }

        // 値取得
        let mut buf = vec![0u16; (buf_size as usize) / 2];
        RegQueryValueExW(
            key.key(),
            w!("Path"),
            None,
            Some(&mut data_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut buf_size),
        )
        .ok()
        .ok()?;

        // null terminator を除去
        while buf.last() == Some(&0) {
            buf.pop();
        }

        // REG_EXPAND_SZ の場合は環境変数を展開
        if data_type == REG_EXPAND_SZ {
            // null terminator を付加して ExpandEnvironmentStringsW に渡す
            buf.push(0);
            let required =
                ExpandEnvironmentStringsW(windows::core::PCWSTR::from_raw(buf.as_ptr()), None);
            if required == 0 {
                buf.pop(); // remove null terminator
                return Some(String::from_utf16_lossy(&buf));
            }
            let mut expanded = vec![0u16; required as usize];
            ExpandEnvironmentStringsW(
                windows::core::PCWSTR::from_raw(buf.as_ptr()),
                Some(&mut expanded),
            );
            // null terminator を除去
            while expanded.last() == Some(&0) {
                expanded.pop();
            }
            Some(String::from_utf16_lossy(&expanded))
        } else {
            Some(String::from_utf16_lossy(&buf))
        }
    }
    // key は RegKeyGuard の Drop で自動クローズ
}

#[cfg(not(windows))]
fn read_user_path() -> Option<String> {
    None
}

/// PATH 上で見つけた実行ファイル 1 件と、照合に使う 2 段のキー。
struct PathCandidate {
    entry: AppEntry,
    /// `normalize_entry_key(entry.target_path)`（判定に使う）。
    key: String,
    /// [`normalize_file_name_key_into`] の結果（プレフィルタに使う）。
    file_key: String,
}

/// `path_list` のディレクトリを平坦スキャンし、対象拡張子の実行ファイルを候補として返す。
/// PATH ディレクトリ間の重複はここで排除する（既存エントリとの照合は [`reject_existing`]）。
fn enumerate_path_candidates(path_list: &str, show_hidden_system: bool) -> Vec<PathCandidate> {
    let path_exts = ["exe", "bat", "cmd", "com"];
    let mut candidates: Vec<PathCandidate> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for dir_str in path_list.split(';') {
        let dir_str = dir_str.trim();
        if dir_str.is_empty() {
            continue;
        }
        let dir = Path::new(dir_str);
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            // 判定は副作用の無い連言なので、安い順に並べる（#1447）。ディレクトリかどうかの判定は最後に置く。
            let path = entry.path();
            let is_target_ext = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| path_exts.iter().any(|p| e.eq_ignore_ascii_case(p)));
            if !is_target_ext {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !show_hidden_system && is_hidden_or_system(&meta) {
                continue;
            }
            // **リンクのときだけ辿る**（#1566）。`entry.metadata()` は列挙のデータから作られ syscall を
            // 払わないが、リンクを辿らない。シンボリックリンクとジャンクション（`is_symlink()`）だけを
            // `path.is_dir()` で辿り、それ以外はエントリ自身の属性で決める。WindowsApps の実行エイリアスは
            // リパースポイントだが名前の代理ではないので、辿らずに済む。理屈の上では、名前の代理でない
            // リパースポイントで、ディレクトリの属性を持ち、開けないものだけが、辿る形（開けずに偽）と
            // 食い違う（こちらは弾く側に倒れる）。額は `PERFORMANCE.md`
            // 「採用: PATH の列挙でリンクのときだけ `is_dir()` で辿る（#1566）」。
            let file_type = meta.file_type();
            let is_dir = if file_type.is_symlink() {
                path.is_dir()
            } else {
                file_type.is_dir()
            };
            if is_dir {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if name.is_empty() {
                continue;
            }
            let path_str = path.to_string_lossy().into_owned();
            let key = normalize_entry_key(&path_str);
            if !seen.insert(key.clone()) {
                continue;
            }
            let mut file_key = String::new();
            normalize_file_name_key_into(&mut file_key, &path_str);
            candidates.push(PathCandidate {
                entry: AppEntry {
                    name,
                    target_path: path_str,
                    is_folder: false,
                },
                key,
                file_key,
            });
        }
    }

    candidates
}

/// [`reject_existing`] の 1 ワーカーぶんの作業領域。
///
/// 確保をウォームアップして使い回す（`normalize_entry_key_into` の doc と同じ形）。
/// **生パスと正規化キーは別の変数に持つ。** 1 本を `mem::take` で貸し借りする形も書けるが、
/// `take` は容量 0 の `String` を置き去りにする。すると、プレフィルタを通るたびに
/// `normalize_entry_key_into` が確保し直し、使い回しが消える。
#[derive(Default)]
struct RejectScratch {
    file_buf: String,
    seg_buf: String,
    raw_buf: String,
    norm_buf: String,
    /// 落とす候補の添字（重複しうる。呼び出し側がフラグへ畳む）。
    rejected: Vec<usize>,
}

impl RejectScratch {
    fn visit<N: TreeNodes + ?Sized>(
        &mut self,
        existing: &N,
        by_file_key: &FxHashMap<&str, Vec<usize>>,
        candidates: &[PathCandidate],
        i: usize,
    ) {
        // **プレフィルタはフルパスを組み立てない。** ツリーでは末尾成分が `name` + 拡張子で直接取れるので、
        // 全件で走っても根まで辿る必要が無い（`crate::index_tree::file_key_into`）。
        file_key_into(existing, &mut self.file_buf, &mut self.seg_buf, i);
        let Some(idxs) = by_file_key.get(self.file_buf.as_str()) else {
            return;
        };
        // **プレフィルタを通った分だけフルパスを組み立てる。** 通るのは PATH 上の実行ファイルと
        // 同名のエントリだけなので、組み立ては全件ではなくその数に比例する。
        raw_path_into(existing, &mut self.raw_buf, i);
        normalize_entry_key_into(&mut self.norm_buf, &self.raw_buf);
        for &c in idxs {
            if candidates[c].key == self.norm_buf {
                self.rejected.push(c);
            }
        }
    }
}

/// `existing_entries` に既にある候補を落とし、残りを**列挙順のまま**返す。
///
/// **問いを反転させてある**（反復 9）。かつては既存エントリ全件の正規化キーを `HashSet`
/// へ積んでから候補を引いていた——**全件を積んで少数を照合する**比率であり、区間のほとんど
/// がその積み上げだった。候補側に小さな索引を作り、既存エントリは**ファイル名だけ**をふるいに
/// 掛けて素通しする形にすると、全件ぶんの `String` 確保が消える。プレフィルタを抜けた少数だけが
/// フルパスの正規化キーまで進む。
///
/// 実測値は `PERFORMANCE.md`「採用: PATH スキャンの問いを反転（確保 314,395 → 2,066・反復 9）」を
/// 正本とする（ここには写さない——数値は次の反復で動き、写しは片方だけ更新されて残る）。
/// プレフィルタが偽陰性を出さない根拠は [`normalize_file_name_key_into`] の doc。
fn reject_existing<N: TreeNodes + Sync + ?Sized>(
    candidates: Vec<PathCandidate>,
    existing: &N,
) -> Vec<AppEntry> {
    // **候補が無ければ既存エントリを 1 件も見ない。** この関数のコストは丸ごと下の走査に
    // あるので、外すと PATH に実行ファイルを持たないユーザーで全件ぶんのプレフィルタが戻る。
    if candidates.is_empty() {
        return Vec::new();
    }

    // ファイル名キー → 候補の添字（同名の候補が別ディレクトリに並びうるので複数持つ）。
    let mut by_file_key: FxHashMap<&str, Vec<usize>> =
        FxHashMap::with_capacity_and_hasher(candidates.len(), Default::default());
    for (i, c) in candidates.iter().enumerate() {
        by_file_key.entry(c.file_key.as_str()).or_default().push(i);
    }

    // **全件のプレフィルタは塊ごとに並列で回す。** 読みだけの純 CPU で、エントリどうしは独立している。
    // #1563 の後では、784k 件の起動で最大の区間だった（額は `PERFORMANCE.md`）。各ワーカーは、
    // 確保を使い回すバッファと落とす候補の添字だけを持ち、最後に繋ぐ。落とす集合は走る順序に依らない。
    let rejected_idxs: Vec<usize> = (0..existing.node_count())
        .into_par_iter()
        .fold(RejectScratch::default, |mut s, i| {
            s.visit(existing, &by_file_key, &candidates, i);
            s
        })
        .map(|s| s.rejected)
        .reduce(Vec::new, |mut a, mut b| {
            a.append(&mut b);
            a
        });
    let mut rejected = vec![false; candidates.len()];
    for i in rejected_idxs {
        rejected[i] = true;
    }

    // **`zip` で対応を構造にする。** 外部イテレータで駆動する `retain` でも同じ結果になるが、
    // それは「`retain` が要素を元の順に 1 回ずつ訪れる」という約束への暗黙の依存になる。
    //
    // **長さの一致を保証しているのは `zip` ではない**——`Zip` は短い方で黙って止まる。
    // 保証しているのは上の `vec![false; candidates.len()]` が同じ関数の同じ式で長さを
    // 決めていることと、`by_file_key` が `candidates` を `&str` で借りているために
    // **その借用が死ぬ（＝この `into_iter()`）まで `candidates` を変える経路が構築できない**
    // ことである。ずれを借用検査が作れなくしているので、実行時の assert は置かない
    // ——コンパイラが証明することを実行時に主張し直しても、守るものが増えない。
    candidates
        .into_iter()
        .zip(rejected)
        .filter(|(_, rejected)| !rejected)
        .map(|(c, _)| c.entry)
        .collect()
}

/// セミコロン区切りのパスリストからディレクトリを平坦スキャンし、
/// 既存エントリにない実行ファイルを返す。
///
/// `read_user_path` から分離することでテスト可能性を確保。列挙とプレフィルタの分担は
/// [`enumerate_path_candidates`] と [`reject_existing`] の doc を見ること。
#[cfg(test)]
pub(super) fn scan_path_dirs<N: TreeNodes + Sync + ?Sized>(
    path_list: &str,
    existing: &N,
    show_hidden_system: bool,
) -> Vec<AppEntry> {
    reject_existing(
        enumerate_path_candidates(path_list, show_hidden_system),
        existing,
    )
}

/// PATH の列挙の結果（既存の索引との照合の前）。中身は private で、照合
/// （`IndexMaterial::reject_path_candidates`）にしか渡せない。
#[derive(Default)]
pub struct PathCandidates(Vec<PathCandidate>);

/// ユーザー PATH のディレクトリを平坦に列挙する（`IndexMaterial::scan_path_env` の前半・
/// 既存の索引に依らない）。
///
/// - レジストリ `HKCU\Environment\Path` から読み取る（システム PATH を含まない）
/// - `REG_EXPAND_SZ` の環境変数は展開済み
/// - 再帰スキャンなし（PATH ディレクトリの直下のみ）
/// - 対象拡張子: .exe / .bat / .cmd / .com（正本は `enumerate_path_candidates` の `path_exts`）
/// - PATH ディレクトリ間での重複も排除する
///
/// **既存の索引を読まないので、索引のロードと並行して走らせてよい**（起動の経路が別スレッドで
/// 先に始める・#1563）。照合は [`reject_path_candidates_over`] が行う。
pub fn enumerate_path_env(show_hidden_system: bool) -> PathCandidates {
    match read_user_path() {
        Some(p) if !p.is_empty() => {
            PathCandidates(enumerate_path_candidates(&p, show_hidden_system))
        }
        _ => PathCandidates::default(),
    }
}

/// 列挙した候補から、既存の索引に在るものを落とす（`IndexMaterial::scan_path_env` の後半・
/// 同一パスの判定は `normalize_entry_key`）。
pub(crate) fn reject_path_candidates_over<N: TreeNodes + Sync + ?Sized>(
    candidates: PathCandidates,
    existing: &N,
) -> Vec<AppEntry> {
    reject_existing(candidates.0, existing)
}
