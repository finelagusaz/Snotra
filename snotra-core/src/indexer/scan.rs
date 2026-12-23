//! スキャン対象の列挙・重複排除・走査結果の正準整列。
//!
//! **重複排除に払う代金は根ごとに決める**——役割を割り当てるのが [`root_roles`]、それを消費して
//! 採否を決めるのが [`Dedup::accept`] である。正規化キーの規則そのものは `super::keys` が持ち、
//! ここはその呼び出し側にすぎない（記録側と照合側が同じ関数を通ることがバイト一致の根拠）。
//!
//! **走査は専用のプールで並列に回し、重複排除はその後段で根ごとに当てる**（結線は
//! [`scan_all_with_threads`]）。

use rayon::prelude::*;
use std::fs::Metadata;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

use crate::config::{Config, ScanPath};
use crate::env_expand::{expand_env, long_path};
use crate::exclude::{self, ExcludeRule, PreparedName};

use super::AppEntry;
use super::keys::{normalize_entry_key, normalize_entry_key_into};

#[cfg(test)]
mod tests;

/// 2 つの**正規化済み**の根について、`a` が `b` の祖先か同一か。
///
/// **境界の 2 つの分岐を 1 本にまとめてはならない。** [`crate::config::normalize_scan_path_key`] は
/// ドライブ根だけ末尾 `\` を残す（`c:\` に対し `c:\tools`）。ドライブ根にも境界チェックを
/// 課すと `c:\\tools` を探して偽になり、非ドライブ根から外すと `c:\tools` が `c:\toolsextra`
/// を入れ子だと誤判定する。
fn is_ancestor_or_same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    b.len() > a.len() && b.starts_with(a) && (a.ends_with('\\') || b.as_bytes()[a.len()] == b'\\')
}

/// 2 つの正規化済みの根が重なるか（どちらが祖先でもよい）。
fn roots_overlap_pair(a: &str, b: &str) -> bool {
    is_ancestor_or_same(a, b) || is_ancestor_or_same(b, a)
}

/// 走査中の根の役割。**重複排除に払う代金を根ごとに決める。**
#[derive(Clone, Copy)]
struct RootRole {
    /// 先行する根と重なる → 既出かを照合する。
    check: bool,
    /// 後続の根と重なる → 自分のキーを積む。
    record: bool,
}

/// 根ごとに [`RootRole`] を決める。
///
/// **積むのは「後続の根と重なる」側だけである。** ツリーの走査は同じディレクトリを二度読まない
/// ので、あるエントリが二度現れるのは「根 `i` に入ったものが、後続の根 `j > i` の走査でも
/// 現れる」ときに限る。ゆえに根 `i` のキーを保持する必要があるのは後続に重なる根があるとき
/// だけで、**最後の根は（先行と重なっていても）照合するだけでよい**。
///
/// **額は根の順序に依存する。** 実運用点では最大の根 `C:\` が最後に来るため、その 30 万件が
/// 丸ごと「照合のみ」になる。**これは判定の欠陥ではない**——順序に対して述語は正しく、額だけが
/// 構成に依存する。**順序を並べ替えて額を取りに行ってはならない**: 重複排除は先勝ちであり
/// （[`Dedup::accept`]）、勝つ根が変われば索引の中身そのものが変わる——根ごとに
/// `extensions` / `include_folders` が違い、`target_path` は根の文字列へ連ねて組むので
/// 字面もその根のものになる。
///
/// **完全一致も重なりとして拾う。** `scan_all` は `dedup_scan_paths` を通さない配列も受け取る
/// （`src-tauri` の `icon_pipeline_cost_probe` が `Config::default_scan_paths()` を直接渡す）。
///
/// 根は一桁ゆえ全ペア走査で無料である。
///
/// **役割はツリーの深さではなく走査順の関数である。** ゆえに重複排除の検知器は、親の根が先・子の根が
/// 先の両順序を固定する（`scan_all_dedups_when_roots_are_nested` /
/// `scan_all_dedups_when_the_child_root_comes_first`）。
fn root_roles(scan_paths: &[ScanPath]) -> Vec<RootRole> {
    let keys: Vec<String> = scan_paths
        .iter()
        .map(|sp| crate::config::normalize_scan_path_key(&sp.path))
        .collect();
    (0..keys.len())
        .map(|i| RootRole {
            check: keys[..i].iter().any(|h| roots_overlap_pair(h, &keys[i])),
            record: keys[i + 1..]
                .iter()
                .any(|j| roots_overlap_pair(&keys[i], j)),
        })
        .collect()
}

