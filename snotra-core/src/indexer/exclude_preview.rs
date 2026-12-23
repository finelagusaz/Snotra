//! 再走査する前に、除外が今の索引から外す件数を数える（`SPEC.md` §7.2 の「除外」）。
//!
//! 索引は除外に当たったフォルダの中を持たないので、**数えられるのは、その索引を作った設定にまだ無い
//! 除外だけである**。反映済みの除外を渡すと 0 件になる——「効いていない」ではなく「数えられない」なので、
//! 見せる側で分ける。
//!
//! 除外の当て方は走査と同じ [`RootExclusions::step`] を通す。

use std::collections::HashMap;
use std::path::Path;

use super::scan::{ExcludeNode, RootExclusions, build_extension_list, matches_extension};
use super::{AppEntry, IndexMaterial, ScanTarget, load_cached_material};
use crate::exclude::{ExcludeKind, ExcludeRule, PreparedName};

#[cfg(test)]
mod tests;

/// 件数の多いフォルダとして出す下限（索引の総件数に対する割合の逆数）。
const HEAVY_SHARE_DIVISOR: usize = 100;
/// 小さな索引で、数件のフォルダを並べないための下限。
const HEAVY_MIN_ENTRIES: usize = 100;
/// 出ている祖先の件数に対する割合の逆数。これに満たない子孫は出さない。
const HEAVY_NESTED_DIVISOR: usize = 10;
/// 出す行数の上限。
const HEAVY_MAX_FOLDERS: usize = 20;

/// 木の上端（フォルダではない）。ドライブや UNC のサーバー名がこの子になる。
const TOP: u32 = 0;
/// [`Folder::first_child`] と [`Folder::next_sibling`] の「無い」。`TOP` は誰の子でもない。
const NONE: u32 = TOP;

/// 索引の件数をフォルダごとに持つ木。索引そのものは持たない。
///
/// 木は根をまたいで 1 本にする。根ごとに分けると、重なる根で同じフォルダが別の行に割れる。
pub struct ExcludePreview {
    /// 親は子より必ず前にある。
    folders: Vec<Folder>,
    /// `folders[i]` の直下の件数は `piles[pile_offsets[i]..pile_offsets[i + 1]]`。
    pile_offsets: Vec<u32>,
    piles: Vec<Pile>,
    roots: Vec<Root>,
    total: usize,
}

struct Folder {
    parent: u32,
    first_child: u32,
    next_sibling: u32,
    name: Box<str>,
}

/// あるフォルダの直下にある項目のうち、根 `root` で数えるものの件数。
struct Pile {
    root: u32,
    count: u32,
}

struct Root {
    path: String,
    folder: u32,
}

/// 件数の多いフォルダ 1 つ。件数は、その除外だけを足したときに外れる数である。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeavyFolder {
    pub path: ExcludeRule,
    pub by_path: usize,
    pub name: ExcludeRule,
    pub by_name: usize,
}

impl ExcludePreview {
    /// `target` で作った索引（`index.bin`）を読んで組む。索引が無い・読めない・別の設定で作られた
    /// ときは `None`。走査も書き込みもしない。
    ///
    /// 読んだ索引は返る前に手放す——メモリマップを持ち続けると、本体が `index.bin` を置き換えるのを
    /// 妨げうる。
    pub fn load(target: ScanTarget<'_>) -> Option<Self> {
        load_cached_material(target).map(|material| Self::from_material(target, &material))
    }

    fn from_material(target: ScanTarget<'_>, material: &IndexMaterial) -> Self {
        let mut builder = Builder::new(target);
        material.for_each_entry(|path, is_folder| builder.add(path, is_folder));
        builder.finish()
    }

    /// `target` を走査した結果から組む。
    pub fn from_entries(target: ScanTarget<'_>, entries: &[AppEntry]) -> Self {
        let mut builder = Builder::new(target);
        for entry in entries {
            builder.add(&entry.target_path, entry.is_folder);
        }
        builder.finish()
    }

    /// 索引の総件数。
    pub fn total(&self) -> usize {
        self.total
    }

