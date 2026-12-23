use super::*;
use crate::config::ScanPath;
use crate::index_tree::IndexTree;
use crate::indexer::test_support::temp_dir;
use crate::indexer::{scan_all, sort_entries_canonical};
use crate::search::SearchEngine;
use std::fs;
use std::sync::atomic::AtomicUsize;

fn scan_path(path: &Path, extensions: &[&str], include_folders: bool) -> ScanPath {
    ScanPath {
        path: path.to_string_lossy().into_owned(),
        extensions: extensions.iter().map(|e| (*e).to_string()).collect(),
        include_folders,
    }
}

fn name(value: &str) -> ExcludeRule {
    ExcludeRule::Name(value.to_string())
}

fn path(value: &Path) -> ExcludeRule {
    ExcludeRule::Path(value.to_string_lossy().into_owned())
}

fn scan(roots: &[ScanPath], exclude: &[ExcludeRule]) -> Vec<AppEntry> {
    let target = ScanTarget {
        scan: roots,
        exclude,
        show_hidden_system: true,
    };
    let mut entries = scan_all(target, &AtomicUsize::new(0));
    sort_entries_canonical(&mut entries);
    entries
}

fn write(file: &Path) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "").unwrap();
}

/// 走査した結果の減り方と、事前の件数を比べる。走査は実際のファイルに対して行う。
///
/// 材料は、所有のエントリと、製品が読む列ファイルの形の両方で組む。
#[track_caller]
fn assert_matches_rescan(roots: &[ScanPath], rules: &[ExcludeRule]) -> usize {
    let before = scan(roots, &[]);
    let removed = before.len() - scan(roots, rules).len();
    let target = ScanTarget::without_exclusions(roots, true);

    let preview = ExcludePreview::from_entries(target, &before);
    assert_eq!(preview.total(), before.len());
    assert_eq!(preview.count(rules), removed, "{rules:?}");

    let engine =
        SearchEngine::from_material(IndexMaterial::from_tree(IndexTree::build(before)), false);
    let preview = ExcludePreview::from_material(target, &IndexMaterial::prepared(engine));
    assert_eq!(preview.count(rules), removed, "列ファイルの形: {rules:?}");
    removed
}

/// 共通の fixture。`a b` は、パス順で `a` とその中身の間に割り込む名前である。
fn make_tree(tag: &str) -> std::path::PathBuf {
    let dir = temp_dir(tag);
    for file in [
        "top.exe",
        "a\\one.exe",
        "a\\Cache\\two.exe",
        "a\\Cache\\deep\\three.exe",
        "a\\Cache\\deep\\note.txt",
        "a b\\four.exe",
        "a b\\cache2\\five.exe",
        "b\\cache\\six.exe",
        "b\\\u{30AC}\u{30A4}\u{30C9}\\seven.exe",
        "b\\\u{30AC}\u{30A4}\u{30C9}\\note.txt",
    ] {
        write(&dir.join(file));
    }
    dir
}

