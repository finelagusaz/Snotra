//! フォントファイルのバイト列を、ファイルのメモリマップで（できなければ読んでヒープへ写して）持つ。
//!
//! メモリマップしたページはヒープに無いので、private commit に載らない（#1449）。消費者は
//! 検索ウィンドウ（`src-tauri` の `egui_shell/font_stack.rs`。同じファイルを 1 回だけ開くキャッシュを
//! 上に持つ）と設定画面（`snotra-settings` の `font.rs`）である。返す [`FontBytes`] は
//! `epaint::text::Blob` と同じ型なので、`egui::FontData::from_blob` へそのまま渡せる。

#[cfg(windows)]
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// フォントのバイト列。`epaint::text::Blob` と同じ型である。
pub type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// [`load`] がバイト列をどう持ったか。メモリマップしたものだけを、呼び出し側が先に読み流す（[`warm_page_cache`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loaded {
    /// ファイルをメモリマップした（[`MappedFont`]）。
    Mapped,
    /// メモリマップできず、読んでヒープへ写した。
    Copied,
}

/// `path` のフォントファイルを、メモリマップして（できなければ読んで写して）返す。読めなければ `None`。
///
/// Windows 以外は書き込みを拒む共有モードを持たないので、メモリマップせずに読んで写す。
pub fn load(path: &Path) -> Option<(FontBytes, Loaded)> {
    #[cfg(windows)]
    if let Some(mapped) = map_font_file(path) {
        return Some((Arc::new(mapped) as FontBytes, Loaded::Mapped));
    }
    Some((
        Arc::new(std::fs::read(path).ok()?) as FontBytes,
        Loaded::Copied,
    ))
}

/// `path` のファイルを先頭から読み流し、ページを OS のファイルキャッシュへ載せる（読んだ中身は捨てる）。
/// 読んだバイト数を返す。
///
/// メモリマップしたフォントは、字形を初めて使うときにそのページをファイルから読む。キャッシュが
/// 冷えていると、その読み込みを UI スレッドがその場で待つ。先に読み流しておけば、その待ちが
/// キャッシュからの写しに変わる。ファイルのページはキャッシュに載るだけで、プロセスの working set には
/// 載らない。時間がかかるので、UI スレッドの外で呼ぶ。
pub fn warm_page_cache(path: &Path) -> std::io::Result<u64> {
    drain(std::fs::File::open(path)?)
}

/// [`drain`] が一度に読む大きさ。
const WARM_BUF_LEN: usize = 256 * 1024;

/// `reader` を終わりまで読み、読んだバイト数を返す。
fn drain(mut reader: impl std::io::Read) -> std::io::Result<u64> {
    let mut buf = vec![0u8; WARM_BUF_LEN];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            return Ok(total);
        }
        total += n as u64;
    }
}
/// メモリマップしたフォントファイル。開いたハンドルを、メモリマップと同じ値の中に持つ。
///
/// フィールドは `map` を先に置く（drop は宣言順なので、メモリマップを解いてからハンドルを閉じる）。
#[cfg(windows)]
struct MappedFont {
    map: memmap2::Mmap,
    /// 書き込みを拒む共有モードで開いたハンドル。メモリマップの中身を変えさせない根拠（[`map_font_file`]）。
    _file: File,
}

#[cfg(windows)]
impl AsRef<[u8]> for MappedFont {
    fn as_ref(&self) -> &[u8] {
        &self.map
    }
}

/// `path` を、書き込みを拒む共有モードで開いてメモリマップする。メモリマップしないときは `None`
/// を返し、呼び出し側が読んで写す。
#[cfg(windows)]
fn map_font_file(path: &Path) -> Option<MappedFont> {
    let (map, file) = map_shared(path)?;
    Some(MappedFont { map, _file: file })
}

/// `path` を書き込みを拒む共有モードで開いてメモリマップする。フォントと `index.bin`（#1563）の
/// 両方がこの関数を通る。メモリマップしないとき（ローカルの固定ドライブでない・クラウドの
/// プレースホルダ・長さ 0・開けない）は `None` を返し、呼び出し側が読んで写す。
///
/// **返す `File` はメモリマップより後に閉じること**（同じ値に入れ、宣言順で `Mmap` を先に置く）。
/// 中身が変わらないことの根拠は、そのハンドルにある（下の `SAFETY`）。
#[cfg(windows)]
pub(crate) fn map_shared(path: &Path) -> Option<(memmap2::Mmap, File)> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};

    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() == 0 || !maps_on(drive_type_of(&file)?, meta.file_attributes()) {
        return None;
    }
    // SAFETY: メモリマップの背後のファイルは、`FILE_SHARE_WRITE` を含まない共有モードで開いた `file` が
    // 生きている間、他のハンドルから書き込みのために開けない（OS が拒む）。書き込みのために開いている
    // 他のハンドルが既に在れば、`file` の open 自体が共有違反で失敗する。削除と名前の変更は許す。
    // どちらもディレクトリの項目を外すだけで、メモリマップが指す中身は閉じるまで残る（#1449 で実測。
    // 自プロセスが `index.bin` を tmp → rename で置き換える形は `index.bin` の列ファイルのテスト
    // `saving_while_the_index_is_mapped_replaces_the_file` が守る）。
    // `file` は呼び出し側がメモリマップと同じ値に入れ、メモリマップより先に閉じない。ページの読み込みに
    // 失敗しうる場所（ネットワーク・クラウドのプレースホルダ）は `maps_on` が除く。
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some((map, file))
}