    /// `rules` をまとめて足したときに外れる件数。重なる除外を二重には数えない。
    ///
    /// `path:` の環境変数の展開と短縮名の解決を通るので、UI のスレッドで呼ばない。
    pub fn count(&self, rules: &[ExcludeRule]) -> usize {
        self.roots
            .iter()
            .enumerate()
            .map(|(i, root)| {
                let exclusions = RootExclusions::for_root(&root.path, rules);
                self.count_under_root(i as u32, root.folder, &exclusions)
            })
            .sum()
    }

    fn count_under_root(&self, root: u32, folder: u32, exclusions: &RootExclusions) -> usize {
        let mut count = 0;
        // 対の 2 つ目は、除外の中にいれば `None`、外にいれば `path:` の木の節。
        let mut stack: Vec<(u32, Option<Option<&ExcludeNode>>)> =
            vec![(folder, Some(exclusions.root_node()))];
        while let Some((folder, outside)) = stack.pop() {
            if outside.is_none() {
                count += self.pile(folder, root);
            }
            for child in self.children(folder) {
                let state = outside.and_then(|node| {
                    let (excluded, next) =
                        exclusions.step(&self.folders[child as usize].name, node);
                    (!excluded).then_some(next)
                });
                stack.push((child, state));
            }
        }
        count
    }

    fn piles(&self, folder: u32) -> &[Pile] {
        let i = folder as usize;
        &self.piles[self.pile_offsets[i] as usize..self.pile_offsets[i + 1] as usize]
    }

    fn pile(&self, folder: u32, root: u32) -> usize {
        self.piles(folder)
            .iter()
            .find(|p| p.root == root)
            .map_or(0, |p| p.count as usize)
    }

