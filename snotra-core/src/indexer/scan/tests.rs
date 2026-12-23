//! スキャン（根ごとの重複排除の役割・拡張子照合・フォルダ列挙・正準整列）のテスト。

use super::*;
use crate::indexer::test_support::temp_dir;
use std::fs;
use std::sync::atomic::AtomicUsize;

/// 除外なしで `dir` の下を歩く（`scan_directory` の入力を組む手間を 1 か所に寄せる）。
fn scan_dir_plain(
    dir: &Path,
    extensions: &[String],
    include_folders: bool,
    show_hidden_system: bool,
) -> Vec<AppEntry> {
    let dirs = AtomicUsize::new(0);
    let walk = Walk {
        extensions,
        include_folders,
        show_hidden_system,
        exclusions: &RootExclusions::for_root("", &[]),
        dirs: &dirs,
    };
    scan_directory(dir, None, &walk)
}

/// `.exe` だけを拾う最小の `ScanPath` を作る。[`root_roles`] の判定には、拡張子と `include_folders` は
/// **関与しない**（設計書 §2.2 の過剰近似）。
fn root(path: &str) -> ScanPath {
    ScanPath {
        path: path.to_string(),
        extensions: vec![".exe".to_string()],
        include_folders: false,
    }
}

/// **積むのは「後続の根と重なる」側である。** 重複が起きるのは先に入ったエントリが
/// 後の走査で再び現れるときだけなので、向きはこの 1 通りしかない。
#[test]
fn root_roles_records_on_the_earlier_root_and_checks_on_the_later() {
    let roles = root_roles(&[root("C:\\X"), root("C:\\X\\sub")]);
    assert_eq!((roles[0].check, roles[0].record), (false, true));
    assert_eq!((roles[1].check, roles[1].record), (true, false));
}

/// **順序が逆でも役割が入れ替わるだけで、重複排除は成立する。**
#[test]
fn root_roles_follow_the_order_not_the_depth() {
    let roles = root_roles(&[root("C:\\X\\sub"), root("C:\\X")]);
    assert_eq!((roles[0].check, roles[0].record), (false, true));
    assert_eq!((roles[1].check, roles[1].record), (true, false));
}

/// 実運用点の形（最大の根が最後に来る）。**ここで `C:\` が「照合のみ」になることが
/// この設計の全部である**——積まないので 30 万件ぶんの `String` 確保が消える。
#[test]
fn root_roles_over_the_real_shape_leave_the_largest_root_inert() {
    let roles = root_roles(&[
        root("C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs"),
        root("C:\\Users\\User\\Desktop"),
        root("C:\\"),
    ]);
    assert_eq!((roles[0].check, roles[0].record), (false, true));
    assert_eq!((roles[1].check, roles[1].record), (false, true));
    assert_eq!(
        (roles[2].check, roles[2].record),
        (true, false),
        "最大の根が積む側に回ると削減が消える"
    );
}

#[test]
fn root_roles_are_all_inert_when_nothing_overlaps() {
    let roles = root_roles(&[root("C:\\A"), root("D:\\B")]);
    assert!(roles.iter().all(|r| !r.check && !r.record));
}

#[test]
fn root_roles_treat_exact_duplicates_as_overlap() {
    let roles = root_roles(&[root("C:\\Tools"), root("c:/tools/")]);
    assert_eq!((roles[0].check, roles[0].record), (false, true));
    assert_eq!((roles[1].check, roles[1].record), (true, false));
}

/// **境界の 2 つの分岐を 1 本にまとめると、ここが落ちる**（`c:\tools` は `c:\toolsextra` の
/// 接頭辞だが、次の 1 バイトが `\` ではないので入れ子ではない）。
#[test]
fn root_roles_ignore_siblings_sharing_a_prefix() {
    let roles = root_roles(&[root("C:\\Tools"), root("C:\\ToolsExtra")]);
    assert!(roles.iter().all(|r| !r.check && !r.record));
}