/// 重複排除の状態。**集合・バッファ・根の役割を 1 つに束ねる**——別々に持つと、根を
/// 差し替える箇所で組を崩せてしまう。
struct Dedup {
    /// 重なる根が 1 つも無ければ `None`（この走査は重複排除を必要としない）。
    set: Option<std::collections::HashSet<String>>,
    /// 照合だけの根で使い回す正規化キーのバッファ。**確保を走査あたり 1 回に抑える。**
    buf: String,
    /// いま当てている根の役割。[`scan_all_with_threads`] のループが根ごとに差し替える。
    role: RootRole,
}

impl Dedup {
    /// このエントリを採用してよいか。
    ///
    /// **`record` が偽の根で `normalize_entry_key` を呼ばないことが本設計の全部である**
    /// ——実運用点では最大の根がこちらへ回り、30 万件ぶんの `String` 確保が消える。
    /// 照合は [`normalize_entry_key_into`] で 1 本のバッファへ詰め直し、`HashSet<String>` を
    /// `&str` で引く（`Borrow<str>`）。**記録側と照合側が同じ関数を通ることがバイト一致の
    /// 根拠である**——別実装を書き起こしてはならない。
    ///
    /// **この関数の照合分岐で確保が戻る退行は、CI では検出されない。** 走査結果が同じままなので
    /// 挙動テストにも `root_roles` の単体テストにも映らず、`tests/memory_footprint.rs` の確保
    /// 回数（`#[ignore]` の手動計測）だけが見る。`scan_all_with_threads` の結線の退行も同じである。確保の側で
    /// CI が守るのは、役割の割り当て（`root_roles_over_the_real_shape_leave_the_largest_root_inert`）
    /// までである。
    fn accept(&mut self, path: &str) -> bool {
        let Some(set) = self.set.as_mut() else {
            return true;
        };
        match (self.role.check, self.role.record) {
            // 積む根は insert が照合を兼ねる(既出なら false が返る)。
            (_, true) => set.insert(normalize_entry_key(path)),
            (true, false) => {
                normalize_entry_key_into(&mut self.buf, path);
                !set.contains(self.buf.as_str())
            }
            (false, false) => true,
        }
    }
}

/// 走査対象: 根の一覧・除外・隠し/システム項目の表示。走査（[`scan_all`]）と、`index.bin` の
/// `config_hash`（`cache.rs` の `compute_config_hash`）が同じこの組を読む。
///
/// **設定から組むときは [`ScanTarget::from_config`] を通す。** 除外を渡し忘れると、走査の結果は
/// 黙って除外の無いものになり、`config_hash` も合わない（実 `index.bin` を読むテストは理由つきで
/// スキップされ、製品は毎回走査する）。
#[derive(Debug, Clone, Copy)]
pub struct ScanTarget<'a> {
    pub scan: &'a [ScanPath],
    pub exclude: &'a [ExcludeRule],
    pub show_hidden_system: bool,
}

impl<'a> ScanTarget<'a> {
    pub fn from_config(config: &'a Config) -> Self {
        Self {
            scan: &config.paths.scan,
            exclude: &config.paths.exclude,
            show_hidden_system: config.search.show_hidden_system,
        }
    }

    /// 除外の無い走査対象（合成した根で走査するテストと計測用）。設定から組むなら
    /// [`ScanTarget::from_config`] を使う。
    pub fn without_exclusions(scan: &'a [ScanPath], show_hidden_system: bool) -> Self {
        Self {
            scan,
            exclude: &[],
            show_hidden_system,
        }
    }
}

/// 根 1 つに当てる除外（[`RootExclusions::for_root`] が根ごとに 1 回作る）。
pub(super) struct RootExclusions {
    /// `name:` の照合キー（[`PreparedName::matches`] に渡す）。
    names: Vec<String>,
    /// `path:` を根からの相対の成分に割って積んだ木。根より深い `path:` が無ければ `None`。
    tree: Option<ExcludeNode>,
}