#[test]
fn a_count_equals_what_a_rescan_drops() {
    let dir = make_tree("exclude_preview_rescan");
    for include_folders in [true, false] {
        let roots = [scan_path(&dir, &[".exe"], include_folders)];
        let check = |rules: &[ExcludeRule]| assert_matches_rescan(&roots, rules);
        assert!(check(&[name("cache")]) > 0);
        assert!(check(&[name("CACHE*")]) > check(&[name("cache")]));
        assert!(check(&[path(&dir.join("a"))]) > 0);
        // 重なる除外は二重に数えない。
        let overlapping = [name("cache"), path(&dir.join("a")), name("deep")];
        assert!(
            check(&overlapping)
                < overlapping
                    .iter()
                    .map(|r| check(std::slice::from_ref(r)))
                    .sum()
        );
        // 分解した濁点でも当たる。
        assert!(check(&[name("\u{30AB}\u{3099}\u{30A4}\u{30C8}\u{3099}")]) > 0);
        assert_eq!(check(&[name("nothing")]), 0);
        // 根そのものと、その祖先には当てない。
        assert_eq!(check(&[path(&dir), path(dir.parent().unwrap())]), 0);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nested_roots_keep_what_the_inner_root_still_lists() {
    let dir = make_tree("exclude_preview_nested");
    // 内側の根は、綴り（大文字小文字と区切り）も、拾う拡張子も、外側と違う。
    let inner = dir.join("a\\Cache").to_string_lossy().to_uppercase();
    let inner = std::path::PathBuf::from(inner.replace('\\', "/"));
    for inner_first in [false, true] {
        for (inner_ext, inner_folders) in [(".exe", false), (".txt", false), (".txt", true)] {
            let mut roots = vec![
                scan_path(&dir, &[".exe"], true),
                scan_path(&inner, &[inner_ext], inner_folders),
            ];
            if inner_first {
                roots.reverse();
            }
            for rule in [
                name("cache"),
                name("deep"),
                path(&dir.join("a")),
                path(&inner),
            ] {
                assert_matches_rescan(&roots, &[rule]);
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

fn entry(path: String, is_folder: bool) -> AppEntry {
    AppEntry {
        name: String::new(),
        target_path: path,
        is_folder,
    }
}

fn files(dir: &str, extension: &str, n: usize) -> Vec<AppEntry> {
    (0..n)
        .map(|i| entry(format!("{dir}\\f{i}.{extension}"), false))
        .collect()
}

fn heavy_paths(preview: &ExcludePreview) -> Vec<(String, usize, usize)> {
    preview
        .heavy_folders()
        .into_iter()
        .map(|h| (h.path.value().to_string(), h.by_path, h.by_name))
        .collect()
}

#[test]
fn heavy_folders_name_the_folder_that_holds_the_entries_not_its_ancestors() {
    let roots = [scan_path(Path::new("C:\\"), &[".exe"], true)];
    let mut entries = files("C:\\Users\\f\\big", "exe", HEAVY_MIN_ENTRIES * 3);
    entries.extend(files("C:\\Users\\f", "exe", HEAVY_MIN_ENTRIES));
    entries.extend(files("C:\\Other\\big", "exe", HEAVY_MIN_ENTRIES * 2));
    entries.extend(files("C:\\small", "exe", HEAVY_MIN_ENTRIES - 1));
    // 細かく散った中身は、それを束ねるフォルダとして出る。
    for i in 0..HEAVY_MIN_ENTRIES {
        entries.push(entry(format!("C:\\Store\\p{i}\\x.exe"), false));
    }
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    let m = HEAVY_MIN_ENTRIES;
    assert_eq!(
        heavy_paths(&preview),
        [
            ("C:\\Users\\f\\big".to_string(), m * 3, m * 5),
            ("C:\\Other\\big".to_string(), m * 2, m * 5),
            ("C:\\Store".to_string(), m, m),
        ]
    );
}

#[test]
fn heavy_folders_merge_a_folder_listed_by_overlapping_roots() {
    let roots = [
        scan_path(Path::new("C:\\"), &[".exe"], false),
        scan_path(Path::new("c:/data/"), &[".txt"], false),
    ];
    // どちらの根の分だけでも下限に届かない。
    let half = HEAVY_MIN_ENTRIES / 2;
    let mut entries = files("C:\\Data\\x", "exe", half);
    entries.extend(files("C:\\Data\\x", "txt", half));
    // 根そのものは出さない。
    entries.extend(files("C:\\Data", "txt", HEAVY_MIN_ENTRIES * 2));
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    assert_eq!(
        heavy_paths(&preview),
        [("c:\\data\\x".to_string(), half * 2, half * 2)]
    );
}

#[test]
fn heavy_folders_keep_a_unc_path_usable_as_an_exclusion() {
    let roots = [scan_path(Path::new("\\\\srv\\share\\"), &[".exe"], false)];
    let entries = files("\\\\srv\\share\\big", "exe", HEAVY_MIN_ENTRIES);
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    let m = HEAVY_MIN_ENTRIES;
    assert_eq!(
        heavy_paths(&preview),
        [("\\\\srv\\share\\big".to_string(), m, m)]
    );
}

#[test]
fn heavy_folders_are_capped_and_ordered_by_count() {
    let roots = [scan_path(Path::new("C:\\"), &[".exe"], false)];
    let mut entries = Vec::new();
    for i in 0..HEAVY_MAX_FOLDERS + 5 {
        entries.extend(files(
            &format!("C:\\d{i}"),
            "exe",
            HEAVY_MIN_ENTRIES * 2 + i,
        ));
    }
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    let counts: Vec<usize> = heavy_paths(&preview)
        .into_iter()
        .map(|(_, n, _)| n)
        .collect();
    let largest = HEAVY_MIN_ENTRIES * 2 + HEAVY_MAX_FOLDERS + 4;
    let expected: Vec<usize> = (0..HEAVY_MAX_FOLDERS).map(|i| largest - i).collect();
    assert_eq!(counts, expected);
}

#[test]
fn heavy_folders_show_the_parent_of_children_that_did_not_fit() {
    let roots = [scan_path(Path::new("C:\\"), &[".exe"], false)];
    let mut entries = Vec::new();
    for i in 0..HEAVY_MAX_FOLDERS * 3 {
        entries.extend(files(
            &format!("C:\\Store\\d{i}"),
            "exe",
            HEAVY_MIN_ENTRIES * 2,
        ));
    }
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    // 親が出れば、その 1 割に満たない子は要らない。
    let all = entries.len();
    assert_eq!(heavy_paths(&preview), [("C:\\Store".to_string(), all, all)]);
}

#[test]
fn heavy_folders_are_measured_by_what_the_exclusion_drops_around_an_inner_root() {
    let roots = [
        scan_path(Path::new("C:\\"), &[".exe"], false),
        scan_path(Path::new("C:\\P\\F\\R"), &[".exe"], false),
    ];
    let heavy = |around: &[(&str, usize)]| {
        let mut entries = files("C:\\P\\F\\R", "exe", HEAVY_MIN_ENTRIES * 10);
        for &(dir, n) in around {
            entries.extend(files(dir, "exe", n));
        }
        let target = ScanTarget::without_exclusions(&roots, true);
        heavy_paths(&ExcludePreview::from_entries(target, &entries))
    };
    let below = HEAVY_MIN_ENTRIES - 10;
    // 内側の根の分は外れないので、下限に届かない。
    assert_eq!(heavy(&[("C:\\P\\F", below)]), []);
    // 出なかった子が、親を隠さない。
    assert_eq!(
        heavy(&[("C:\\P\\F", below), ("C:\\P\\G", below)]),
        [("C:\\P".to_string(), below * 2, below * 2)]
    );
}

#[test]
fn heavy_folders_show_a_folder_whose_larger_part_is_an_inner_root() {
    let roots = [
        scan_path(Path::new("C:\\"), &[".exe"], false),
        scan_path(Path::new("C:\\P\\R"), &[".exe"], false),
    ];
    let m = HEAVY_MIN_ENTRIES;
    let mut entries = files("C:\\P\\R", "exe", m * 10);
    entries.extend(files("C:\\P", "exe", m * 4));
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    assert_eq!(heavy_paths(&preview), [("C:\\P".to_string(), m * 4, m * 4)]);
}

#[test]
fn heavy_folders_leave_out_a_root_even_when_an_outer_root_lists_its_entries() {
    let roots = [
        scan_path(Path::new("C:\\"), &[".exe"], false),
        scan_path(Path::new("C:\\R"), &[".txt"], false),
    ];
    let entries = files("C:\\R", "exe", HEAVY_MIN_ENTRIES);
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    // 外側の根の分は `path:C:\R` で外れる。それでも、対象に登録したフォルダは候補にしない。
    assert_eq!(preview.count(&[path(Path::new("C:\\R"))]), entries.len());
    assert_eq!(heavy_paths(&preview), []);
}

#[test]
fn heavy_folders_leave_out_small_parts_of_a_shown_folder() {
    let roots = [scan_path(Path::new("C:\\"), &[".exe"], false)];
    let m = HEAVY_MIN_ENTRIES;
    let mut entries = files("C:\\Temp", "exe", m * 20);
    entries.extend(files("C:\\Temp\\small", "exe", m * 2));
    entries.extend(files("C:\\Temp\\large", "exe", m * 4));
    entries.extend(files("C:\\Temp\\target", "exe", m * 2));
    entries.extend(files("C:\\Elsewhere\\target", "exe", m * 3));
    let preview =
        ExcludePreview::from_entries(ScanTarget::without_exclusions(&roots, true), &entries);
    // `target` は `Temp` の 1 割に満たないが、名前で足すと 1 割を超える。
    assert_eq!(
        heavy_paths(&preview),
        [
            ("C:\\Temp".to_string(), m * 28, m * 28),
            ("C:\\Temp\\large".to_string(), m * 4, m * 4),
            ("C:\\Elsewhere\\target".to_string(), m * 3, m * 5),
            ("C:\\Temp\\target".to_string(), m * 2, m * 5),
        ]
    );
}