/// 開いたハンドルが指すボリュームの種類（`GetDriveTypeW` の値）。パスの文字列ではなく
/// ハンドルから引く——ドライブ文字の付け替え・ジャンクション・UNC を綴りでは見分けられないため。
#[cfg(windows)]
fn drive_type_of(file: &File) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetDriveTypeW, GetFinalPathNameByHandleW, VOLUME_NAME_GUID,
    };

    let handle = HANDLE(file.as_raw_handle());
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: `handle` は `file` が生きている間有効で、`buf` は呼び出しの間だけ貸す。
        let n = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, VOLUME_NAME_GUID) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            buf.truncate(n);
            break;
        }
        // 足りなければ、戻り値が終端を含む必要な長さを示す。
        buf.resize(n, 0);
    }
    // `\\?\Volume{GUID}\…` の、ボリュームのルート（`}\` まで）だけを渡す。
    let path = String::from_utf16_lossy(&buf);
    let root_end = path.find("}\\")? + 2;
    let root: Vec<u16> = path[..root_end].encode_utf16().chain([0]).collect();
    // SAFETY: `root` は NUL で終わり、呼び出しの間生きている。
    Some(unsafe { GetDriveTypeW(windows::core::PCWSTR(root.as_ptr())) })
}

/// 開いたハンドルが指すボリュームが、**開いているファイルを POSIX の意味論で削除・置き換えられるか**
/// （`FILE_SUPPORTS_POSIX_UNLINK_RENAME`）。判定できないときは `false`。
///
/// メモリマップしたファイルを自プロセスが tmp → rename で置き換える書き手（`index.bin`・#1563）は、
/// この判定が偽のボリュームではマップしない。POSIX の意味論の無い削除と置き換えは、マップ中のファイルに
/// 対して `ERROR_ACCESS_DENIED` で失敗する（#1563 で、NTFS の上で非 POSIX の API を直に当てて実測）。
#[cfg(windows)]
pub(crate) fn replaces_while_open(file: &File) -> bool {
    // `FILE_SUPPORTS_POSIX_UNLINK_RENAME`。定数を持つ feature を有効にしていないので値で書く。
    const POSIX_UNLINK_RENAME: u32 = 0x0000_0400;
    volume_info_of(file).is_some_and(|(flags, _)| flags & POSIX_UNLINK_RENAME != 0)
}

/// 開いたハンドルが指すボリュームのファイルシステムのフラグと名前（`GetVolumeInformationByHandleW`）。
#[cfg(windows)]
fn volume_info_of(file: &File) -> Option<(u32, String)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;

    let mut flags = 0u32;
    let mut name = [0u16; 64];
    // SAFETY: ハンドルは `file` が生きている間有効で、`flags` と `name` は呼び出しの間だけ貸す。
    unsafe {
        GetVolumeInformationByHandleW(
            HANDLE(file.as_raw_handle()),
            None,
            None,
            None,
            Some(&mut flags),
            Some(&mut name),
        )
    }
    .ok()?;
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some((flags, String::from_utf16_lossy(&name[..len])))
}

/// メモリマップしてよい場所か。ローカルの固定ドライブで、クラウドのプレースホルダ・オフラインでないこと。
///
/// メモリマップのページを読み込めないとプロセスが落ちる（`EXCEPTION_IN_PAGE_ERROR`。release は
/// panic=abort で捕まえられない）。読み込みが失敗しうる場所を除き、判定できないときもメモリマップしない。
/// USB で繋いだ外付けのディスクも固定ドライブと報告されることがあり、起動中に抜くと落ちうる（受容する残余）。
#[cfg(windows)]
fn maps_on(drive_type: u32, attributes: u32) -> bool {
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };
    // `DRIVE_FIXED`（`GetDriveTypeW` の値）。定数を持つ feature を有効にしていないので値で書く。
    const DRIVE_FIXED: u32 = 3;
    let remote = (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_OFFLINE)
        .0;
    drive_type == DRIVE_FIXED && attributes & remote == 0
}
