//! ウィンドウ位置（`window.bin`）の保存/復元。
//!
//! 座標はモニター相対で永続化する。座標系のセマンティクスを変える（絶対→相対等）ときは
//! `binfmt` のヘッダ version バンプが必須——旧データを新解釈で読むと位置がずれるため。

use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::binfmt::BinFile;
use crate::config::Config;

const WINDOW_MAGIC: [u8; 4] = *b"WNDW";
const WINDOW_VERSION_V4: u32 = 4; // postcard, 絶対座標（旧）
const WINDOW_VERSION_V5: u32 = 5; // postcard, search: モニター相対物理座標 / settings: 絶対座標

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowPlacement {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
struct WindowPlacementState {
    search: Option<WindowPlacement>,
    settings: Option<WindowPlacement>,
    settings_size: Option<WindowSize>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct WindowSize {
    width: i32,
    height: i32,
}

/// 検索ウィンドウの配置の、プロセス内の写し（#1446）。
///
/// show のたびにディスクから読み、hide のたびに（動かしていなくても）読んで書き直していた。
/// **search の配置を書くのはこのプロセスだけである**——設定アプリは同じ `window.bin` の別の
/// フィールドを read-modify-write で書くが、search は読んだ値のまま書き戻す。ゆえに最後に
/// 読んだか書いた値は、ファイルの search と一致し続ける。書くときの read-modify-write は残す
/// （設定アプリのフィールドを消さないため）。
struct SearchPlacementCache {
    /// `None` はまだ読んでいない。`Some(None)` は読んだが配置が無かった。
    known: Option<Option<WindowPlacement>>,
}

impl SearchPlacementCache {
    /// 写しがあればそれを返し、無ければ `read` で読んで覚える。
    fn load_with(
        &mut self,
        read: impl FnOnce() -> Option<WindowPlacement>,
    ) -> Option<WindowPlacement> {
        *self.known.get_or_insert_with(read)
    }

    /// 写しと同じ値なら書かない。書けたときだけ写しを更新する（失敗を覚えると、次の hide でも
    /// 書き直さなくなる）。
    fn save_with(
        &mut self,
        placement: WindowPlacement,
        write: impl FnOnce(WindowPlacement) -> bool,
    ) {
        if self.known == Some(Some(placement)) {
            return;
        }
        if write(placement) {
            self.known = Some(Some(placement));
        }
    }
}

static SEARCH_PLACEMENT: std::sync::Mutex<SearchPlacementCache> =
    std::sync::Mutex::new(SearchPlacementCache { known: None });

fn search_placement_cache() -> std::sync::MutexGuard<'static, SearchPlacementCache> {
    SEARCH_PLACEMENT.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn load_search_placement() -> Option<WindowPlacement> {
    search_placement_cache().load_with(|| load_state_v5().and_then(|state| state.search))
}

pub fn save_search_placement(placement: WindowPlacement) {
    search_placement_cache().save_with(placement, |placement| {
        let mut state = load_state_v5().unwrap_or_default();
        state.search = Some(placement);
        save_state(&state)
    });
}

pub fn load_settings_placement() -> Option<WindowPlacement> {
    load_state_v5().and_then(|state| state.settings)
}

pub fn save_settings_placement(placement: WindowPlacement) {
    let mut state = load_state_v5().unwrap_or_default();
    state.settings = Some(placement);
    save_state(&state);
}

fn bin_file_in(dir: &Path, version: u32) -> BinFile {
    BinFile::new_in(dir, WINDOW_MAGIC, version, "window.bin")
}

/// Load V5 state, falling back to V4 with search placement cleared
/// (V4 stored absolute coordinates which are meaningless as relative).
fn load_state_v5() -> Option<WindowPlacementState> {
    let dir = Config::config_dir()?;
    load_state_v5_in(&dir)
}

/// `load_state_v5` と同じ移行ロジックを `dir` 注入で行う（統合テスト用、issue #429）。
fn load_state_v5_in(dir: &Path) -> Option<WindowPlacementState> {
    let bf_v5 = bin_file_in(dir, WINDOW_VERSION_V5);
    if let Some(state) = bf_v5.load::<WindowPlacementState>() {
        return Some(state);
    }
    // V4 fallback: load settings/settings_size but discard search placement.
    let bf_v4 = bin_file_in(dir, WINDOW_VERSION_V4);
    let v4_state = bf_v4.load::<WindowPlacementState>()?;
    let migrated = WindowPlacementState {
        search: None, // Discard absolute coordinates
        settings: v4_state.settings,
        settings_size: v4_state.settings_size,
    };
    // Persist migrated state as V5 so next load is fast.
    save_state_in(&migrated, dir);
    Some(migrated)
}

/// 書けたら `true`（設定のディレクトリが解決できなかったときも `false`）。
fn save_state(state: &WindowPlacementState) -> bool {
    Config::config_dir().is_some_and(|dir| save_state_in(state, &dir))
}

/// `save_state` と同じ永続化を `dir` 注入で行う（統合テスト用、issue #429）。
fn save_state_in(state: &WindowPlacementState, dir: &Path) -> bool {
    let bf = bin_file_in(dir, WINDOW_VERSION_V5);
    let saved = bf.save(state);
    if !saved {
        eprintln!("[window] failed to save {}", bf.path().display());
    }
    saved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfmt::{try_deserialize_with_header, try_serialize_with_header};

    /// テスト用の作業ディレクトリを作り直して返す。
    ///
    /// 名前に `std::process::id()` を含める理由は `indexer.rs` の `temp_dir` の doc を正本とする（#978 / #985）。
    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snotra_window_test_{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn temp_dir_name_contains_process_id() {
        let dir = temp_dir("process_unique");
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("temp dir name");
        assert_eq!(
            name,
            format!("snotra_window_test_process_unique-{}", std::process::id()),
            "作業ディレクトリ名に自プロセスの pid が入っていない（#985）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_state_in_then_load_state_v5_in_roundtrip() {
        let dir = temp_dir("v5_roundtrip");
        let state = WindowPlacementState {
            search: Some(WindowPlacement { x: 10, y: 20 }),
            settings: Some(WindowPlacement { x: 30, y: 40 }),
            settings_size: Some(WindowSize {
                width: 500,
                height: 400,
            }),
        };

        save_state_in(&state, &dir);
        let loaded = load_state_v5_in(&dir).expect("load v5");
        assert_eq!(loaded, state);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_state_v5_in_migrates_v4_discarding_search_and_persists_as_v5() {
        // issue #429 の中核テスト: V4→V5 の実移行パス（絶対座標→モニター相対という
        // セマンティクス変更）を、V4 フォーマットの実バイト書き込み→V5 ロード経路で検証する。
        let dir = temp_dir("v4_to_v5_migration");

        // V4 の実バイト形式で window.bin を書き込む（postcard + ヘッダ WNDW/v4）。
        // search は V4 では絶対座標として記録されていた想定値。
        let v4_state = WindowPlacementState {
            search: Some(WindowPlacement { x: 2560, y: 300 }),
            settings: Some(WindowPlacement { x: 100, y: 200 }),
            settings_size: Some(WindowSize {
                width: 800,
                height: 600,
            }),
        };
        let bytes = try_serialize_with_header(WINDOW_MAGIC, WINDOW_VERSION_V4, &v4_state)
            .expect("serialize v4");
        let path = dir.join("window.bin");
        std::fs::write(&path, &bytes).expect("write v4 window.bin");

        // V5 ロード経路（load_state_v5_in）で読む。
        let migrated = load_state_v5_in(&dir).expect("load v4 via v5 path");

        // (a) search（絶対座標）はモニター相対座標として無意味なため破棄され None になる。
        assert_eq!(
            migrated.search, None,
            "V4 absolute search coords must be discarded"
        );
        // settings/settings_size は V4 でも絶対座標のまま意味を保つため引き継がれる。
        assert_eq!(migrated.settings, v4_state.settings);
        assert_eq!(migrated.settings_size, v4_state.settings_size);

        // (b) load_state_v5_in の副作用（save_state_in 呼び出し）により、
        // ディスク上のファイルは V5 として再保存されている。
        let raw = std::fs::read(&path).expect("read persisted window.bin");
        let reloaded_v5: WindowPlacementState =
            try_deserialize_with_header(&raw, WINDOW_MAGIC, WINDOW_VERSION_V5)
                .expect("persisted file should now deserialize as V5");
        assert_eq!(reloaded_v5, migrated);
        let as_v4: Result<WindowPlacementState, _> =
            try_deserialize_with_header(&raw, WINDOW_MAGIC, WINDOW_VERSION_V4);
        assert!(
            as_v4.is_err(),
            "persisted file should no longer be readable as V4"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn placement_state_roundtrip_header_v4() {
        let state = WindowPlacementState {
            search: Some(WindowPlacement { x: 120, y: 340 }),
            settings: Some(WindowPlacement { x: 640, y: 480 }),
            settings_size: Some(WindowSize {
                width: 760,
                height: 560,
            }),
        };
        let bytes =
            try_serialize_with_header(WINDOW_MAGIC, WINDOW_VERSION_V4, &state).expect("serialize");
        let restored: WindowPlacementState =
            try_deserialize_with_header(&bytes, WINDOW_MAGIC, WINDOW_VERSION_V4)
                .expect("deserialize");
        assert_eq!(state, restored);
    }

    #[test]
    fn placement_state_roundtrip_header_v5() {
        let state = WindowPlacementState {
            search: Some(WindowPlacement { x: 50, y: 80 }),
            settings: Some(WindowPlacement { x: 640, y: 480 }),
            settings_size: Some(WindowSize {
                width: 760,
                height: 560,
            }),
        };
        let bytes =
            try_serialize_with_header(WINDOW_MAGIC, WINDOW_VERSION_V5, &state).expect("serialize");
        let restored: WindowPlacementState =
            try_deserialize_with_header(&bytes, WINDOW_MAGIC, WINDOW_VERSION_V5)
                .expect("deserialize");
        assert_eq!(state, restored);
    }

    #[test]
    fn v4_data_not_loadable_as_v5() {
        // V4 data should not deserialize with V5 version check,
        // confirming that the migration path in load_state_v5 is needed.
        let state = WindowPlacementState {
            search: Some(WindowPlacement { x: 2560, y: 300 }),
            settings: Some(WindowPlacement { x: 100, y: 200 }),
            settings_size: None,
        };
        let bytes =
            try_serialize_with_header(WINDOW_MAGIC, WINDOW_VERSION_V4, &state).expect("serialize");
        let result: Result<WindowPlacementState, _> =
            try_deserialize_with_header(&bytes, WINDOW_MAGIC, WINDOW_VERSION_V5);
        assert!(result.is_err(), "V4 data should not load as V5");
    }

    // --- window.bin の線上表現の凍結 ---

    /// golden の fixture。値は欄ごとに変え（並べ替えが見える）、負の座標で zigzag 符号化を縛る。
    fn golden_window_state() -> WindowPlacementState {
        WindowPlacementState {
            search: Some(WindowPlacement { x: -1920, y: 300 }),
            settings: Some(WindowPlacement { x: 100, y: 200 }),
            settings_size: Some(WindowSize {
                width: 800,
                height: 600,
            }),
        }
    }

    /// 製品の書き手（`save_state_in`）の出力が、現行版の golden と 1 バイトも違わない。
    /// 版のバイトは golden に直書きしてあるので、`save_state_in` が書く版を変えても落ちる。
    #[test]
    fn window_bin_encoding_is_stable() {
        let dir = temp_dir("golden_encode");
        assert!(save_state_in(&golden_window_state(), &dir));
        assert_eq!(
            std::fs::read(dir.join("window.bin")).expect("read window.bin"),
            GOLDEN_WINDOW_V5,
            "window.bin の線上表現が変わった。意図的なら版を上げ、新しい版の golden を足して、\
             GOLDEN_WINDOW_V5 は旧版の凍結バイト列として残すこと（書き換えない）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 凍結した v5 を製品の読み手（`load_state_v5_in`）で読むと fixture に戻り、ファイルは書き換えない。
    #[test]
    fn frozen_v5_window_bin_loads_through_load_state_v5_in() {
        let dir = temp_dir("golden_decode_v5");
        let path = dir.join("window.bin");
        std::fs::write(&path, GOLDEN_WINDOW_V5).expect("write window.bin");
        assert_eq!(load_state_v5_in(&dir), Some(golden_window_state()));
        assert_eq!(
            std::fs::read(&path).expect("read back"),
            GOLDEN_WINDOW_V5,
            "現行版を読んだだけで window.bin を書き換えてはならない"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **凍結した v4 を製品の読み手で読む**: search（絶対座標）だけを捨て、settings は残し、
    /// v5 として書き戻す。書き戻したバイト列も凍結した v5 と比べる（書き戻しの版と線上表現を縛る）。
    #[test]
    fn frozen_v4_window_bin_migrates_through_load_state_v5_in() {
        let dir = temp_dir("golden_decode_v4");
        let path = dir.join("window.bin");
        std::fs::write(&path, GOLDEN_WINDOW_V4).expect("write window.bin");
        let migrated = load_state_v5_in(&dir).expect("v4 を読めること");
        assert_eq!(
            migrated,
            WindowPlacementState {
                search: None,
                ..golden_window_state()
            }
        );
        assert_eq!(
            std::fs::read(&path).expect("read back"),
            GOLDEN_WINDOW_V5_WITHOUT_SEARCH,
            "v4 から移した状態を v5 として書き戻すこと"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 復号できない `window.bin` を読んでも `None` になるだけで、読む段ではファイルを書き換えない。
    #[test]
    fn undecodable_window_bin_loads_none_and_is_not_rewritten() {
        let mut unknown_version = GOLDEN_WINDOW_V5.to_vec();
        unknown_version[4..8].copy_from_slice(&99u32.to_le_bytes());
        for (what, bytes) in [
            ("ヘッダーの無いバイト列", &b"not a window file"[..]),
            ("知らない版", &unknown_version[..]),
            (
                "途中で切れた v5",
                &GOLDEN_WINDOW_V5[..GOLDEN_WINDOW_V5.len() - 1],
            ),
            (
                "途中で切れた v4",
                &GOLDEN_WINDOW_V4[..GOLDEN_WINDOW_V4.len() - 1],
            ),
        ] {
            let dir = temp_dir("golden_undecodable");
            let path = dir.join("window.bin");
            std::fs::write(&path, bytes).expect("write window.bin");
            assert_eq!(load_state_v5_in(&dir), None, "{what}");
            assert_eq!(
                std::fs::read(&path).expect("read back"),
                bytes,
                "{what} を読んで window.bin を書き換えてはならない"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// v5 の golden。postcard の線上規則（`Option` のタグ・zigzag varint・宣言順の欄）から
    /// `golden_window_state` を手で符号化した。
    const GOLDEN_WINDOW_V5: &[u8] = &[
        87, 78, 68, 87, 5, 0, 0, 0, 1, 255, 29, 216, 4, 1, 200, 1, 144, 3, 1, 192, 12, 176, 9,
    ];

    /// v4 から移した状態（search なし）の v5。手で符号化した。
    const GOLDEN_WINDOW_V5_WITHOUT_SEARCH: &[u8] = &[
        87, 78, 68, 87, 5, 0, 0, 0, 0, 1, 200, 1, 144, 3, 1, 192, 12, 176, 9,
    ];

    /// v4 の凍結バイト列（search は絶対座標 2560, 300）。手で符号化した。v4 を postcard で導入した
    /// aa08b729 の `WindowPlacementState` は、欄の並びも型も現行と同じである。
    const GOLDEN_WINDOW_V4: &[u8] = &[
        87, 78, 68, 87, 4, 0, 0, 0, 1, 128, 40, 216, 4, 1, 200, 1, 144, 3, 1, 192, 12, 176, 9,
    ];

    const P: WindowPlacement = WindowPlacement { x: 10, y: 20 };
    const Q: WindowPlacement = WindowPlacement { x: 30, y: 40 };

    /// 読むのは最初の 1 回だけで、無かったことも覚える（#1446）。
    #[test]
    fn search_placement_cache_reads_the_file_once() {
        let mut cache = SearchPlacementCache { known: None };
        let mut reads = 0;
        assert_eq!(
            cache.load_with(|| {
                reads += 1;
                None
            }),
            None
        );
        assert_eq!(
            cache.load_with(|| {
                reads += 1;
                Some(P)
            }),
            None
        );
        assert_eq!(reads, 1);
    }

    /// 同じ値は書かず、違う値だけを書き、書いた値を次の読みへ返す。
    #[test]
    fn search_placement_cache_writes_only_changes() {
        let mut cache = SearchPlacementCache { known: None };
        let mut writes = Vec::new();
        cache.save_with(P, |p| {
            writes.push(p);
            true
        });
        cache.save_with(P, |p| {
            writes.push(p);
            true
        });
        cache.save_with(Q, |p| {
            writes.push(p);
            true
        });
        assert_eq!(writes, [P, Q]);
        assert_eq!(
            cache.load_with(|| panic!("写しがあるので読まない")),
            Some(Q)
        );
    }

    /// 書けなかった値は覚えない——覚えると、次の hide でも書き直さなくなる。
    #[test]
    fn search_placement_cache_retries_after_a_failed_write() {
        let mut cache = SearchPlacementCache { known: None };
        let mut writes = 0;
        cache.save_with(P, |_| {
            writes += 1;
            false
        });
        cache.save_with(P, |_| {
            writes += 1;
            true
        });
        assert_eq!(writes, 2);
    }
}
