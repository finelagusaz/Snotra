//! 列ファイルから派生の列を導き直す費用を、全走査して建て直す費用と並べて測る計測（#1638）。
//!
//! 派生の列（照合用の名前 2 本とマスク 2 本、migemo 有効なら kana 2 列）は、照合の規則に依存する。
//! 規則を直すたびに版を上げ、旧版を cache-miss（全走査）にしてきた。ここでは導き直しを 2 方式で測る。
//!
//! - **S（逐次組み直し）**: 1 件ずつ [`raw_path_into`] でフルパスを組み、一時の [`AppEntry`] を
//!   [`derive_entry_collapsed`] へ渡す。全件のフルパスは同時に生きない
//! - **M（全件実体化）**: 全件の [`AppEntry`] を作ってから [`derive_columns`] へ渡す
//! - **F（全走査）**: [`scan_and_sort_timed`] → [`derive_columns`] →
//!   [`SearchEngine::new_with_cached_masks`]。保存はしない
//!
//! 列ファイルの書き出しと検証は、3 方式に共通なので、どの区間にも入れない。kana は S・M とも
//! [`SearchEngine::set_kana`]（製品が列ファイルの kana を補う経路）で建てる。
//!
//! # 走らせ方
//!
//! 実 `%APPDATA%\Snotra` の `index.bin` は読みも書きもしない。実 config の走査対象で走査し、
//! 一時ディレクトリ（[`real_dir`]）へ現行版を書いてから、そこを読む。
//!
//! 1. `prepare_real_column_files` を 1 回走らせる（migemo の有無で 2 つ書く）
//! 2. `measure_*` を **1 本ずつ別プロセスで**走らせる（`--exact`）。commit のピーク
//!    （`PeakPagefileUsage`）はプロセスの生涯で 1 つしかないので、同じプロセスで 2 本走らせると
//!    前の方式のピークを持ち越す
//!
//! コマンドは `docs/build-commands.md` にある。出力は実パスを含まないが、生の出力はコミットしない
//! （`PERFORMANCE.md` へは派生の表だけを書く）。
//!
//! # 撤去条件
//!
//! 派生の列の導き直しを製品に入れる PR、または入れないと決めて記録する PR で消す。消す前に、ここで
//! 測った数字が `PERFORMANCE.md`「列ファイルから派生の列を導き直す費用（#1638）」にあることを
//! 確かめる。撤去対象は、このファイル・`tests.rs` の `mod rederive_cost;`・`snotra-core/Cargo.toml` の
//! `dev-dependencies` の `windows`・`snotra-core/CLAUDE.md` のモジュール構成の記載・
//! `docs/build-commands.md` の計測の行、と [`real_dir`] の一時ディレクトリ 2 つである。あわせて、
//! `PERFORMANCE.md` の上の H2 のうち、この足場を現在形で指す文（CI で守るテスト・足せるコマンド）を
//! 過去形へ直す（`PERFORMANCE.md` は参照の実在検査の対象外で、消しても機械は気づかない）。

use super::*;
use crate::index_tree::{TreeNodes, raw_path_into};
use crate::indexer::colfile::ColumnsRef;
use crate::indexer::derive_entry_collapsed;

use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::GetCurrentProcess;

// ---------------------------------------------------------------------------
// 計測の補助
// ---------------------------------------------------------------------------

/// ある時点の時刻と、プロセスの commit（いまの値と、生涯のピーク）。
#[derive(Clone, Copy)]
struct Mark {
    at: Instant,
    private: usize,
    peak: usize,
}

fn mark() -> Mark {
    let mut c = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `c` は `cb` が示す大きさの `PROCESS_MEMORY_COUNTERS_EX` で、先頭は
    // `PROCESS_MEMORY_COUNTERS` と同じ並びである（API はこの形の受け取りを定めている）。
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
            c.cb,
        )
    }
    .expect("GetProcessMemoryInfo");
    Mark {
        at: Instant::now(),
        private: c.PrivateUsage,
        peak: c.PeakPagefileUsage,
    }
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// 区間 `from → to` の時間と、`base` からの commit の増分（いまの値とピーク）を 1 行に出す。
///
/// ピークは「`base` の時点の commit を超えて、どこまで上がったか」である。`base` より前に
/// それ以上のピークがあると、区間のピークを読めない——そのときは `peak_before` が `base` の commit を
/// 上回るので、行の末尾で見分けられる。
fn report(label: &str, base: Mark, from: Mark, to: Mark) {
    println!(
        "  {label:<28} {:>9.1} ms  commit {:>+8.2} MiB  peak {:>+8.2} MiB  (base {:.2} / peak_before {:.2} MiB)",
        to.at.duration_since(from.at).as_secs_f64() * 1000.0,
        mib(to.private) - mib(base.private),
        mib(to.peak) - mib(base.private),
        mib(base.private),
        mib(base.peak),
    );
}