#[test]
fn root_roles_empty_for_no_paths() {
    assert!(root_roles(&[]).is_empty());
}

/// **入れ子の根では重複排除が要る。** `dedup_scan_paths` は完全一致マージのみゆえ、
/// `X` と `X\sub` は両方とも残る（設計書 §1）。
#[test]
fn scan_all_dedups_when_roots_are_nested() {
    let dir = temp_dir("nested_roots");
    let sub = dir.join("sub");
    fs::create_dir_all(&sub).expect("create sub dir");
    fs::write(sub.join("tool.exe"), b"x").expect("write fixture");

    let scan = vec![
        ScanPath {
            path: dir.to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        },
        ScanPath {
            path: sub.to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        },
    ];
    let entries = scan_all(
        ScanTarget::without_exclusions(&scan, true),
        &AtomicUsize::new(0),
    );

    assert_eq!(
        entries.len(),
        1,
        "入れ子の根で同じファイルが二度入っている（重複排除が効いていない）"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// **`dirs` は `read_dir` に成功したディレクトリを根も含めて数え、登録件数とは独立である。**
///
/// 2 本目の根は `extensions` が空で `include_folders` が偽——登録は 0 件でも、走査したフォルダは
/// 数える（実運用点の `C:\` の根がこの形で、進捗の単位をフォルダ数にした理由である）。
/// 存在しない根は `read_dir` に失敗するので数えない。期待値は fixture のディレクトリの数え上げ
/// である: 根 `a` とその下の `sub` / `sub\deep`（3）、根 `b` とその下の `c` / `c\d`（3）。
#[test]
fn scan_all_counts_every_directory_it_reads_even_when_it_registers_nothing() {
    let dir = temp_dir("counts_dirs");
    let a = dir.join("a");
    let b = dir.join("b");
    fs::create_dir_all(a.join("sub").join("deep")).expect("create a tree");
    fs::create_dir_all(b.join("c").join("d")).expect("create b tree");
    fs::write(a.join("sub").join("tool.exe"), b"x").expect("write fixture");
    fs::write(b.join("c").join("ignored.exe"), b"x").expect("write fixture");

    let scan = vec![
        ScanPath {
            path: a.to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        },
        ScanPath {
            path: b.to_string_lossy().into_owned(),
            extensions: vec![],
            include_folders: false,
        },
        ScanPath {
            path: dir.join("missing").to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: true,
        },
    ];
    let dirs = AtomicUsize::new(0);
    let entries = scan_all(ScanTarget::without_exclusions(&scan, true), &dirs);

    assert_eq!(entries.len(), 1, "登録は根 a の tool.exe の 1 件だけのはず");
    assert_eq!(
        dirs.load(std::sync::atomic::Ordering::Relaxed),
        6,
        "読めたディレクトリの数（根を含む）と一致しない"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// **子の根が先に来る順序でも重複が出ない。** 役割が入れ替わるだけで成立することを、
/// 述語の単体テストではなく走査の結果で固定する。
#[test]
fn scan_all_dedups_when_the_child_root_comes_first() {
    let dir = temp_dir("nested_roots_child_first");
    let sub = dir.join("sub");
    fs::create_dir_all(&sub).expect("create sub dir");
    fs::write(sub.join("tool.exe"), b"x").expect("write fixture");

    let scan = vec![
        ScanPath {
            path: sub.to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        },
        ScanPath {
            path: dir.to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        },
    ];
    let entries = scan_all(
        ScanTarget::without_exclusions(&scan, true),
        &AtomicUsize::new(0),
    );

    assert_eq!(
        entries.len(),
        1,
        "子の根が先に来る順序で同じファイルが二度入っている"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_with_extensions_filters_by_ext() {
    let dir = temp_dir("ext_filter");
    fs::write(dir.join("app.exe"), "").unwrap();
    fs::write(dir.join("script.bat"), "").unwrap();
    fs::write(dir.join("readme.txt"), "").unwrap();

    let exts = build_extension_list(&["exe".to_string(), "bat".to_string()]);
    let entries = scan_dir_plain(&dir, &exts, false, true);

    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"app"));
    assert!(names.contains(&"script"));
    assert!(!names.contains(&"readme"));
    assert!(entries.iter().all(|e| !e.is_folder));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_with_extensions_includes_folders() {
    let dir = temp_dir("ext_folders");
    fs::write(dir.join("app.exe"), "").unwrap();
    fs::create_dir(dir.join("subdir")).unwrap();

    let exts = build_extension_list(&["exe".to_string()]);
    let entries = scan_dir_plain(&dir, &exts, true, true);

    let folder_entries: Vec<&AppEntry> = entries.iter().filter(|e| e.is_folder).collect();
    assert_eq!(folder_entries.len(), 1);
    assert_eq!(folder_entries[0].name, "subdir");
    assert!(folder_entries[0].is_folder);

    let file_entries: Vec<&AppEntry> = entries.iter().filter(|e| !e.is_folder).collect();
    assert_eq!(file_entries.len(), 1);
    assert_eq!(file_entries[0].name, "app");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_with_extensions_no_folders_when_disabled() {
    let dir = temp_dir("ext_no_folders");
    fs::write(dir.join("app.exe"), "").unwrap();
    fs::create_dir(dir.join("subdir")).unwrap();

    let exts = build_extension_list(&["exe".to_string()]);
    let entries = scan_dir_plain(&dir, &exts, false, true);

    assert!(entries.iter().all(|e| !e.is_folder));
    assert_eq!(entries.len(), 1);

    let _ = fs::remove_dir_all(&dir);
}

/// **重複排除のキーはパスであって名前ではない。** 先の根が積む側（`record`）に回るよう根を重ね、
/// 同名・別パスの 2 件が両方残ることを `scan_all` の結果で見る。
#[test]
fn scan_keeps_same_name_different_paths() {
    let dir = temp_dir("ext_dedup");
    let sub1 = dir.join("a");
    let sub2 = dir.join("b");
    fs::create_dir_all(&sub1).unwrap();
    fs::create_dir_all(&sub2).unwrap();
    fs::write(sub1.join("tool.exe"), "").unwrap();
    fs::write(sub2.join("tool.exe"), "").unwrap();

    let entries = scan_all(
        ScanTarget::without_exclusions(
            &[root(&dir.to_string_lossy()), root(&sub1.to_string_lossy())],
            true,
        ),
        &AtomicUsize::new(0),
    );

    let tools: Vec<&AppEntry> = entries.iter().filter(|e| e.name == "tool").collect();
    assert_eq!(tools.len(), 2);

    let _ = fs::remove_dir_all(&dir);
}

/// `scan_all_with_threads` が返す列の `target_path`（整列の前）。
fn scanned_paths(scan: &[ScanPath], threads: usize) -> Vec<String> {
    scan_all_with_threads(
        ScanTarget::without_exclusions(scan, true),
        &AtomicUsize::new(0),
        threads,
    )
    .into_iter()
    .map(|e| e.target_path)
    .collect()
}

/// テスト側の期待値: `dir` を 1 スレッドで歩き、フォルダと `.exe` のパスを前順（列挙順に並べ、
/// フォルダの直後にその中身を置く）で積む。製品の走査を通さずに組む。
fn preorder_paths(dir: &std::path::Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("read fixture").flatten() {
        let path = entry.path();
        if entry.file_type().expect("file type").is_dir() {
            out.push(path.to_string_lossy().into_owned());
            preorder_paths(&path, out);
        } else if path.extension().is_some_and(|e| e == "exe") {
            out.push(path.to_string_lossy().into_owned());
        }
    }
}

/// **返す列（整列の前）は前順で、スレッド数に依らない。** 重複排除の勝者が列の順で決まる
/// （[`Dedup::accept`]）ことの前提である。子フォルダの数は `SCAN_THREADS_MAX` を跨がせ、
/// 複数のワーカーが実際に分け合う形にする。
#[test]
fn scan_all_returns_the_same_preorder_regardless_of_threads() {
    let dir = temp_dir("preorder");
    for i in 0..SCAN_THREADS_MAX * 4 {
        let child = dir.join(format!("d{i:02}"));
        fs::create_dir_all(child.join("g")).expect("create child");
        fs::write(child.join("a.exe"), b"x").expect("write fixture");
        fs::write(child.join("g").join("b.exe"), b"x").expect("write fixture");
    }
    fs::write(dir.join("z.exe"), b"x").expect("write fixture");

    let mut expected = Vec::new();
    preorder_paths(&dir, &mut expected);
    let scan = [ScanPath {
        include_folders: true,
        ..root(&dir.to_string_lossy())
    }];
    for threads in [1, SCAN_THREADS_MAX] {
        let got = scanned_paths(&scan, threads);
        assert_eq!(got, expected, "{threads} スレッドの列が前順と一致しない");
    }

    let _ = fs::remove_dir_all(&dir);
}

/// **同じ根の中の重複では、先に列挙した方が勝つ**（積む側の根のとき）。大文字小文字だけ違う
/// 兄弟は、大文字小文字を区別するディレクトリでしか並ばない。`fsutil` で作れない環境
/// （WSL の機能が無い機械など）ではスキップする。ただし環境変数 `CI` があれば失敗にする。
#[test]
fn scan_all_dedups_in_enumeration_order_within_a_root() {
    let dir = temp_dir("dedup_within_root");
    let cs = dir.join("cs");
    fs::create_dir_all(&cs).expect("create cs dir");
    let made = std::process::Command::new("fsutil")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&cs)
        .arg("enable")
        .output()
        .is_ok_and(|o| o.status.success());
    fs::write(cs.join("Tool.exe"), b"x").expect("write fixture");
    fs::write(cs.join("tool.exe"), b"x").expect("write fixture");
    let listed: Vec<String> = fs::read_dir(&cs)
        .expect("read cs")
        .flatten()
        .map(|e| e.path().to_string_lossy().into_owned())
        .collect();
    if !made || listed.len() != 2 {
        // この勝者を見る検知器はこの 1 本だけなので、CI では黙ってスキップさせない。
        assert!(
            std::env::var_os("CI").is_none(),
            "CI で大文字小文字を区別するディレクトリを作れなかった（検知器が走っていない）"
        );
        eprintln!("大文字小文字を区別するディレクトリを作れないのでスキップする");
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    // 先の根が積む側、後の根が照合だけの側になる。
    let scan = [root(&dir.to_string_lossy()), root(&cs.to_string_lossy())];
    for threads in [1, SCAN_THREADS_MAX] {
        let got = scanned_paths(&scan, threads);
        assert_eq!(
            got,
            vec![listed[0].clone()],
            "{threads} スレッドで、先に列挙した方が勝っていない"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_extensions_case_insensitive() {
    let dir = temp_dir("ext_case");
    fs::write(dir.join("app.EXE"), "").unwrap();

    let exts = build_extension_list(&["exe".to_string()]);
    let entries = scan_dir_plain(&dir, &exts, false, true);

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "app");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn canonical_sort_orders_by_target_then_name_then_is_folder() {
    let mut entries = vec![
        AppEntry {
            name: "B".into(),
            target_path: "C:\\a.exe".into(),
            is_folder: true,
        },
        AppEntry {
            name: "A".into(),
            target_path: "C:\\b.exe".into(),
            is_folder: false,
        },
        AppEntry {
            name: "A".into(),
            target_path: "C:\\a.exe".into(),
            is_folder: false,
        },
        AppEntry {
            name: "A".into(),
            target_path: "C:\\a.exe".into(),
            is_folder: true,
        },
    ];

    sort_entries_canonical(&mut entries);

    assert_eq!(entries[0].target_path, "C:\\a.exe");
    assert_eq!(entries[0].name, "A");
    assert!(!entries[0].is_folder);

    assert_eq!(entries[1].target_path, "C:\\a.exe");
    assert_eq!(entries[1].name, "A");
    assert!(entries[1].is_folder);

    assert_eq!(entries[2].target_path, "C:\\a.exe");
    assert_eq!(entries[2].name, "B");
    assert!(entries[2].is_folder);

    assert_eq!(entries[3].target_path, "C:\\b.exe");
    assert_eq!(entries[3].name, "A");
    assert!(!entries[3].is_folder);
}

#[test]
fn scan_all_empty_when_no_paths() {
    let entries = scan_all(
        ScanTarget::without_exclusions(&[], false),
        &AtomicUsize::new(0),
    );
    assert!(
        entries.is_empty(),
        "scan_all with no paths should return empty"
    );
}

// -- 除外（`paths.exclude`・SPEC.md「3.1 インデックス対象」） --

fn name_rule(v: &str) -> ExcludeRule {
    ExcludeRule::Name(v.to_string())
}

fn path_rule(p: &Path) -> ExcludeRule {
    ExcludeRule::Path(p.to_string_lossy().into_owned())
}

/// 除外を当てて 1 本のスレッドで走査する。`include_folders` は真（除外したフォルダの項目が残るかを見るため）。
fn scan_excluding(roots: &[&Path], exclude: &[ExcludeRule], dirs: &AtomicUsize) -> Vec<AppEntry> {
    let scan: Vec<ScanPath> = roots
        .iter()
        .map(|r| ScanPath {
            path: r.to_string_lossy().into_owned(),
            extensions: vec![".exe".to_string()],
            include_folders: true,
        })
        .collect();
    let target = ScanTarget {
        scan: &scan,
        exclude,
        show_hidden_system: true,
    };
    scan_all_with_threads(target, dirs, 1)
}

fn has_file(entries: &[AppEntry], dir: &Path) -> bool {
    let key = normalize_entry_key(&dir.join("tool.exe").to_string_lossy());
    entries
        .iter()
        .any(|e| !e.is_folder && normalize_entry_key(&e.target_path) == key)
}

fn has_folder(entries: &[AppEntry], dir: &Path) -> bool {
    let key = normalize_entry_key(&dir.to_string_lossy());
    entries
        .iter()
        .any(|e| e.is_folder && normalize_entry_key(&e.target_path) == key)
}

/// `dir` を作り、その中に `tool.exe` を置く。
fn make_dir_with_tool(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("tool.exe"), "").unwrap();
}

#[test]
fn name_exclusion_keeps_the_folder_but_does_not_descend() {
    let dir = temp_dir("exclude_name_basic");
    let git = dir.join(".git");
    let deep = git.join("hooks");
    make_dir_with_tool(&deep);
    make_dir_with_tool(&dir.join("src"));

    let dirs = AtomicUsize::new(0);
    let entries = scan_excluding(&[&dir], &[name_rule(".git")], &dirs);

    assert!(
        has_folder(&entries, &git),
        "除外したフォルダ自身の項目は残る"
    );
    assert!(!has_folder(&entries, &deep), "中には降りない");
    assert!(!has_file(&entries, &deep));
    assert!(has_file(&entries, &dir.join("src")));
    // 根・src の 2 つだけを読む（除外したフォルダは `read_dir` しないので数えない）。
    assert_eq!(dirs.load(Ordering::Relaxed), 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn name_exclusion_ignores_case_and_applies_at_any_depth_with_globs() {
    let dir = temp_dir("exclude_name_glob");
    let upper = dir.join("a").join("NODE_MODULES");
    let cache = dir.join("b").join("GPUCache");
    let near = dir.join("c").join("Cache2");
    for d in [&upper, &cache, &near] {
        make_dir_with_tool(&d.join("x"));
    }

    let entries = scan_excluding(
        &[&dir],
        &[name_rule("node_modules"), name_rule("*cache")],
        &AtomicUsize::new(0),
    );

    assert!(!has_file(&entries, &upper.join("x")));
    assert!(!has_file(&entries, &cache.join("x")));
    assert!(
        has_file(&entries, &near.join("x")),
        "`*cache` は `Cache2` に当たらない"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `path:` は区切りの境界で当てる: `Temp` は `Temp2` に当たらない。末尾の `\` と大文字小文字は揃える。
#[test]
fn path_exclusion_matches_on_component_boundaries() {
    let dir = temp_dir("exclude_path_boundary");
    let temp = dir.join("Temp");
    let temp2 = dir.join("Temp2");
    let nested = dir.join("x").join("y");
    make_dir_with_tool(&temp);
    make_dir_with_tool(&temp2);
    make_dir_with_tool(&nested);

    let upper_with_slash = format!("{}\\", nested.to_string_lossy().to_uppercase());
    let entries = scan_excluding(
        &[&dir],
        &[path_rule(&temp), ExcludeRule::Path(upper_with_slash)],
        &AtomicUsize::new(0),
    );

    assert!(has_folder(&entries, &temp));
    assert!(!has_file(&entries, &temp));
    assert!(has_file(&entries, &temp2));
    assert!(has_folder(&entries, &nested));
    assert!(!has_file(&entries, &nested));

    let _ = fs::remove_dir_all(&dir);
}

/// 登録された根そのもの・根の祖先を指す `path:` は当てない。別の根の内側には及ばない。
#[test]
fn path_exclusion_does_not_apply_to_a_root_or_its_ancestors() {
    let dir = temp_dir("exclude_path_roots");
    let inner = dir.join("inner");
    make_dir_with_tool(&inner.join("deep"));
    make_dir_with_tool(&dir.join("other"));

    // 根の祖先（temp の親）と根そのもの（dir）を除外しても、走査は変わらない。
    let ancestor = dir.parent().unwrap().to_path_buf();
    let entries = scan_excluding(
        &[&dir],
        &[path_rule(&ancestor), path_rule(&dir)],
        &AtomicUsize::new(0),
    );
    assert!(has_file(&entries, &inner.join("deep")));
    assert!(has_file(&entries, &dir.join("other")));

    // `inner` は外側の根では除外されるが、`inner` を根として登録すればその中は走査される。
    let entries = scan_excluding(&[&dir, &inner], &[path_rule(&inner)], &AtomicUsize::new(0));
    assert!(
        has_file(&entries, &inner.join("deep")),
        "別の根の内側には及ばない"
    );
    let entries = scan_excluding(&[&dir], &[path_rule(&inner)], &AtomicUsize::new(0));
    assert!(!has_file(&entries, &inner.join("deep")));

    let _ = fs::remove_dir_all(&dir);
}

/// 根の名前を接頭辞に持つ兄弟（根 `a` と `ab`）の下を指す `path:` は、根の内側に当てない
/// （文字列の接頭辞ではなく、区切りの境界で祖先かを決める）。根の綴りの大文字小文字も揃える。
#[test]
fn path_exclusion_under_a_sibling_sharing_the_root_prefix_does_not_apply() {
    let dir = temp_dir("exclude_path_sibling_prefix");
    let root = dir.join("a");
    make_dir_with_tool(&root.join("b").join("x"));
    make_dir_with_tool(&dir.join("ab").join("x"));

    let entries = scan_excluding(
        &[&root],
        &[path_rule(&dir.join("ab").join("x"))],
        &AtomicUsize::new(0),
    );
    assert!(has_file(&entries, &root.join("b").join("x")));

    // 根を大文字で綴っても、根より深い除外は効く。
    let upper_root = std::path::PathBuf::from(root.to_string_lossy().to_uppercase());
    let entries = scan_excluding(
        &[&upper_root],
        &[path_rule(&root.join("b"))],
        &AtomicUsize::new(0),
    );
    assert!(!entries.iter().any(|e| e.target_path.ends_with("tool.exe")));

    let _ = fs::remove_dir_all(&dir);
}

/// `path:` の成分も Unicode の合成・分解の違いを区別しない（NFC で書いた除外が、NFD の名前で
/// 作られたフォルダに当たる。NTFS は名前を正規化せずに持つ）。
#[test]
fn path_exclusion_ignores_canonical_equivalence() {
    let dir = temp_dir("exclude_path_nfd");
    let nfd = dir.join("Cafe\u{0301}");
    make_dir_with_tool(&nfd);

    let nfc_rule = ExcludeRule::Path(dir.join("CAF\u{00c9}").to_string_lossy().into_owned());
    let entries = scan_excluding(&[&dir], &[nfc_rule], &AtomicUsize::new(0));
    assert!(has_folder(&entries, &nfd));
    assert!(!has_file(&entries, &nfd));

    let _ = fs::remove_dir_all(&dir);
}

/// 名前の除外は根そのものには当てない（根の名前が `.git` でも走査する）。
#[test]
fn name_exclusion_does_not_apply_to_the_root_itself() {
    let dir = temp_dir("exclude_name_root");
    let root = dir.join(".git");
    make_dir_with_tool(&root);

    let entries = scan_excluding(&[&root], &[name_rule(".git")], &AtomicUsize::new(0));
    assert!(has_file(&entries, &root));

    let _ = fs::remove_dir_all(&dir);
}

/// 根の綴りが短縮名（8.3）でも、根より深い `path:` は捨てられない（根のキーも `long_path` を通す）。
#[test]
fn path_exclusion_survives_a_root_spelled_with_a_short_name() {
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows::core::PCWSTR;

    let dir = temp_dir("exclude_path_short_root_long_name");
    let sub = dir.join("skipme");
    make_dir_with_tool(&sub);

    let wide: Vec<u16> = dir.to_string_lossy().encode_utf16().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf)) } as usize;
    let short = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
    if n == 0 || !short.contains('~') {
        // 短縮名を持たない機（8.3 名の生成が無効なボリューム）では測れない。
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let entries = scan_excluding(
        &[Path::new(&short)],
        &[path_rule(&sub)],
        &AtomicUsize::new(0),
    );
    assert!(
        !entries.iter().any(|e| e.target_path.ends_with("tool.exe")),
        "短縮名の根でも除外が効くこと: {entries:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// 未定義の環境変数を含む `path:` はどのフォルダにも当たらない（走査を止めない）。
#[test]
fn path_exclusion_with_an_undefined_variable_matches_nothing() {
    let dir = temp_dir("exclude_path_undefined_var");
    make_dir_with_tool(&dir.join("a"));

    let entries = scan_excluding(
        &[&dir],
        &[ExcludeRule::Path(
            "%SNOTRA_UNDEFINED_VAR_1632%\\a".to_string(),
        )],
        &AtomicUsize::new(0),
    );
    assert!(has_file(&entries, &dir.join("a")));

    let _ = fs::remove_dir_all(&dir);
}

/// 除外は隠し/システム項目の表示とは独立に効く（`show_hidden_system` が真でも除外する）。
#[test]
fn exclusion_applies_to_hidden_folders_when_they_are_shown() {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
    use windows::core::PCWSTR;

    let dir = temp_dir("exclude_hidden");
    let git = dir.join(".git");
    make_dir_with_tool(&git);
    let wide: Vec<u16> = git.as_os_str().encode_wide().chain([0]).collect();
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN) }.unwrap();

    let shown = scan_excluding(&[&dir], &[], &AtomicUsize::new(0));
    assert!(
        has_file(&shown, &git),
        "対照: 除外なしなら隠しフォルダの中も走査する"
    );
    let excluded = scan_excluding(&[&dir], &[name_rule(".git")], &AtomicUsize::new(0));
    assert!(!has_file(&excluded, &git));

    let _ = fs::remove_dir_all(&dir);
}