/// `path:` の除外を根からの相対の成分で積んだ木の節。成分は名前の照合キー（[`PreparedName::key`]）。
#[derive(Default)]
pub(super) struct ExcludeNode {
    children: Vec<(String, ExcludeNode)>,
    /// この節のフォルダそのものが除外に当たる。
    terminal: bool,
}

impl ExcludeNode {
    fn insert<'s>(&mut self, mut components: impl Iterator<Item = &'s str>) {
        match components.next() {
            None => self.terminal = true,
            Some(c) => {
                let i = match self.children.iter().position(|(k, _)| k == c) {
                    Some(i) => i,
                    None => {
                        self.children.push((c.to_string(), ExcludeNode::default()));
                        self.children.len() - 1
                    }
                };
                self.children[i].1.insert(components);
            }
        }
    }

    fn child(&self, key: &str) -> Option<&ExcludeNode> {
        self.children.iter().find(|(k, _)| k == key).map(|(_, n)| n)
    }
}

impl RootExclusions {
    /// `root` の走査に当てる除外を作る。
    ///
    /// **登録された根そのものと、根より上を指す `path:` は当てない**（別の根の内側には及ばない・
    /// `SPEC.md`「3.1 インデックス対象」）。根のキーは `path:` と同じ関数列で作る——別の規則で作ると、
    /// 綴りの違う根（短縮名・大文字小文字）で、根より深い除外が黙って捨てられる。
    pub(super) fn for_root(root: &str, exclude: &[ExcludeRule]) -> Self {
        let mut names = Vec::new();
        let mut tree: Option<ExcludeNode> = None;
        let mut root_key: Option<String> = None;
        for rule in exclude {
            match rule {
                ExcludeRule::Name(_) => names.push(rule.match_key()),
                ExcludeRule::Path(v) => {
                    let expanded = long_path(&expand_env(v));
                    if !exclude::is_absolute_path(&expanded) {
                        continue; // 未定義の変数・相対パス: どのフォルダにも当たらない
                    }
                    let key = exclude::path_key(&expanded);
                    let root_key =
                        root_key.get_or_insert_with(|| exclude::path_key(&long_path(root)));
                    if key == *root_key || !is_ancestor_or_same(root_key, &key) {
                        continue;
                    }
                    let rel = key[root_key.len()..].trim_start_matches('\\');
                    tree.get_or_insert_with(ExcludeNode::default)
                        .insert(rel.split('\\').filter(|c| !c.is_empty()));
                }
            }
        }
        Self { names, tree }
    }

    /// 根そのものに対応する `path:` の木の節（[`Self::step`] に渡す最初の節）。
    pub(super) fn root_node(&self) -> Option<&ExcludeNode> {
        self.tree.as_ref()
    }

    /// `name` のフォルダへ降りるときの判定。返すのは、除外に当たるかと、その子で使う `path:` の木の節。
    /// `node` は親に対応する節である。
    ///
    /// 走査と、再走査の前に件数を数える側（`super::exclude_preview`）が同じここを通る。別に書くと、
    /// 見せた件数と実際に外れる件数が黙ってずれる。
    pub(super) fn step<'t>(
        &self,
        name: &str,
        node: Option<&'t ExcludeNode>,
    ) -> (bool, Option<&'t ExcludeNode>) {
        // 走査は全ディレクトリでここを通るので、当てる除外が無ければ名前を用意しない（確保も照合も払わない）。
        if self.names.is_empty() && node.is_none() {
            return (false, None);
        }
        let prepared = PreparedName::new(name);
        let child = node.and_then(|n| n.child(&prepared.key()));
        let excluded =
            child.is_some_and(|n| n.terminal) || self.names.iter().any(|k| prepared.matches(k));
        (excluded, child)
    }
}

/// 走査の専用プールのスレッド数の上限。根拠は `PERFORMANCE.md`「採用: 索引の走査を専用プールで fork-join の並列にする（#1455）」。
const SCAN_THREADS_MAX: usize = 8;