// ---------------------------------------------------------------------------
// 導き直し
// ---------------------------------------------------------------------------

/// 列ファイルの列（借用）を [`raw_path_into`] へ差し出す器。辿る規則は [`raw_path_into`] の
/// 1 つだけで、ここは列を読むだけである。
struct Cols<'a>(ColumnsRef<'a>);

impl TreeNodes for Cols<'_> {
    fn parent_of(&self, i: usize) -> u32 {
        self.0.entries[i].parent
    }
    fn aux_of(&self, i: usize) -> u32 {
        self.0.entries[i].aux
    }
    fn name_of(&self, i: usize) -> &str {
        self.0.names.get(i)
    }
    fn table_str(&self, id: u32) -> &str {
        &self.0.table[id as usize]
    }
    fn node_count(&self) -> usize {
        self.0.entries.len()
    }
}

/// `i` 番の [`AppEntry`]。`path` の確保を使い回す（呼び出し側が返り値の `target_path` を戻す）。
fn entry_at(cols: &Cols<'_>, path: String, i: usize) -> AppEntry {
    let mut target_path = path;
    raw_path_into(cols, &mut target_path, i);
    AppEntry {
        name: cols.name_of(i).to_owned(),
        target_path,
        is_folder: cols.0.entries[i].is_folder(),
    }
}

/// 導き直した派生の 4 列（[`derive_columns`] と同じ型）。
struct Rederived {
    char_masks: Vec<u64>,
    file_name_char_masks: Vec<u64>,
    lower_names: LowerNameColumn,
    lower_file_names: LowerFileColumn,
}

/// S: 1 件ずつフルパスを組み、[`derive_entry_collapsed`] を通す。積み方は [`derive_columns`] と同じ。
fn rederive_streaming(cols: &Cols<'_>) -> Rederived {
    let n = cols.node_count();
    let mut out = Rederived {
        char_masks: Vec::with_capacity(n),
        file_name_char_masks: Vec::with_capacity(n),
        lower_names: LowerNameColumn::with_capacity(n),
        lower_file_names: LowerFileColumn::with_capacity(n),
    };
    let mut path = String::new();
    for i in 0..n {
        let entry = entry_at(cols, path, i);
        let (char_mask, file_mask, lower_name, lower_file) = derive_entry_collapsed(&entry);
        out.char_masks.push(char_mask);
        out.file_name_char_masks.push(file_mask);
        out.lower_names.push(lower_name.as_deref());
        out.lower_file_names.push(lower_file.as_slot());
        path = entry.target_path;
    }
    out
}

/// M: 全件の [`AppEntry`] を作ってから [`derive_columns`] を通す（ツリーの組み立てを含む）。
fn rederive_materialized(cols: &Cols<'_>) -> Rederived {
    let entries: Vec<AppEntry> = (0..cols.node_count())
        .map(|i| entry_at(cols, String::new(), i))
        .collect();
    let d = derive_columns(entries);
    Rederived {
        char_masks: d.char_masks,
        file_name_char_masks: d.file_name_char_masks,
        lower_names: d.lower_names,
        lower_file_names: d.lower_file_names,
    }
}

/// 導き直した 4 列とファイルの列が食い違う添字。件数が違えば、そのことだけを返す。
fn mismatches(file: &ColumnsRef<'_>, got: &Rederived) -> Result<Vec<usize>, String> {
    let n = file.entries.len();
    let lens = [
        got.char_masks.len(),
        got.file_name_char_masks.len(),
        got.lower_names.len(),
        got.lower_file_names.len(),
    ];
    if lens.iter().any(|&l| l != n) {
        return Err(format!("件数が違う: ファイル {n} / 導き直し {lens:?}"));
    }
    Ok((0..n)
        .filter(|&i| {
            file.char_masks[i] != got.char_masks[i]
                || file.file_name_char_masks[i] != got.file_name_char_masks[i]
                || file.lower_names.get(i) != got.lower_names.get(i)
                || file.lower_file_names.get(i) != got.lower_file_names.get(i)
        })
        .collect())
}

