use super::{Loaded, load};
use std::path::PathBuf;

/// テストごとの一時ディレクトリ（`%TEMP%` の下。実 `%APPDATA%\Snotra` には触れない）。
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("snotra-font-file-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリを作れない");
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).expect("一時ファイルを書けない");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
fn sample_bytes() -> Vec<u8> {
    (0..64 * 1024u32).map(|i| (i * 7 + 3) as u8).collect()
}

#[cfg(windows)]
#[test]
fn mapped_file_refuses_writes_but_survives_delete_and_replace() {
    // 書き込みを拒む共有モードの帰結（`map_font_file` の SAFETY）。書き込みでは開けず、
    // 退避・同じ名前での置き換え・削除は通り、そのあともメモリマップの中身は元のままである。
    let dir = TempDir::new("share");
    let bytes = sample_bytes();
    let path = dir.write("font.bin", &bytes);
    let (loaded, how) = load(&path).expect("読める");
    // **経路を assert する。** 判定が常に「メモリマップしない」を返しても、以下は写しで全部通る。
    assert_eq!(
        how,
        Loaded::Mapped,
        "ローカルの固定ドライブのファイルはメモリマップする"
    );

    assert!(
        std::fs::OpenOptions::new().write(true).open(&path).is_err(),
        "メモリマップ中のファイルを書き込みのために開けてしまう（中身を書き換えられる）"
    );
    let moved = dir.0.join("moved.bin");
    std::fs::rename(&path, &moved).expect("メモリマップ中でも名前を変えられる");
    std::fs::write(&path, b"replaced").expect("同じ名前へ新しい中身を書ける");
    std::fs::remove_file(&moved).expect("メモリマップ中でも削除できる");
    assert_eq!(
        (*loaded).as_ref(),
        &bytes[..],
        "削除・置き換えの後にメモリマップの中身が変わった"
    );
}

#[test]
fn load_copies_empty_file_and_rejects_missing_path() {
    let dir = TempDir::new("edge");
    let path = dir.write("empty.bin", &[]);
    let (loaded, how) = load(&path).expect("長さ 0 も読める");
    assert_eq!(how, Loaded::Copied, "長さ 0 はメモリマップせず読んで写す");
    assert!((*loaded).as_ref().is_empty());
    assert!(load(&dir.0.join("missing.bin")).is_none());
}

#[cfg(windows)]
#[test]
fn maps_on_accepts_only_local_fixed_and_present_files() {
    use super::maps_on;
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };
    // `GetDriveTypeW` の値: 0 不明・1 ルートなし・2 リムーバブル・3 固定・4 リモート・5 CD-ROM・6 RAM ディスク。
    assert!(maps_on(3, 0));
    assert!(maps_on(3, FILE_ATTRIBUTE_NORMAL.0));
    for drive in [0, 1, 2, 4, 5, 6] {
        assert!(
            !maps_on(drive, 0),
            "drive type {drive} をメモリマップしてしまう"
        );
    }
    for attr in [
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
    ] {
        assert!(
            !maps_on(3, attr.0),
            "属性 {:#x} のファイルをメモリマップしてしまう",
            attr.0
        );
    }
}

#[cfg(windows)]
#[test]
fn load_maps_japanese_system_font() {
    // 実フォントでもメモリマップの経路を通ることを見る。不在なら skip する（CI の runner には
    // 和文フォントが無いことがある。沈黙させず理由を出す）。
    let path = std::path::Path::new("C:/Windows/Fonts/YuGothM.ttc");
    let Ok(bytes) = std::fs::read(path) else {
        eprintln!("skip: YuGothM.ttc が無いためメモリマップの検査を実施していない");
        return;
    };
    let (loaded, how) = load(path).expect("読める");
    assert_eq!(
        how,
        Loaded::Mapped,
        "システムフォントをメモリマップできず写した"
    );
    assert_eq!((*loaded).as_ref(), &bytes[..]);
}

/// 読まれたバイト数を数える reader。
struct Counting<R> {
    inner: R,
    consumed: usize,
}

impl<R: std::io::Read> std::io::Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.consumed += n;
        Ok(n)
    }
}

#[test]
fn drain_reads_to_the_end_across_buffer_boundaries() {
    // 一度に読む大きさ（`WARM_BUF_LEN`）を跨ぐ長さで、本当に最後まで読んだかを reader の側で数える
    // （戻り値だけを見ると、読まずに長さを返す実装でも通る）。
    let len = super::WARM_BUF_LEN * 2 + 1;
    let mut reader = Counting {
        inner: std::io::Cursor::new(vec![7u8; len]),
        consumed: 0,
    };
    let returned = super::drain(&mut reader).expect("読める");
    assert_eq!(reader.consumed, len, "最後まで読んでいない");
    assert_eq!(returned, len as u64, "読んだ量と違う値を返した");
}

#[test]
fn warm_page_cache_rejects_missing_path() {
    let dir = TempDir::new("warm");
    assert!(super::warm_page_cache(&dir.0.join("missing.bin")).is_err());
}

/// **NTFS は開いたままのファイルを置き換えられると判定する**（`replaces_while_open`）。判定が常に
/// 偽を返す退行では、`index.bin` を黙ってマップしなくなる（v11 のテストの `mappable_dir` は同じ判定を
/// 通るので、そのテストでは気づかない）。NTFS 以外の一時ディレクトリでは確かめない。
#[cfg(windows)]
#[test]
fn ntfs_replaces_files_while_they_are_open() {
    let dir = TempDir::new("posix");
    let path = dir.write("probe.bin", b"x");
    let file = std::fs::File::open(&path).expect("開ける");
    let (_, fs_name) = super::volume_info_of(&file).expect("ボリュームの情報を引ける");
    if fs_name == "NTFS" {
        assert!(super::replaces_while_open(&file));
    }
}