/// 全根を走査し、登録するエントリを返す。
///
/// **`dirs` には `read_dir` に成功したディレクトリの数を足していく**（根も 1 つと数える）。
/// 進捗の単位が登録件数ではなくフォルダ数なのは、登録 0 件で全体を走査する根が実在するから
/// である（`extensions` が空で `include_folders` が偽の根。所要の大半をそこが占めても件数は
/// 動かない）。読み手は走査と並行して別スレッドから読むので、加算は 1 ディレクトリにつき
/// `Relaxed` の 1 回だけにする（単調に増えるだけで、ほかの値との順序を運ばない）。
///
/// **走査は専用のプールで並列に回す。** 返す列と重複排除の勝者が 1 スレッドで歩いたときと同じになる
/// 理由と、グローバルなプールへ落ちる条件は、[`scan_all_with_threads`] の doc にある。
pub fn scan_all(target: ScanTarget<'_>, dirs: &AtomicUsize) -> Vec<AppEntry> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(SCAN_THREADS_MAX);
    scan_all_with_threads(target, dirs, threads)
}

/// [`scan_all`] の本体。スレッド数を外から決められるのは、テストが 1 本と複数本の結果を比べるためである。
///
/// **重複排除は、根を 1 つ歩き終えてから、その根の列へ順に当てる。** 並列の走査の中では集合に
/// 触れない。根の列は前順なので、根の中でも根をまたいでも、勝つのは 1 スレッドで歩いたときと
/// 同じエントリである（[`Dedup::accept`] は呼ばれた順だけで決まる）。
///
/// プールを建てられなければ、同じ走査をグローバルなプールで回す（結果は同じ）。
fn scan_all_with_threads(
    target: ScanTarget<'_>,
    dirs: &AtomicUsize,
    threads: usize,
) -> Vec<AppEntry> {
    let scan_paths = target.scan;
    let mut entries = Vec::new();
    let roles = root_roles(scan_paths);
    // **どの根も集合に触れないなら建てない**（根拠は [`root_roles`] の doc）。
    let needs_set = roles.iter().any(|r| r.check || r.record);
    let mut dedup = Dedup {
        set: needs_set.then(std::collections::HashSet::new),
        buf: String::new(),
        role: RootRole {
            check: false,
            record: false,
        },
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("snotra-scan-{i}"))
        .build()
        .ok();

    for (sp, role) in scan_paths.iter().zip(&roles) {
        dedup.role = *role;
        let ext_set = build_extension_list(&sp.extensions);
        let exclusions = RootExclusions::for_root(&sp.path, target.exclude);
        let walk = Walk {
            extensions: &ext_set,
            include_folders: sp.include_folders,
            show_hidden_system: target.show_hidden_system,
            exclusions: &exclusions,
            dirs,
        };
        let run = || scan_directory(Path::new(&sp.path), exclusions.root_node(), &walk);
        let found = match &pool {
            Some(pool) => pool.install(run),
            None => run(),
        };
        entries.extend(found.into_iter().filter(|e| dedup.accept(&e.target_path)));
    }

    entries
}

/// 根 1 つの走査の間、変わらない入力。
struct Walk<'a> {
    extensions: &'a [String],
    include_folders: bool,
    show_hidden_system: bool,
    exclusions: &'a RootExclusions,
    dirs: &'a AtomicUsize,
}

/// ディレクトリ 1 つの中で、列挙順に見たエントリ。
enum Item<'a> {
    /// 登録するファイル。
    Leaf(AppEntry),
    /// 子フォルダ。`folder` はそのフォルダ自身を登録するとき（`include_folders`）だけ持つ。
    /// `descend` は降りるときだけ持つ（除外に当たったフォルダは `None`）。対の 2 つ目は、子で引き続き
    /// 当てる `path:` の木の節。
    Dir {
        folder: Option<AppEntry>,
        descend: Option<(PathBuf, Option<&'a ExcludeNode>)>,
    },
}