/// kana 2 列が食い違う添字。どちらかが kana を持たなければ `Err`。
fn kana_mismatches(file: &ColumnsRef<'_>, got: &ColumnsRef<'_>) -> Result<Vec<usize>, String> {
    let (Some((fk, fm)), Some((gk, gm))) = (file.kana, got.kana) else {
        return Err(format!(
            "kana が無い: ファイル {} / 導き直し {}",
            file.kana.is_some(),
            got.kana.is_some()
        ));
    };
    if fk.len() != gk.len() || fm.len() != gm.len() {
        return Err(format!(
            "kana の件数が違う: ファイル {}/{} / 導き直し {}/{}",
            fk.len(),
            fm.len(),
            gk.len(),
            gm.len()
        ));
    }
    Ok((0..fk.len())
        .filter(|&i| fk.get(i) != gk.get(i) || fm[i] != gm[i])
        .collect())
}

/// 不一致を 1 行で出す（最初の数件の添字を添える）。
fn report_mismatches(what: &str, r: &Result<Vec<usize>, String>) {
    match r {
        Ok(v) if v.is_empty() => println!("  検算 {what}: 全件一致"),
        Ok(v) => println!(
            "  検算 {what}: 不一致 {} 件（最初の添字 {:?}）",
            v.len(),
            &v[..v.len().min(8)]
        ),
        Err(e) => println!("  検算 {what}: {e}"),
    }
}

// ---------------------------------------------------------------------------
// 合成データでの検算（CI で走る）
// ---------------------------------------------------------------------------

/// 根と非根・拡張子の有無・ドライブ直下・非 ASCII・NFD・名前とファイル名が違うもの・PATH 風の
/// フルパスの根を混ぜる。
fn synthetic_entries() -> Vec<AppEntry> {
    let mut v = Vec::new();
    let mut push = |name: &str, path: &str, is_folder: bool| {
        v.push(AppEntry {
            name: name.to_string(),
            target_path: path.to_string(),
            is_folder,
        });
    };
    push("C:", "C:\\", true);
    push("Projects", "C:\\Projects", true);
    push("app", "C:\\Projects\\app.exe", false);
    push("README", "C:\\Projects\\README", false);
    push("ドキュメント", "C:\\Projects\\ドキュメント", true);
    push("メモ", "C:\\Projects\\ドキュメント\\メモ.txt", false);
    push("Cafe\u{301}", "C:\\Projects\\Cafe\u{301}.md", false);
    push("µTorrent", "C:\\Projects\\µTorrent.lnk", false);
    push("Firefox", "C:\\apps\\firefox.lnk", false);
    push("notepad", "C:\\Windows\\System32\\notepad.exe", false);
    for i in 0..300 {
        push(
            &format!("Ｆｉｌｅ {i}"),
            &format!("C:\\Projects\\many\\file{i}.TXT"),
            false,
        );
    }
    v
}