    fn children(&self, folder: u32) -> impl Iterator<Item = u32> + '_ {
        let some = |i: u32| (i != NONE).then_some(i);
        std::iter::successors(some(self.folders[folder as usize].first_child), move |&i| {
            some(self.folders[i as usize].next_sibling)
        })
    }

    /// 件数の多いフォルダを、`path:` で外れる件数の多い順に返す。
    ///
    /// 件数だけで並べると上位は `C:\Users` のような祖先で埋まる。選んだ子孫の分を引いた残りが、総件数の
    /// 一定の割合以上で、かつ自分の件数の半分以上のフォルダだけを選ぶ。
    ///
    /// それでも、大きなフォルダと、その細かい中身の両方が残りうる。祖先に対して小さい子孫は落とす。
    ///
    /// [`Self::count`] を候補の数だけ呼ぶので、UI のスレッドで呼ばない。
    pub fn heavy_folders(&self) -> Vec<HeavyFolder> {
        let threshold = (self.total / HEAVY_SHARE_DIVISOR).max(HEAVY_MIN_ENTRIES);
        let mut measured: HashMap<u32, Option<HeavyFolder>> = HashMap::new();
        // 出さないと決めたフォルダ。親の残りから引いたままにすると、出ない子が親を隠すので、
        // 増えるたびに選び直す。
        let mut rejected = vec![false; self.folders.len()];
        loop {
            let mut heavy: Vec<(u32, HeavyFolder)> = Vec::new();
            let mut settled = true;
            for folder in self.heavy_candidates(threshold, &rejected) {
                let row = measured
                    .entry(folder)
                    .or_insert_with(|| self.heavy_folder(folder));
                // 内側に別の根があるフォルダは、その根の分が外れずに下限を割りうる。
                match row {
                    Some(row) if row.by_path >= threshold => heavy.push((folder, row.clone())),
                    _ => {
                        rejected[folder as usize] = true;
                        settled = false;
                    }
                }
            }
            // 祖先を足せば済むものを並べない。名前で足すと祖先の外でも多く外れるものは残す。
            let shown: HashMap<u32, usize> = heavy.iter().map(|(f, r)| (*f, r.by_path)).collect();
            for (folder, row) in &heavy {
                let drops = row.by_path.max(row.by_name);
                let minor = self.ancestors(*folder).any(|a| {
                    shown
                        .get(&a)
                        .is_some_and(|&n| drops.saturating_mul(HEAVY_NESTED_DIVISOR) < n)
                });
                if minor {
                    rejected[*folder as usize] = true;
                    settled = false;
                }
            }
            if !settled {
                continue;
            }
            heavy.sort_by(|(_, a), (_, b)| {
                b.by_path
                    .cmp(&a.by_path)
                    .then_with(|| a.path.value().cmp(b.path.value()))
            });
            if heavy.len() <= HEAVY_MAX_FOLDERS {
                return heavy.into_iter().map(|(_, row)| row).collect();
            }
            for (folder, _) in &heavy[HEAVY_MAX_FOLDERS..] {
                rejected[*folder as usize] = true;
            }
        }
    }

    fn ancestors(&self, folder: u32) -> impl Iterator<Item = u32> + '_ {
        let parent = |i: u32| (i != TOP).then(|| self.folders[i as usize].parent);
        std::iter::successors(parent(folder), move |&i| parent(i))
    }

    fn heavy_folder(&self, folder: u32) -> Option<HeavyFolder> {
        let path = ExcludeRule::new(ExcludeKind::Path, &self.display_path(folder)?).ok()?;
        let name = &self.folders[folder as usize].name;
        let name = ExcludeRule::new(ExcludeKind::Name, name).ok()?;
        Some(HeavyFolder {
            by_path: self.count(std::slice::from_ref(&path)),
            by_name: self.count(std::slice::from_ref(&name)),
            path,
            name,
        })
    }

    fn heavy_candidates(&self, threshold: usize, rejected: &[bool]) -> Vec<u32> {
        let n = self.folders.len();
        let mut is_root = vec![false; n];
        for root in &self.roots {
            is_root[root.folder as usize] = true;
        }
        // 親は子より前にあるので、前から見れば親の値が決まっている。
        let mut under_root = vec![false; n];
        for i in 1..n {
            let parent = self.folders[i].parent as usize;
            under_root[i] = under_root[parent] || is_root[parent];
        }
        let mut subtree: Vec<usize> = (0..n as u32)
            .map(|i| self.piles(i).iter().map(|p| p.count as usize).sum())
            .collect();
        let mut chosen_below = vec![0usize; n];
        let mut chosen = Vec::new();
        for i in (1..n).rev() {
            let own = subtree[i] - chosen_below[i];
            let choose = under_root[i]
                && !is_root[i]
                && !rejected[i]
                && own >= threshold
                && own * 2 >= subtree[i];
            if choose {
                chosen.push(i as u32);
                chosen_below[i] = subtree[i];
            }
            let parent = self.folders[i].parent as usize;
            subtree[parent] += subtree[i];
            chosen_below[parent] += chosen_below[i];
        }
        chosen
    }

    /// `folder` のパス。書き出しは根の綴りを使う（木の成分からは UNC の `\\` を戻せない）。
    fn display_path(&self, folder: u32) -> Option<String> {
        let mut names: Vec<&str> = Vec::new();
        let mut at = folder;
        loop {
            if let Some(root) = self.roots.iter().find(|r| r.folder == at) {
                let mut path = root.path.trim().replace('/', "\\");
                path.truncate(path.trim_end_matches('\\').len());
                for name in names.iter().rev() {
                    path.push('\\');
                    path.push_str(name);
                }
                return Some(path);
            }
            if at == TOP {
                return None;
            }
            let f = &self.folders[at as usize];
            names.push(&f.name);
            at = f.parent;
        }
    }
}

/// パスの成分。根は `/` で書けるので、両方の区切りで割る。
fn components(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/']).filter(|c| !c.is_empty())
}

/// 根が何を列挙するか（どの項目をその根で数えるかの判定）。
struct Listing {
    extensions: Vec<String>,
    include_folders: bool,
}

impl Listing {
    fn lists(&self, leaf: &str, is_folder: bool) -> bool {
        if is_folder {
            return self.include_folders;
        }
        Path::new(leaf)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches_extension(&self.extensions, e))
    }
}