/// `dir` の下を歩き、登録するエントリを前順（pre-order）で返す: エントリを列挙順に並べ、
/// フォルダの直後にその中身を置く。
///
/// **列挙は 1 スレッドで終え、子フォルダだけを並列に降りる**（fork-join）。子の結果は列挙順に
/// 連結するので、返す列はスレッド数に依らない。重複排除はここでは当てない（[`scan_all_with_threads`]）。
///
/// **除外に当たった子フォルダには降りない**（項目は残す）。`node` は `dir` に対応する `path:` の木の
/// 節で、`None` のディレクトリでは木の判定に確保も照合も払わない。
fn scan_directory(dir: &Path, node: Option<&ExcludeNode>, walk: &Walk<'_>) -> Vec<AppEntry> {
    let Walk {
        extensions,
        include_folders,
        show_hidden_system,
        exclusions,
        dirs,
    } = *walk;
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    dirs.fetch_add(1, Ordering::Relaxed);

    let mut items = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };

        if !show_hidden_system && is_hidden_or_system(&meta) {
            continue;
        }

        if meta.is_dir() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let folder = if include_folders && !name.is_empty() {
                Some(AppEntry {
                    name: name.to_string(),
                    target_path: path.to_string_lossy().into_owned(),
                    is_folder: true,
                })
            } else {
                None
            };
            let (excluded, child_node) = exclusions.step(name, node);
            let descend = (!excluded).then_some((path, child_node));
            items.push(Item::Dir { folder, descend });
        } else {
            let ext = path.extension().and_then(|e| e.to_str());
            if ext.is_some_and(|e| matches_extension(extensions, e)) {
                let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if !name.is_empty() {
                    items.push(Item::Leaf(AppEntry {
                        name: name.to_string(),
                        target_path: path.to_string_lossy().into_owned(),
                        is_folder: false,
                    }));
                }
            }
        }
    }

    // 子の結果を `items` と同じ添字で持つ（`collect` は添字の順を保つ）。ファイルの位置は空の
    // `Vec`（確保しない）。
    let children: Vec<Vec<AppEntry>> = items
        .par_iter()
        .map(|item| match item {
            Item::Dir {
                descend: Some((path, child)),
                ..
            } => scan_directory(path, *child, walk),
            Item::Dir { descend: None, .. } | Item::Leaf(_) => Vec::new(),
        })
        .collect();

    let mut out = Vec::with_capacity(items.len() + children.iter().map(Vec::len).sum::<usize>());
    for (item, sub) in items.into_iter().zip(children) {
        match item {
            Item::Leaf(entry) => out.push(entry),
            Item::Dir { folder, .. } => {
                out.extend(folder);
                out.extend(sub);
            }
        }
    }
    out
}

/// エントリが hidden または system 属性を持つか判定する。
/// `folder.rs` の同名判定と逆極性の2重定義があったため、単一定義に統一（issue #437）。
/// `folder.rs::read_dir_entries` はこの関数をそのまま import して使う。
pub(crate) fn is_hidden_or_system(meta: &Metadata) -> bool {
    let attrs = meta.file_attributes();
    let hidden = (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0;
    let system = (attrs & FILE_ATTRIBUTE_SYSTEM.0) != 0;
    hidden || system
}

pub(super) fn build_extension_list(extensions: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = extensions
        .iter()
        .map(|ext| ext.trim_start_matches('.'))
        .filter(|ext| !ext.is_empty())
        .map(|ext| ext.to_ascii_lowercase())
        .collect();
    normalized.sort_unstable();
    normalized.dedup();
    normalized
}

pub(super) fn matches_extension(extensions: &[String], ext: &str) -> bool {
    extensions
        .binary_search_by(|candidate| compare_ascii_lower(candidate.as_str(), ext))
        .is_ok()
}

fn compare_ascii_lower(lower: &str, raw: &str) -> std::cmp::Ordering {
    for (a, b) in lower.bytes().zip(raw.bytes()) {
        let b_lower = b.to_ascii_lowercase();
        match a.cmp(&b_lower) {
            std::cmp::Ordering::Equal => {}
            ord => return ord,
        }
    }
    lower.len().cmp(&raw.len())
}

/// 正準の並び。**ツリーの形をこの順序が決める**ので、ツリーを建てる者は必ずここを通すこと
/// （写しを書くと、写した側だけが旧い並びでツリーを建てて緑を返す）。
///
/// **`save_cache_sorted(_in)` を呼ぶ側は直前にここを通す契約である。** 親の解決は整列済みを
/// 前提に `target_path` を二分探索するので（[`crate::index_tree`] の `resolve_one`）、崩すと
/// 親が解決されないままツリーが平たくなり、接頭辞共有で削ったフルパスが `table` へ実体で戻る。
/// **症状は「`index.bin` が太る」だけで検索結果は正しいまま**ゆえ、挙動テストでは検出されない。
pub(crate) fn sort_entries_canonical(entries: &mut [AppEntry]) {
    entries.sort_by(|a, b| {
        a.target_path
            .cmp(&b.target_path)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.is_folder.cmp(&b.is_folder))
    });
}