/// 合成データを現行版で書き、S と M の導き直しが列ファイルの列と全件で一致することを確かめる。
/// kana は migemo 有効で書いたファイルの列と、`set_kana(true)` で建てた列を比べる。
///
/// **この一致が、計測の S・M が「同じ規則で導き直している」ことの裏付けである。** 一致しなければ、
/// 計測の数字は別のものを測っている。
#[test]
fn rederived_columns_match_the_column_file() {
    let dir = temp_dir("rederive_cost_synthetic");
    let mut entries = synthetic_entries();
    sort_entries_canonical(&mut entries);
    let originals: Vec<String> = entries.iter().map(|e| e.target_path.clone()).collect();
    let (_, saved) = save_cache_sorted_in(&dir, entries, 11, BuiltAt::Scanned, true);
    assert!(saved, "一時ディレクトリへ書けること");

    let load = |migemo: bool| {
        let m = load_cached_material_in(&dir, 11).expect("書いた列ファイルを読める");
        assert!(m.is_prepared(), "列ファイルを解析した材料であること");
        SearchEngine::from_material(m, migemo)
    };
    let with_kana = load(true);
    let mut engine = load(false);

    let file = with_kana.columns_ref();
    let cols = Cols(engine.columns_ref());
    assert!(
        (0..cols.node_count()).any(|i| cols.parent_of(i) != crate::index_tree::NO_PARENT),
        "非根を含むこと（含まなければ、親を辿る組み直しが 1 度も走らない）"
    );
    // 派生の列は `target_path` の末尾の成分しか見ないので、親の成分の誤りは下の列の比較に
    // 現れない。組み直したフルパスそのものを、書く前の原文と比べる。S と同じく確保を使い回して
    // 組む（前の件のパスが残る誤りは、使い回す経路でしか現れない）。
    let mut path = String::new();
    let mut rebuilt = Vec::with_capacity(cols.node_count());
    for i in 0..cols.node_count() {
        path = entry_at(&cols, path, i).target_path;
        rebuilt.push(path.clone());
    }
    assert_eq!(rebuilt, originals, "組み直したフルパスが原文と一致すること");
    assert_eq!(
        mismatches(&file, &rederive_streaming(&cols)),
        Ok(vec![]),
        "S"
    );
    assert_eq!(
        mismatches(&file, &rederive_materialized(&cols)),
        Ok(vec![]),
        "M"
    );

    engine.set_kana(true);
    assert_eq!(
        kana_mismatches(&file, &engine.columns_ref()),
        Ok(vec![]),
        "kana"
    );
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 実データでの計測（`#[ignore]`）
// ---------------------------------------------------------------------------

/// 計測が読み書きする一時ディレクトリ。プロセスをまたいで読むので、プロセス一意にしない。
fn real_dir(migemo: bool) -> std::path::PathBuf {
    let tag = if migemo { "on" } else { "off" };
    std::env::temp_dir().join(format!("snotra-1638-rederive-migemo-{tag}"))
}

/// 実 config を読むだけで返す（書かない）。読めなければ理由を出して `None`。
fn real_config() -> Option<Config> {
    let Some(path) = Config::config_path() else {
        println!("config の置き場所が引けないためスキップします。");
        return None;
    };
    let Ok(text) = fs::read_to_string(&path) else {
        println!("実 config が読めないためスキップします。");
        return None;
    };
    let Ok(mut config) = Config::from_toml_str(&text) else {
        println!("実 config が解析できないためスキップします。");
        return None;
    };
    config.apply_migrations();
    if config.paths.scan.is_empty() {
        println!("実 config に scan パスが無いためスキップします。");
        return None;
    }
    Some(config)
}

fn config_hash_of(config: &Config) -> u64 {
    compute_config_hash(&config.paths.scan, config.search.show_hidden_system)
}

#[test]
#[ignore = "実 config で全走査し、一時ディレクトリへ書く。手元で明示的に走らせる"]
fn prepare_real_column_files() {
    let Some(config) = real_config() else { return };
    let scanned = scan_and_sort_timed(
        &config.paths.scan,
        config.search.show_hidden_system,
        &AtomicUsize::new(0),
    );
    let n = scanned.entries.len();
    for migemo in [false, true] {
        let dir = real_dir(migemo);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let (_, saved) = save_cache_sorted_in(
            &dir,
            scanned.entries.clone(),
            config_hash_of(&config),
            BuiltAt::Scanned,
            migemo,
        );
        assert!(saved, "書けること（migemo {migemo}）");
        println!("書いた: migemo {migemo} / {n} 件");
    }
}

/// [`real_dir`] の列ファイルを読む。現行版でなければ理由を出して `None`。
fn load_real(config: &Config, migemo_in_file: bool, migemo: bool) -> Option<SearchEngine> {
    let path = real_dir(migemo_in_file).join("index.bin");
    let mut head = [0u8; 8];
    let read = fs::File::open(&path).and_then(|mut f| {
        use std::io::Read;
        f.read_exact(&mut head)
    });
    if read.is_err() {
        println!(
            "{} が無いためスキップします（先に prepare_real_column_files）。",
            path.display()
        );
        return None;
    }
    let version = peek_version(&head).expect("8 バイト読めている");
    if version != INDEX_CACHE_VERSION {
        println!("版が v{version}（現行 v{INDEX_CACHE_VERSION}）のためスキップします。");
        return None;
    }
    let Some(m) = load_cached_material_in(&real_dir(migemo_in_file), config_hash_of(config)) else {
        println!("走査対象が食い違うか壊れているためスキップします（prepare をやり直す）。");
        return None;
    };
    Some(SearchEngine::from_material(m, migemo))
}

/// S か M を測る。`migemo` なら kana も建てて、ファイルの kana と比べる。
fn measure_rederive(materialize: bool, migemo: bool) {
    let Some(config) = real_config() else { return };
    let what = if materialize {
        "M 全件実体化"
    } else {
        "S 逐次組み直し"
    };
    println!("\n=== {what} / migemo {migemo} ===");

    let start = mark();
    // 比べる相手（kana を持つ）と、導き直す側（kana を持たない）を同じファイルから読む。
    let reference = if migemo {
        match load_real(&config, true, true) {
            Some(e) => Some(e),
            None => return,
        }
    } else {
        None
    };
    let Some(mut engine) = load_real(&config, migemo, false) else {
        return;
    };
    let loaded = mark();
    println!("  件数 {}", engine.len());
    report("読み込み（parse と検証）", start, start, loaded);

    let base = mark();
    let got = {
        let cols = Cols(engine.columns_ref());
        if materialize {
            rederive_materialized(&cols)
        } else {
            rederive_streaming(&cols)
        }
    };
    let derived = mark();
    report("導出（4 列）", base, base, derived);
    if migemo {
        engine.set_kana(true);
    }
    let done = mark();
    if migemo {
        report("kana（set_kana）", base, derived, done);
    }
    report("合計（読み込みを除く）", base, base, done);

    let file = reference.as_ref().unwrap_or(&engine);
    report_mismatches("4 列", &mismatches(&file.columns_ref(), &got));
    if let Some(reference) = &reference {
        report_mismatches(
            "kana",
            &kana_mismatches(&reference.columns_ref(), &engine.columns_ref()),
        );
    }
}

/// F を測る。走査・整列・導出・組み立て（migemo 有効なら kana を含む）。保存しない。
fn measure_full_scan(migemo: bool) {
    let Some(config) = real_config() else { return };
    println!("\n=== F 全走査 / migemo {migemo} ===");
    let base = mark();
    let scanned = scan_and_sort_timed(
        &config.paths.scan,
        config.search.show_hidden_system,
        &AtomicUsize::new(0),
    );
    let after_scan = mark();
    let n = scanned.entries.len();
    println!(
        "  件数 {n}（走査 {:.1} ms / 整列 {:.1} ms）",
        scanned.scan.as_secs_f64() * 1000.0,
        scanned.sort.as_secs_f64() * 1000.0
    );
    report("走査と整列", base, base, after_scan);
    let d = derive_columns(scanned.entries);
    let derived = mark();
    report("導出（4 列とツリー）", base, after_scan, derived);
    let (tree, masks) = d.into_cached_masks();
    let engine = SearchEngine::new_with_cached_masks(tree, masks, migemo);
    let done = mark();
    report("組み立て（kana を含む）", base, derived, done);
    report("合計", base, base, done);
    assert_eq!(engine.len(), n);
}

#[test]
#[ignore = "実データ。prepare_real_column_files の後に 1 本ずつ別プロセスで走らせる"]
fn measure_streaming_migemo_off() {
    measure_rederive(false, false);
}

#[test]
#[ignore = "実データ。prepare_real_column_files の後に 1 本ずつ別プロセスで走らせる"]
fn measure_streaming_migemo_on() {
    measure_rederive(false, true);
}

#[test]
#[ignore = "実データ。prepare_real_column_files の後に 1 本ずつ別プロセスで走らせる"]
fn measure_materialize_migemo_off() {
    measure_rederive(true, false);
}

#[test]
#[ignore = "実データ。prepare_real_column_files の後に 1 本ずつ別プロセスで走らせる"]
fn measure_materialize_migemo_on() {
    measure_rederive(true, true);
}

#[test]
#[ignore = "実 config で全走査する。1 本ずつ別プロセスで走らせる"]
fn measure_full_scan_migemo_off() {
    measure_full_scan(false);
}

#[test]
#[ignore = "実 config で全走査する。1 本ずつ別プロセスで走らせる"]
fn measure_full_scan_migemo_on() {
    measure_full_scan(true);
}