struct Builder {
    folders: Vec<Folder>,
    /// (親, 名前の照合キー) から子を引く。
    index: HashMap<(u32, String), u32>,
    roots: Vec<Root>,
    listings: Vec<Listing>,
    /// 根のフォルダから、そこを指す根を引く。
    roots_at: HashMap<u32, Vec<u32>>,
    /// 項目ごとの (置くフォルダ, 数える根)。
    placed: Vec<(u32, u32)>,
    /// 直前の項目の、親フォルダまでの成分。索引はパス順なので、共通の先頭は引き直さない。
    trail: Vec<(String, u32)>,
    total: usize,
}

impl Builder {
    fn new(target: ScanTarget<'_>) -> Self {
        let mut builder = Self {
            folders: vec![Folder {
                parent: TOP,
                first_child: NONE,
                next_sibling: NONE,
                name: "".into(),
            }],
            index: HashMap::new(),
            roots: Vec::new(),
            listings: Vec::new(),
            roots_at: HashMap::new(),
            placed: Vec::new(),
            trail: Vec::new(),
            total: 0,
        };
        for (i, scan) in target.scan.iter().enumerate() {
            let folder =
                components(scan.path.trim()).fold(TOP, |parent, c| builder.child(parent, c));
            builder.roots_at.entry(folder).or_default().push(i as u32);
            builder.roots.push(Root {
                path: scan.path.clone(),
                folder,
            });
            builder.listings.push(Listing {
                extensions: build_extension_list(&scan.extensions),
                include_folders: scan.include_folders,
            });
        }
        builder
    }

    fn child(&mut self, parent: u32, name: &str) -> u32 {
        let key = (parent, PreparedName::new(name).key());
        if let Some(&found) = self.index.get(&key) {
            return found;
        }
        let id = self.folders.len() as u32;
        let next_sibling = std::mem::replace(&mut self.folders[parent as usize].first_child, id);
        self.folders.push(Folder {
            parent,
            first_child: NONE,
            next_sibling,
            name: name.into(),
        });
        self.index.insert(key, id);
        id
    }

    fn add(&mut self, path: &str, is_folder: bool) {
        self.total += 1;
        let mut parts = components(path).peekable();
        let mut depth = 0;
        let mut leaf = "";
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                leaf = part;
                break;
            }
            if self
                .trail
                .get(depth)
                .is_none_or(|(name, _)| name.as_str() != part)
            {
                self.trail.truncate(depth);
                let parent = self.trail.last().map_or(TOP, |&(_, id)| id);
                let id = self.child(parent, part);
                self.trail.push((part.to_string(), id));
            }
            depth += 1;
        }
        self.trail.truncate(depth);

        let Some(&(_, folder)) = self.trail.last() else {
            return;
        };
        // **列挙する根のうち最も深いものだけで数える。** 項目が外れるのは、列挙するどの根から見ても間の
        // フォルダが除外に当たるときで、最も深い根から見て当たることと同じである（当たったフォルダは、
        // それより浅い根から見ても間にある）。
        let root = self
            .trail
            .iter()
            .rev()
            .filter_map(|(_, id)| self.roots_at.get(id))
            .flatten()
            .copied()
            .find(|&root| self.listings[root as usize].lists(leaf, is_folder));
        if let Some(root) = root {
            self.placed.push((folder, root));
        }
    }

    fn finish(mut self) -> ExcludePreview {
        self.placed.sort_unstable();
        let mut pile_offsets = Vec::with_capacity(self.folders.len() + 1);
        let mut piles = Vec::new();
        pile_offsets.push(0);
        let mut rest = self.placed.as_slice();
        for folder in 0..self.folders.len() as u32 {
            while let Some(&(at, root)) = rest.first()
                && at == folder
            {
                let count = rest.partition_point(|&p| p <= (at, root));
                piles.push(Pile {
                    root,
                    count: count as u32,
                });
                rest = &rest[count..];
            }
            pile_offsets.push(piles.len() as u32);
        }
        ExcludePreview {
            folders: self.folders,
            pile_offsets,
            piles,
            roots: self.roots,
            total: self.total,
        }
    }
}
