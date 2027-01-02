//! ファイルアイコンのオンデマンド抽出（`SHGetFileInfoW` → PNG バイト列）とキャッシュ永続化
//! （`icons.bin`）。
//!
//! 検索結果表示時に遅延ロードする。`icons.bin` は src-tauri の資源（snotra-core は触れない）。
//! `invalidate_icon_cache` はメモリ内キャッシュと `icons.bin` を単一ロック内で原子的に無効化し、
//! 並行ロードが旧ファイルをメモリへ戻す TOCTOU を防ぐ（#522）。

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

use snotra_core::binfmt::BinFile;
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, SelectObject,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SearchPathW};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// 抽出するアイコンのテクスチャの一辺（px）。results の行はテクスチャをこの一辺のまま描く
/// （アイコン枠 `layout::ICON_FRAME_SIZE` より大きいが、縮めると補間でぼやけるので縮めない・#1582）。
pub(crate) const ICON_SIZE: i32 = 16;
const ICON_MAGIC: [u8; 4] = *b"ICON";
const ICON_VERSION: u32 = 5; // v4: base64 String, v5: raw PNG bytes

// `png` は挿入順を保持する `IndexMap`。HashMap と postcard の wire 形式は byte 互換
// （どちらも serde の `serialize_map`）なので `ICON_VERSION` バンプ不要で、旧 v5 `icons.bin`
// も読める。挿入順保持により FIFO 退避（最古から pop）と順序の永続化が自然に成立する。
#[derive(Serialize, Deserialize, Default)]
struct IconCacheData {
    png: IndexMap<String, Vec<u8>>,
}

/// パス → PNG バイト列のキャッシュ。
///
/// **掃除の機構と、それが残す受容残余はここが正本である。**
///
/// **キーを選び取って間引く機構は [`Self::enforce_cap`] の FIFO ただ 1 つである**
/// （#996 で索引照合の剪定を撤去した。**丸ごとの破棄は別経路が持つ**——数えずに指すのは、
/// `None` を書く側が増減しても陳腐化させないためである）。
/// ゆえに**索引に無いキーは `cap` 件を上限に残りうる——それは受容する**。害が有界なのは cap の
/// おかげであって、片づけの保証があるからではない。**correctness は剪定が担っていなかった**：
/// stale なアイコンの防御は [`invalidate_icon_cache`] であり、パスが消えて別のファイルが同じ
/// パスにできた場合、そのパスは索引に**在る**ので剪定は元々残していた。撤去の根拠と実測値は
/// `PERFORMANCE.md`「撤去: アイコン剪定そのもの」が正本（**数値をここへ写さない**——再測定
/// された日にこの行だけが古くなる）。
///
/// **件数の上限（`cap`）をフィールドに持たない。** 値は設定から導く
/// （`Config::icon_cache_cap()`）ので、使う側が取得のたびに読んで渡す。読み込んだときの値を
/// 持ち続けると、設定を変えても上限が変わらない（#1687）。
pub struct IconCache {
    data: IconCacheData,
    dirty: bool,
}

impl IconCache {
    /// 永続化済みキャッシュのロードを試み、失敗時は空キャッシュを返す。アイコン抽出では決してブロックしない。
    /// `cap` 超過の既存 `icons.bin` はロード時点で切り詰め、常駐メモリを即時に頭打ちにする。
    pub fn load(cap: usize) -> Self {
        let data = icon_bin_file()
            .and_then(|bf| bf.load::<IconCacheData>())
            .unwrap_or_default();
        let mut cache = Self { data, dirty: false };
        // ロード時点で cap を適用。切り詰めたら dirty を立て、次回 save で永続側も頭打ちにする。
        cache.enforce_cap(cap);
        cache
    }

    /// パスに対応するキャッシュ済み PNG バイト列を返す（読み取り専用・抽出はしない）。
    /// **read-only を厳守**: アクセス順を更新しない（更新すると検索 Step1 の read lock が
    /// write lock に変質し性能退行する）。退避は [`Self::enforce_cap`]（`&mut self`）だけが行う。
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.data.png.get(path).map(|v| v.as_slice())
    }

    /// Insert extracted PNG bytes into the cache, enforce the cap, and mark dirty.
    pub fn insert(&mut self, path: String, png: Vec<u8>, cap: usize) {
        self.data.png.insert(path, png);
        self.enforce_cap(cap);
        self.dirty = true;
    }

    /// 件数上限を適用し、超過分を挿入順で最古から一括退避する。退避した件数を返す。
    /// 退避が発生したときのみ dirty を立てる（無駄な save を避ける）。
    pub(crate) fn enforce_cap(&mut self, cap: usize) -> usize {
        let excess = self.data.png.len().saturating_sub(cap);
        if excess > 0 {
            // 先頭（最古挿入）から excess 件を一括退避（O(n) 一括）。
            self.data.png.drain(0..excess);
            self.dirty = true;
        }
        excess
    }

    /// Save to disk if entries were added or evicted since last save.
    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        if let Some(bf) = icon_bin_file()
            && bf.save(&self.data)
        {
            self.dirty = false;
        }
    }
}

/// 別モジュールのテストが、`icons.bin` を読まずにキャッシュを組んで中を見るための口。
#[cfg(test)]
impl IconCache {
    /// `keys` をこの順に挿入済みで、保存の要求が無い（dirty でない）キャッシュ。
    pub(crate) fn clean_with_keys(keys: &[&str]) -> Self {
        let mut data = IconCacheData::default();
        for key in keys {
            data.png.insert((*key).to_string(), vec![0]);
        }
        Self { data, dirty: false }
    }

    /// 保持しているキー（挿入順）。
    pub(crate) fn keys(&self) -> Vec<&str> {
        self.data.png.keys().map(String::as_str).collect()
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }
}

/// アイコン抽出が失敗した段階（#692）。**`None` に潰すと「アイコンが無い」と
/// 「一時的に取れなかった」が区別できず、呼び出し側が恒久的な欠落として latch する。**
/// 失敗の 3 分類は `is_transient` が担う（呼び出し側が再試行の可否を決める材料）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconFailure {
    ComInitFailed(i32),
    /// `SHGetFileInfoW` が 0 を返した（パス不在・アクセス不可を含む）。
    ShellQueryFailed(u32),
    /// 戻り値は非 0 だが HICON が無効。
    NoIconHandle,
    /// `GetIconInfo` 失敗。
    IconInfoFailed(u32),
    /// `CreateCompatibleDC` 失敗（GDI リソース枯渇の疑い）。
    CreateDcFailed(u32),
    /// カラービットマップが無い（モノクロアイコン）。
    NoColorBitmap,
    /// `GetDIBits` が 0 行を返した（**従来は戻り値を捨てていた**）。
    GetDiBitsFailed(u32),
    /// 取得できたが全画素ゼロ。
    AllPixelsZero,
    /// PNG エンコード失敗。
    PngEncodeFailed,
}

impl IconFailure {
    /// 再試行で解消しうるか。`false` は「このパスにアイコンは無い」に近い恒久的失敗。
    pub fn is_transient(self) -> bool {
        match self {
            Self::ComInitFailed(_) => true,
            Self::CreateDcFailed(_) | Self::GetDiBitsFailed(_) | Self::IconInfoFailed(_) => true,
            Self::NoIconHandle => true,
            // 共有が応答しないと 1 回だけで約 40 秒かかる。6 回試しても回復しなかった (#1699)。
            Self::ShellQueryFailed(_) => false,
            // モノクロ・全ゼロ・エンコード失敗はそのアイコン固有で、再試行しても同じ。
            Self::NoColorBitmap | Self::AllPixelsZero | Self::PngEncodeFailed => false,
        }
    }
}

// 初回の並行呼び出しが HICON を取りこぼすため、実在のパスに触れずに一度だけ通す。
// 標準のフォルダの絵もここで取る。同じ直列化に乗せ、抜けた呼び出し側が必ず結果を見られるようにする。
pub(crate) fn prime_icon_shell() {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::UI::Shell::SHGFI_USEFILEATTRIBUTES;
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        let mut info = SHFILEINFOW::default();
        // SAFETY: 名前は終端付きで、info は呼び出し中有効。受け取った HICON はここで破棄する。
        unsafe {
            let result = SHGetFileInfoW(
                windows::core::w!("snotra.exe"),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
            );
            if result == 0 || info.hIcon.is_invalid() {
                crate::commands::trace_command(
                    "icon:prime_failed",
                    serde_json::json!({"result":result}),
                );
            }
            if !info.hIcon.is_invalid() {
                let _ = DestroyIcon(info.hIcon);
            }
        }
        load_generic_folder();
    });
}

static GENERIC_FOLDER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// 標準のフォルダの絵（PNG）。用意が済むまでと、用意に失敗したプロセスでは `None`。
pub(crate) fn generic_folder_png() -> Option<&'static [u8]> {
    GENERIC_FOLDER.get().map(Vec::as_slice)
}

fn load_generic_folder() {
    let png = retry_missing_handle(extract_generic_folder_once)
        .and_then(|data| bgra_to_png(&data).ok_or(IconFailure::PngEncodeFailed));
    match png {
        Ok(png) => {
            let _ = GENERIC_FOLDER.set(png);
        }
        Err(reason) => crate::commands::trace_command(
            "icon:generic_folder_failed",
            serde_json::json!({"reason":format!("{reason:?}")}),
        ),
    }
}

/// 実在のパスに触れず、フォルダの属性だけから絵を取る。
fn extract_generic_folder_once() -> Result<IconData, IconFailure> {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
    use windows::Win32::UI::Shell::SHGFI_USEFILEATTRIBUTES;
    shell_icon(
        windows::core::w!("folder"),
        FILE_ATTRIBUTE_DIRECTORY,
        SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
    )
}

/// フォルダの行を標準の絵のままにしてよいか。偽なら個別に取る。標準の絵が無ければ常に偽。
///
/// 属性を読めないフォルダ（もう無い・共有が応答しない）も真にする。シェルへ問い合わせ直しても
/// 絵は取れず、応答しない共有では待ちが二重になる (#1699)。
pub(crate) fn uses_generic_folder(path: &str) -> bool {
    generic_folder_png().is_some() && may_look_generic(path) && {
        use windows::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: wide は終端付きで、呼び出し中有効。
        let attrs = unsafe { GetFileAttributesW(windows::core::PCWSTR(wide.as_ptr())) };
        attrs == INVALID_FILE_ATTRIBUTES || are_generic_folder_attributes(attrs)
    }
}

/// 属性に現れない理由で別の絵になるもの（ドライブ自身・共有のルート・名前が `.{CLSID}` で終わる
/// フォルダ）を除く。
fn may_look_generic(path: &str) -> bool {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let name = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let plain = trimmed.replace('/', r"\");
    let is_share_root = plain
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| {
            plain
                .strip_prefix(r"\\")
                .filter(|rest| !rest.starts_with('?'))
        })
        .is_some_and(|rest| rest.split('\\').count() <= 2);
    !trimmed.ends_with(':') && !is_share_root && !(name.contains(".{") && name.ends_with('}'))
}

/// 許す属性を並べる。知らない属性が立っていれば個別に取る。独自アイコンは READONLY か SYSTEM、
/// 圧縮のフォルダは COMPRESSED が立つ（規則の実測は `PERFORMANCE.md`「採用: フォルダの行を最初から標準の絵で描く」）。
fn are_generic_folder_attributes(attrs: u32) -> bool {
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
        FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
    };
    let allowed = FILE_ATTRIBUTE_DIRECTORY
        | FILE_ATTRIBUTE_ARCHIVE
        | FILE_ATTRIBUTE_HIDDEN
        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
    attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && attrs & !allowed.0 == 0
}

// 各 STA の初回を、ネットワーク上にもありうる検索結果ではなく読み込み済みのシステム DLL で済ませる。
pub(crate) fn prime_icon_worker() {
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let mut path = [0u16; 260];
    // SAFETY: kernel32 はプロセスの存続中ロード済み。借りたハンドルは解放しない。
    let len = unsafe {
        let Ok(module) = GetModuleHandleW(windows::core::w!("kernel32.dll")) else {
            return;
        };
        GetModuleFileNameW(Some(module), &mut path) as usize
    };
    if len > 0
        && len < path.len()
        && let Err(reason) = extract_icon(&String::from_utf16_lossy(&path[..len]))
    {
        crate::commands::trace_command(
            "icon:worker_prime_failed",
            serde_json::json!({"reason":format!("{reason:?}")}),
        );
    }
}

/// Extract PNG bytes for a path without holding any lock.
pub fn extract_png(path: &str) -> Result<Vec<u8>, IconFailure> {
    let icon_data = extract_icon(path)?;
    bgra_to_png(&icon_data).ok_or(IconFailure::PngEncodeFailed)
}

/// Managed state for icon cache
pub type IconCacheState = Mutex<Option<IconCache>>;

/// メモリ内キャッシュだけを捨てる（`icons.bin` は残す）。
///
/// **[`invalidate_icon_cache`] との違いはファイルを消さないことである。** 撃つのは
/// 「アイコン表示を無効にした」ときで、そのとき `icons.bin` を消す理由は無い——中身は stale
/// ではなく、再有効化すれば [`IconCache::load`] がそのまま読み戻せる。手放したいのは
/// **常駐 RAM だけ**である（掃除の機構と受容する残余は [`IconCache`] の doc が正本）。
///
/// **呼ぶのは `config_watcher::apply_config_change` の true → false のエッジ 1 か所である。**
/// エッジで撃つのは、この破棄が**向きを持つ**からである——`false → true` では捨てるものが
/// 無い。かつては `show_icons` を `IndexInputs` に載せて索引再構築の drain 上で撃っていたが、
/// **向きを持たない機構（`IndexInputs` の不一致）で向きのある契機を運んでいた**ため、
/// アイコン表示を戻すだけでも 313,028 件の全再構築が走っていた（撤去の記録は
/// `PERFORMANCE.md` が正本）。
///
/// **`commands::icon::ensure_icon_cache_loaded_if_enabled` にも同じ `None` 化があるが、
/// そちらには寄りかかれない**——起こすのは `load_icon_pngs` だけで、その呼び出し元
/// （`egui_shell::results_view` の `request_icons_for_results`）が `!show_icons` で早期 return
/// する。**「決して通らない」とまでは書けない**（両者が読む `show_icons` は出所が違い、
/// ガードを通った要求が切り替えを跨げば偽のまま着く）が、破棄の保証としては数えられない。
pub fn drop_icon_cache(icons: &IconCacheState) {
    *icons.lock().unwrap() = None;
}

fn icon_bin_file() -> Option<BinFile> {
    BinFile::new(ICON_MAGIC, ICON_VERSION, "icons.bin")
}

/// アイコンキャッシュをメモリ内・ディスク両方で無効化する。索引の再構築で走査するとき
/// （`indexing::drain_index` の走査の分岐・#1456）に呼ぶ。**背景再スキャンの spawn と結果適用は
/// #1001 で撤去済みで、現在この関数の呼び出し元はここ 1 つだけである。**
/// メモリ内 `IconCacheState` を `None` にし、`icons.bin` を削除する。
/// 両方やらないと、ファイルだけ消してもメモリ内の古いアイコンが終了時の
/// `save_if_dirty` で再永続化される。
/// 両操作は**単一 lock 内で原子的に**行う（#522）。
pub fn invalidate_icon_cache(icons: &IconCacheState) {
    invalidate_icon_cache_with(icons, icon_bin_file());
}

/// テスト可能な内部実装。`bin_file` を `None` で渡すとファイル削除をスキップする。
///
/// **ファイル削除まで lock 保持中に行う**（#522）。旧実装の「None 化 → unlock →
/// 削除」では、unlock〜削除のウィンドウで `ensure_icon_cache_loaded_if_enabled`（同じ lock で
/// None 検知 → `icons.bin` ロード）が削除直前の旧ファイルをメモリへ戻せた
/// （実測 17/2000 回）。削除 → None 化を同一 critical section に置くことで、
/// **`remove()` が成功した場合**「None の観測 = `icons.bin` は削除済み」が成立し、
/// 旧データの再ロード・終了時 `save_if_dirty` での再永続化が構造的に起こらない。
/// `remove()` 失敗時（AV の sharing violation 等）は次ロードが旧ファイルを読む —
/// これは修正前から存在する既知の残余で #522 のスコープ外。
/// `remove()` は既定では `%APPDATA%` へのローカル `remove_file` 1 回で、lock 内 I/O として軽量
/// （`SNOTRA_CONFIG_DIR` で保存先を遠い場所へ向けた場合はこの前提が崩れる・`SPEC.md` §13）。
fn invalidate_icon_cache_with(icons: &IconCacheState, bin_file: Option<BinFile>) {
    let mut guard = icons.lock().unwrap();
    if let Some(bf) = bin_file {
        bf.remove();
    }
    *guard = None;
}

struct IconData {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

/// bare name ("explorer.exe") を PATH から検索してフルパスに解決する。
/// パス区切り文字やドライブレターを含む場合はそのまま返す。
fn resolve_to_full_path(path: &str) -> String {
    if path.contains('\\') || path.contains('/') || path.contains(':') {
        return path.to_string();
    }
    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buffer = vec![0u16; 512];
        let len = SearchPathW(
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR(wide.as_ptr()),
            windows::core::PCWSTR::null(),
            Some(&mut buffer),
            None,
        );
        if len > 0 {
            String::from_utf16_lossy(&buffer[..len as usize])
        } else {
            path.to_string()
        }
    }
}

/// アイコンを抽出する。**`NoIconHandle` は 1 回だけ即時リトライする**（#692）。
///
/// `SHGetFileInfoW` は**成功（非 0）を返しながら HICON を返さない**ことがある——プロセス
/// ごとに、シェルのアイコンキャッシュがコールドな状態で出す初回要求で起きる。実測（#692）:
///
/// - 実機 1 セッションで 17 件が `NoIconHandle`（いずれも `exists=true`）
/// - 396 パス × 6 周のうち**失敗するのは周 1 だけ**（16 件 → 以降 0 件）。新しいプロセスで
///   再び周 1 が失敗する＝**キャッシュはプロセスごと**
/// - **0ms の即時リトライで 15/15 回復**（待ち時間は不要。回復しない残り 2 件はパスが実在
///   しないもので、これは恒久的失敗として正しい）
///
/// リトライしないと呼び出し側が「アイコンが無い」と解釈して恒久的に latch し、その行は
/// グレーのプレースホルダのままになる（本 issue の症状）。
fn extract_icon(path: &str) -> Result<IconData, IconFailure> {
    retry_missing_handle(|| extract_icon_once(path))
}

fn retry_missing_handle(
    extract: impl Fn() -> Result<IconData, IconFailure>,
) -> Result<IconData, IconFailure> {
    // 3 回まで（= リトライ 2 回）。実測では 2 回目でほぼ全て成功するが、並列負荷下の
    // run によっては 1 リトライ後も数件残ったため 1 回ぶん余裕を持たせる。**待ち時間は
    // 置かない**（0ms リトライで回復することを実測済み・待っても回復率は変わらない）。
    // リトライするのは `NoIconHandle` だけ——`ShellQueryFailed`（パス不在）は何度呼んでも
    // 同じで、無駄なシェル問い合わせを増やすだけである（実測: 6 回試しても回復しない）。
    let mut last = extract();
    for _ in 0..2 {
        if !matches!(last, Err(IconFailure::NoIconHandle)) {
            break;
        }
        last = extract();
    }
    last
}

fn extract_icon_once(path: &str) -> Result<IconData, IconFailure> {
    if crate::trace::spike::bind_enabled()
        && let Some(result) = known_link::icon(path)
    {
        return result;
    }
    let resolved = resolve_to_full_path(path);
    let wide_path: Vec<u16> = resolved.encode_utf16().chain(std::iter::once(0)).collect();
    shell_icon(
        windows::core::PCWSTR(wide_path.as_ptr()),
        FILE_FLAGS_AND_ATTRIBUTES(0),
        SHGFI_ICON | SHGFI_SMALLICON,
    )
}

/// 試作。`.lnk` の有無と情報を先に調べ、シェルに途中のフォルダを 1 つずつ調べさせない。
mod known_link {
    use super::{IconData, IconFailure, shell_icon};
    use std::cell::Cell;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PATH_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_FLAGS_AND_ATTRIBUTES, FindClose, FindFirstFileW,
        WIN32_FIND_DATAW,
    };
    use windows::Win32::System::Com::{CoTaskMemFree, CreateBindCtx};
    use windows::Win32::UI::Shell::{
        IFileSystemBindData, IFileSystemBindData_Impl, SHGFI_ICON, SHGFI_PIDL, SHGFI_SMALLICON,
        SHParseDisplayName, STR_FILE_SYS_BIND_DATA,
    };
    use windows::core::{PCWSTR, implement};

    #[implement(IFileSystemBindData)]
    struct Known(Cell<WIN32_FIND_DATAW>);

    impl IFileSystemBindData_Impl for Known_Impl {
        fn SetFindData(&self, data: *const WIN32_FIND_DATAW) -> windows::core::Result<()> {
            // SAFETY: シェルが有効なポインタを渡す契約。
            self.0.set(unsafe { *data });
            Ok(())
        }
        fn GetFindData(&self, data: *mut WIN32_FIND_DATAW) -> windows::core::Result<()> {
            // SAFETY: シェルが有効なポインタを渡す契約。
            unsafe { *data = self.0.get() };
            Ok(())
        }
    }

    /// 末尾の空白や点、相対パス、ワイルドカードは、`FindFirstFileW` とシェルで解釈が違う。
    pub(super) fn applies(path: &str) -> bool {
        let b = path.as_bytes();
        let absolute = (b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
            || path.starts_with(r"\\");
        absolute
            && b.len() > 4
            && b[b.len() - 4..].eq_ignore_ascii_case(b".lnk")
            && !path.contains(['*', '?', '/'])
    }

    /// `None` は、いまの呼び方に任せるという意味。
    pub(super) fn icon(path: &str) -> Option<Result<IconData, IconFailure>> {
        if !applies(path) {
            return None;
        }
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let name = PCWSTR(wide.as_ptr());
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: name は終端付きで、data とともに呼び出し中有効。見つかったハンドルは閉じる。
        match unsafe { FindFirstFileW(name, &mut data) } {
            Ok(found) => unsafe {
                let _ = FindClose(found);
            },
            Err(e) => {
                let code = WIN32_ERROR::from_error(&e).unwrap_or_default();
                crate::trace::spike::mark("bind_miss", code.0 as i64, 0);
                // 長いパスと、一覧の権利が無いフォルダは、シェルなら開ける。ほかの失敗で任せると、
                // 応答しない共有をもう一度待つ。
                return (code != ERROR_PATH_NOT_FOUND && code != ERROR_ACCESS_DENIED)
                    .then_some(Err(IconFailure::ShellQueryFailed(code.0)));
            }
        }
        if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            return None;
        }
        // SAFETY: COM はこのスレッドで初期化済み。pidl は使い終えたら 1 回だけ解放する。
        unsafe {
            let known: IFileSystemBindData = Known(Cell::new(data)).into();
            let mut pidl = std::ptr::null_mut();
            let parsed = CreateBindCtx(0)
                .and_then(|ctx| {
                    ctx.RegisterObjectParam(STR_FILE_SYS_BIND_DATA, &known)?;
                    SHParseDisplayName(name, &ctx, &mut pidl, 0, None)
                })
                .is_ok()
                && !pidl.is_null();
            crate::trace::spike::mark("bind", parsed as i64, 0);
            if !parsed {
                return None;
            }
            let result = shell_icon(
                PCWSTR(pidl as *const u16),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                SHGFI_ICON | SHGFI_SMALLICON | SHGFI_PIDL,
            );
            CoTaskMemFree(Some(pidl as *const _));
            Some(result)
        }
    }
}

/// `path` は終端付きで、呼び出し中有効なこと。[`SHGFI_PIDL`](windows::Win32::UI::Shell::SHGFI_PIDL)
/// を渡すときは、代わりに有効な絶対 PIDL を指すこと。
fn shell_icon(
    path: windows::core::PCWSTR,
    attributes: FILE_FLAGS_AND_ATTRIBUTES,
    flags: SHGFI_FLAGS,
) -> Result<IconData, IconFailure> {
    unsafe {
        let mut shfi = SHFILEINFOW::default();
        let result = SHGetFileInfoW(
            path,
            attributes,
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        );

        if result == 0 {
            return Err(IconFailure::ShellQueryFailed(GetLastError().0));
        }
        if shfi.hIcon.is_invalid() {
            return Err(IconFailure::NoIconHandle);
        }

        let icon_data = hicon_to_bgra(shfi.hIcon);
        let _ = DestroyIcon(shfi.hIcon);
        icon_data
    }
}

fn hicon_to_bgra(hicon: HICON) -> Result<IconData, IconFailure> {
    unsafe {
        let mut icon_info = ICONINFO::default();
        if GetIconInfo(hicon, &mut icon_info).is_err() {
            return Err(IconFailure::IconInfoFailed(GetLastError().0));
        }

        let _cleanup = BitmapCleanup(&icon_info);

        let hdc_screen = CreateCompatibleDC(None);
        if hdc_screen.is_invalid() {
            return Err(IconFailure::CreateDcFailed(GetLastError().0));
        }

        let width = ICON_SIZE as u32;
        let height = ICON_SIZE as u32;

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut pixels = vec![0u8; (width * height * 4) as usize];

        if icon_info.hbmColor.is_invalid() {
            let _ = DeleteDC(hdc_screen);
            return Err(IconFailure::NoColorBitmap);
        }
        let old = SelectObject(hdc_screen, icon_info.hbmColor.into());
        // **戻り値（コピーできた走査行数）を捨てない**（#692）。0 は失敗であり、
        // 捨てると pixels が初期値ゼロのまま「全画素ゼロ」になって理由が消える。
        let scanlines = GetDIBits(
            hdc_screen,
            icon_info.hbmColor,
            0,
            height,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let dib_error = if scanlines == 0 {
            Some(GetLastError().0)
        } else {
            None
        };
        SelectObject(hdc_screen, old);

        let _ = DeleteDC(hdc_screen);

        if let Some(code) = dib_error {
            return Err(IconFailure::GetDiBitsFailed(code));
        }

        let has_data = pixels.iter().any(|&b| b != 0);
        if !has_data {
            return Err(IconFailure::AllPixelsZero);
        }

        Ok(IconData {
            width,
            height,
            bgra: pixels,
        })
    }
}

struct BitmapCleanup<'a>(&'a ICONINFO);
impl Drop for BitmapCleanup<'_> {
    fn drop(&mut self) {
        unsafe {
            if !self.0.hbmColor.is_invalid() {
                let _ = DeleteObject(self.0.hbmColor.into());
            }
            if !self.0.hbmMask.is_invalid() {
                let _ = DeleteObject(self.0.hbmMask.into());
            }
        }
    }
}

fn bgra_to_png(data: &IconData) -> Option<Vec<u8>> {
    let w = data.width as usize;
    let h = data.height as usize;
    if data.bgra.len() != w * h * 4 {
        return None;
    }

    // Convert BGRA to RGBA
    let mut rgba = Vec::with_capacity(w * h * 4);
    for chunk in data.bgra.as_chunks::<4>().0 {
        rgba.push(chunk[2]); // R
        rgba.push(chunk[1]); // G
        rgba.push(chunk[0]); // B
        rgba.push(chunk[3]); // A
    }

    // Encode as PNG
    let mut png_buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_buf, data.width, data.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }

    Some(png_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_that_can_look_different_are_extracted_individually() {
        for path in [
            r"C:\a",
            r"C:\a\",
            r"C:\a.b",
            r"C:\x.{1}\a",
            r"\\server\share\a",
            r"\\?\UNC\server\share\a",
            r"\\?\C:\a",
        ] {
            assert!(may_look_generic(path), "{path}");
        }
        for path in [
            r"C:\",
            "C:",
            r"\\server\share",
            r"\\server\share\",
            "//server/share",
            r"\\?\UNC\server\share",
            r"C:\a.{2227A280-3AEA-1069-A2DE-08002B30309D}",
        ] {
            assert!(!may_look_generic(path), "{path}");
        }
        // DIRECTORY だけと、それに ARCHIVE・HIDDEN・NOT_CONTENT_INDEXED を足したもの。
        for attrs in [0x10, 0x30, 0x12, 0x2010] {
            assert!(are_generic_folder_attributes(attrs), "{attrs:#x}");
        }
        // ファイル・READONLY・SYSTEM・reparse point・圧縮・暗号化。
        for attrs in [0x20, 0x11, 0x14, 0x410, 0x810, 0x4010] {
            assert!(!are_generic_folder_attributes(attrs), "{attrs:#x}");
        }
    }

    #[test]
    fn generic_icon_stays_for_ordinary_and_missing_folders() {
        let dir = std::env::temp_dir().join(format!("snotra_generic_{}", std::process::id()));
        let path = dir.to_str().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        if GENERIC_FOLDER.get().is_none() {
            assert!(!uses_generic_folder(path), "標準の絵が無ければ個別に取る");
        }
        let _ = GENERIC_FOLDER.set(vec![0]);
        assert!(uses_generic_folder(path), "もう無いフォルダ");
        std::fs::create_dir(&dir).unwrap();
        assert!(uses_generic_folder(path), "ふつうのフォルダ");
        std::fs::remove_dir(&dir).unwrap();
        std::fs::write(&dir, b"").unwrap();
        assert!(!uses_generic_folder(path), "フォルダでないもの");
        std::fs::remove_file(&dir).unwrap();
    }

    /// 計測列のパーセンタイル（`p` は 0.0..=1.0）。空なら 0。
    /// **両プローブが共有する**——測る対象（全区間 vs 区間別）は別だが、この算法は
    /// 測定対象に依存しない。
    fn pctl(mut v: Vec<u128>, p: f64) -> u128 {
        if v.is_empty() {
            return 0;
        }
        v.sort_unstable();
        let idx = ((v.len() as f64 - 1.0) * p).round() as usize;
        v[idx]
    }

    /// #692 の再現ハーネス（`#[ignore]`・環境依存ゆえ CI では走らせない）。
    ///
    /// シェルのアイコンキャッシュは**プロセスごとにコールドな状態から始まり**、初回要求で
    /// `SHGetFileInfoW` が成功を返しながら HICON を返さないことがある（`NoIconHandle`）。
    /// 修正（`extract_icon` の即時リトライ）が効いていることは、**キャッシュがコールドなプロセスで
    /// 1 周目に `NoIconHandle` が出ないこと**で確かめる——ウォームアップ後では区別が付かない。
    ///
    /// ```text
    /// $env:SNOTRA_ICON_DIAG_PATHS = "C:\path\a;C:\path\b"   # 省略時は既定の 5 件
    /// cargo test -p snotra diagnose_icon_cold_start -- --ignored --nocapture
    /// ```
    ///
    /// 実測（2026-07-26・396 パス）: 修正前は 1 周目に 16〜18 件の `NoIconHandle`、
    /// 修正後は 0 件（残る `ShellQueryFailed` はパス不在で、恒久的失敗として正しい）。
    ///
    /// **撤去条件**: `extract_icon` の即時リトライを製品から消す変更と同じ PR で消す。リトライの退行を
    /// 見られるのはこれだけである。消すときは上の実測値を `PERFORMANCE.md` へ移す（値の正本は今この doc）。
    #[test]
    #[ignore]
    fn diagnose_icon_cold_start() {
        use rayon::prelude::*;
        use std::collections::BTreeMap;

        let default = [
            r"C:\Windows\explorer.exe",
            r"C:\Windows\notepad.exe",
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows",
            r"C:\Program Files",
        ]
        .join(";");
        let paths: Vec<String> = std::env::var("SNOTRA_ICON_DIAG_PATHS")
            .unwrap_or(default)
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_owned())
            .collect();
        println!("対象 {} 件", paths.len());

        // **最初に測る**——先に別の pass を走らせるとシェルのキャッシュがウォームアップされ、
        // 「キャッシュがコールドな状態での初回要求」の観測ができなくなる（計測順序そのものが観測対象を変える）。
        for round in 1..=2 {
            let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
            let failures: Vec<(String, IconFailure)> = paths
                .par_iter()
                .filter_map(|p| extract_png(p).err().map(|e| (p.clone(), e)))
                .collect();
            for (_, e) in &failures {
                let label = format!("{e:?}");
                let kind = label.split('(').next().unwrap_or(&label).to_owned();
                *kinds.entry(kind).or_default() += 1;
            }
            println!("  周 {round}: 失敗 {} 件 {kinds:?}", failures.len());
            for (p, e) in failures.iter().take(5) {
                println!("    {e:?} exists={} {p}", std::path::Path::new(p).exists());
            }
        }
    }

    /// issue #522 の回帰テスト: invalidate（ファイル削除 + メモリ None 化）と
    /// 並行ロード（None 検知 → icons.bin ロード）を並走させ、「icons.bin 不在なのに
    /// メモリへ旧データが残存する」interleaving が存在しないことを確認する。
    /// 修正前は「None 化 → unlock → 削除」のウィンドウで 17/2000 回再現した（issue 実測）。
    /// loader は ensure_icon_cache_loaded_if_enabled と同手順を temp BinFile 上で
    /// 再構成する（本物は icon_bin_file() 固定パス依存のため temp 注入が効かない）。
    #[test]
    fn invalidate_is_atomic_with_concurrent_load() {
        use std::sync::Arc;

        // dir 名に process id を含め、並列テスト・過去の残骸との衝突を避ける
        let dir = std::env::temp_dir().join(format!("snotra_icon_522_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut hits = 0;
        const ITERS: usize = 1000;
        for _ in 0..ITERS {
            let make_bf = || BinFile::new_in(&dir, ICON_MAGIC, ICON_VERSION, "icons.bin");
            let mut old = IconCacheData::default();
            old.png.insert("old.exe".into(), vec![1, 2, 3]);
            assert!(make_bf().save(&old));

            let state: Arc<IconCacheState> = Arc::new(Mutex::new(Some(IconCache {
                data: IconCacheData::default(),
                dirty: false,
            })));
            let s2 = Arc::clone(&state);
            let dir2 = dir.clone();
            let loader = std::thread::spawn(move || {
                loop {
                    let mut g = s2.lock().unwrap();
                    if g.is_none() {
                        let bf = BinFile::new_in(&dir2, ICON_MAGIC, ICON_VERSION, "icons.bin");
                        let data: IconCacheData = bf.load().unwrap_or_default();
                        *g = Some(IconCache { data, dirty: false });
                        break;
                    }
                    drop(g);
                    std::hint::spin_loop();
                }
            });

            invalidate_icon_cache_with(&state, Some(make_bf()));
            loader.join().unwrap();

            let file_exists = dir.join("icons.bin").exists();
            let mem_has_old = state
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|c| c.get("old.exe").is_some());
            if !file_exists && mem_has_old {
                hits += 1;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            hits, 0,
            "TOCTOU: {}/{} 回、削除済み icons.bin の内容がメモリに残存した（None 観測 = 削除済み の不変条件違反）",
            hits, ITERS
        );
    }

    /// issue #522: 無効化後の事後条件（ファイル不在 かつ メモリ None）の決定論検証。
    #[test]
    fn invalidate_removes_file_and_clears_memory() {
        let dir = std::env::temp_dir().join(format!("snotra_icon_522_det_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let bf = BinFile::new_in(&dir, ICON_MAGIC, ICON_VERSION, "icons.bin");
        let mut old = IconCacheData::default();
        old.png.insert("old.exe".into(), vec![1, 2, 3]);
        assert!(bf.save(&old));

        let state: IconCacheState = Mutex::new(Some(IconCache {
            data: IconCacheData::default(),
            dirty: false,
        }));
        invalidate_icon_cache_with(
            &state,
            Some(BinFile::new_in(&dir, ICON_MAGIC, ICON_VERSION, "icons.bin")),
        );

        assert!(
            !dir.join("icons.bin").exists(),
            "icons.bin が削除されている"
        );
        assert!(state.lock().unwrap().is_none(), "メモリキャッシュが None");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalidate_icon_cache_clears_in_memory_state() {
        // メモリ内にキャッシュがある状態で invalidate すると None になる
        // （次の load_icon_pngs が、空のキャッシュから抽出し直す）。
        // bin_file=None でファイル削除はスキップ（テストは実 icons.bin に触れない）。
        let state: IconCacheState = Mutex::new(Some(IconCache {
            data: IconCacheData::default(),
            dirty: false,
        }));
        invalidate_icon_cache_with(&state, None);
        assert!(
            state.lock().unwrap().is_none(),
            "invalidate_icon_cache must clear the in-memory IconCacheState to None"
        );
    }

    /// 空のキャッシュを構築する（ファイル I/O を伴わない）。
    #[test]
    fn known_link_takes_only_absolute_links() {
        for p in [r"C:\a\b.lnk", r"c:\b.LNK", r"\\s\x\b.lnk", r"C:\あ\い.lnk"] {
            assert!(known_link::applies(p), "{p}");
        }
        for p in [
            "b.lnk",
            r"a\b.lnk",
            r"C:b.lnk",
            r"C:\b.lnk ",
            r"C:\b.lnk.",
            r"C:\b.lnk\",
            r"C:\*.lnk",
            r"\\?\C:\b.lnk",
            "C:/b.lnk",
            r"C:\b.exe",
            ".lnk",
            "",
            "あlnk",
        ] {
            assert!(!known_link::applies(p), "{p}");
        }
    }

    fn empty_cache() -> IconCache {
        IconCache {
            data: IconCacheData::default(),
            dirty: false,
        }
    }

    #[test]
    fn insert_evicts_oldest_when_over_cap() {
        let mut cache = empty_cache();
        cache.insert("a".into(), vec![1], 2);
        cache.insert("b".into(), vec![2], 2);
        cache.insert("c".into(), vec![3], 2); // cap 超過 → 最古 "a" を退避

        assert_eq!(cache.data.png.len(), 2, "cap を超えない");
        assert!(cache.get("a").is_none(), "最古挿入の a が退避される");
        assert_eq!(cache.get("b"), Some(&[2][..]));
        assert_eq!(cache.get("c"), Some(&[3][..]));
        // 残存は挿入順 b, c
        let keys: Vec<&String> = cache.data.png.keys().collect();
        assert_eq!(keys, vec![&"b".to_string(), &"c".to_string()]);
    }

    #[test]
    fn insert_within_cap_keeps_all() {
        let mut cache = empty_cache();
        cache.insert("a".into(), vec![1], 3);
        cache.insert("b".into(), vec![2], 3);
        assert_eq!(cache.data.png.len(), 2);
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_some());
    }

    #[test]
    fn enforce_cap_trims_when_over_cap_and_marks_dirty() {
        // load 経由の切り詰めをエミュレート: 3 件持つ cap=2 のキャッシュで enforce_cap。
        let mut cache = empty_cache();
        cache.data.png.insert("a".into(), vec![1]);
        cache.data.png.insert("b".into(), vec![2]);
        cache.data.png.insert("c".into(), vec![3]);
        cache.dirty = false; // 直接挿入では立てていない

        let evicted = cache.enforce_cap(2);
        assert_eq!(evicted, 1, "超過 1 件を退避");
        assert_eq!(cache.data.png.len(), 2);
        assert!(cache.get("a").is_none(), "最古 a が退避");
        assert!(
            cache.dirty,
            "退避したら dirty を立てる（永続側も頭打ちにする）"
        );
    }

    /// キャッシュの状態を 1 行で組む（`Some` + 指定のキーを挿入）。
    fn state_with(keys: &[&str]) -> IconCacheState {
        let mut cache = empty_cache();
        for (i, k) in keys.iter().enumerate() {
            cache.insert((*k).to_string(), vec![i as u8], 4);
        }
        Mutex::new(Some(cache))
    }

    /// [`drop_icon_cache`] は**無条件に捨てる**——撃つかどうかの判断は
    /// `config_watcher::icons_turned_off` が持ち、そちらの向き（`true → false` でだけ撃つ）は
    /// 同モジュールの `icons_turned_off_fires_only_on_the_true_to_false_edge` が 4 方向で固定する。
    /// **ここに「有効なら捨てない」を書かない**——この関数はもうその判断をしない。
    #[test]
    fn drop_icon_cache_drops_every_entry() {
        let state = state_with(&["a", "b"]);

        drop_icon_cache(&state);

        assert!(
            state.lock().unwrap().is_none(),
            "メモリ内キャッシュごと手放す（`icons.bin` は消さない）"
        );
    }

    /// **不在のキャッシュに対して何もしない**（ロードして捨てる形にしない）。
    /// 遅延ロードをここへ足す退行は、無効化のたびに `icons.bin` を読んで捨てるだけの
    /// I/O になり、**挙動としては正しく見える**ので他のテストでは検出されない。
    #[test]
    fn drop_icon_cache_does_not_load_an_absent_cache() {
        let state: IconCacheState = Mutex::new(None);
        drop_icon_cache(&state);
        assert!(state.lock().unwrap().is_none(), "ここでロードしない");
    }

    #[test]
    fn enforce_cap_noop_keeps_dirty_unchanged() {
        let mut cache = empty_cache();
        cache.data.png.insert("a".into(), vec![1]);
        cache.dirty = false;
        let evicted = cache.enforce_cap(5);
        assert_eq!(evicted, 0, "cap 以内なら退避なし");
        assert!(
            !cache.dirty,
            "退避なしなら dirty を立てない（無駄な save を避ける）"
        );
    }

    #[test]
    fn get_does_not_mutate() {
        let mut cache = empty_cache();
        cache.insert("a".into(), vec![1], 3);
        cache.insert("b".into(), vec![2], 3);
        let before: Vec<String> = cache.data.png.keys().cloned().collect();
        let _ = cache.get("a"); // アクセスしても順序・件数は不変
        let _ = cache.get("missing");
        let after: Vec<String> = cache.data.png.keys().cloned().collect();
        assert_eq!(before, after, "get は read-only（順序・件数を変えない）");
    }

    /// #532 SU4 Probe 1: アイコン抽出（`SHGetFileInfoW`→BGRA→PNG 全区間）の実コスト計測。
    /// `cargo test -p snotra --release icon_extract_cost_probe -- --ignored --nocapture` で実行。
    /// 判定: 8 件バッチ warm 合計が 1 フレーム予算 16.7ms に十分収まるなら update() 内同期が
    /// 候補（worker 不要）。dead-UNC 論（下記 note）はこの数字と別に評価する。
    ///
    /// **撤去条件**: `SHGetFileInfoW` による抽出を製品から消す変更と同じ PR で消す。それまでは
    /// 抽出の全区間を 1 つの数字で見る基準として残す（区間別は `icon_pipeline_cost_probe`）。
    #[test]
    #[ignore = "計測プローブ（実機・release 実行専用）"]
    fn icon_extract_cost_probe() {
        use std::time::Instant;

        // 代表パス: exe（大半のヒット）・folder・doc・.lnk（対象解決）。
        // SHGetFileInfoW はファイルパスにバックスラッシュを要求する（indexer 由来の実パスと同形）。
        let exes = [
            r"C:\Windows\System32\notepad.exe",
            r"C:\Windows\System32\calc.exe",
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows\explorer.exe",
        ];
        let folders = [r"C:\Windows", r"C:\Windows\System32"];
        let doc = r"C:\Windows\System32\drivers\etc\hosts";
        let lnk = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\AdGuard.lnk";

        // 型別 warm 計測: 各パスを 1 回 prime してから N 回測る（shell キャッシュ warm）。
        let measure = |label: &str, paths: &[&str]| {
            for p in paths {
                let _ = extract_png(p); // prime（cold を除外）
            }
            let mut us = Vec::new();
            for _ in 0..50 {
                for p in paths {
                    let t = Instant::now();
                    let out = extract_png(p);
                    us.push(t.elapsed().as_micros());
                    assert!(
                        out.is_ok(),
                        "{p} の抽出が失敗（テスト前提の実在パス）: {out:?}"
                    );
                }
            }
            println!(
                "[{label}] warm per-call  p50={}us p95={}us max={}us  (n={})",
                pctl(us.clone(), 0.5),
                pctl(us.clone(), 0.95),
                pctl(us.clone(), 1.0),
                us.len(),
            );
        };

        measure("exe", &exes);
        measure("folder", &folders);
        measure("doc", &[doc]);
        measure("lnk", &[lnk]);

        // 1 結果集合ぶん（8 件）の cold バッチ: 各パス first-touch の合計（shell 未 prime）。
        // 注: 一度触れた shell は同プロセス内でキャッシュされ真の cold は初回のみ。参考値。
        let batch: Vec<&str> = exes
            .iter()
            .chain(folders.iter())
            .chain([doc, lnk].iter())
            .copied()
            .collect();
        // 別プロセス起動での「真 cold」は測れないため、ここでは warm バッチ合計を主指標にする。
        let mut batch_us = Vec::new();
        for _ in 0..30 {
            let t = Instant::now();
            for p in &batch {
                let _ = extract_png(p);
            }
            batch_us.push(t.elapsed().as_micros());
        }
        println!(
            "[batch x{}] warm total     p50={}us p95={}us max={}us  (frame budget=16700us)",
            batch.len(),
            pctl(batch_us.clone(), 0.5),
            pctl(batch_us.clone(), 0.95),
            pctl(batch_us.clone(), 1.0),
        );
    }

    /// アイコンパイプラインの**区間別**コスト計測（#532 SU4 Probe 1 の続き）。`icon_extract_cost_probe` が「抽出全区間」を 1 つの数字で見るのに対し、こちらは**どの区間に伸びしろがあるか**を分けて測る。`cargo test -p snotra --release icon_pipeline_cost_probe -- --ignored --nocapture` で実行。
    ///
    /// 測る区間は 4 つ:
    /// - `shell+gdi`: `extract_icon`（`SHGetFileInfoW` → GDI → BGRA）
    /// - `encode`: `bgra_to_png`（BGRA → RGBA → PNG）。**`icons.bin` 永続化に必要**
    /// - `decode`: `png_to_color_image`（PNG → RGBA → `Color32`）。**miss 経路では
    ///   `encode` の直後に走る往復であり、抽出時の RGBA を渡せば省ける**
    /// - `batch(N) parallel`: rayon の共有プールで N 件を並列に抽出した実時間。
    ///   製品の専用プールは通らない。N は既定で `effective_result_limit`（200）に合わせる
    ///
    /// 対象パスは既定で**既定の scan パスの母集団**（`Config::default_scan_paths()` = common Start Menu
    /// ＋ Desktop の `.lnk`）から先頭 200 件を採る。利用者が scan パスを変えていれば、実運用の母集団とは
    /// 違う（開発機の運用点は `C:\` 全体である）。**自前でディレクトリを歩いてはならない**
    /// ——`default_scan_paths` は User Start Menu を意図的に除外しており（同関数の doc）、
    /// 手書きの走査はインデックスに入らないパスを測ってしまう。`SNOTRA_ICON_DIAG_PATHS` で
    /// 明示指定もできる（`icon_extract_cost_probe` と同じ規約）。
    ///
    /// **撤去条件**: 区間（抽出・encode・decode・バッチ）のどれかを製品から消す変更と同じ PR で、消すか区間を直す。
    /// `egui_shell/layout.rs` が prefetch の範囲の根拠としてこの実測値を引いている。
    #[test]
    #[ignore = "計測プローブ（実機・release 実行専用）"]
    fn icon_pipeline_cost_probe() {
        use rayon::prelude::*;
        use std::time::Instant;

        let paths: Vec<String> = match std::env::var("SNOTRA_ICON_DIAG_PATHS") {
            Ok(s) => s
                .split(';')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            Err(_) => snotra_core::indexer::scan_all(
                snotra_core::indexer::ScanTarget::without_exclusions(
                    &snotra_core::config::Config::default_scan_paths(),
                    false,
                ),
                &std::sync::atomic::AtomicUsize::new(0),
            )
            .into_iter()
            .map(|e| e.target_path)
            .take(200)
            .collect(),
        };
        assert!(
            !paths.is_empty(),
            "対象パスが 0 件（スタートメニューが空なら SNOTRA_ICON_DIAG_PATHS で明示指定する）"
        );
        println!(
            "対象 {} 件（既定は result_limit=200 に合わせる）",
            paths.len()
        );

        // ウォームアップのついでに PNG を回収する（**warm-up と hit 経路の材料を兼ねる**——分けると
        // 最も重い shell+gdi を全件ぶん 1 周余計に払う）。cold 初回は `icon_extract_cost_probe`
        // の担当ゆえ、ここでウォームアップ済みであることが後続の計測の前提である。
        let pngs: Vec<Vec<u8>> = paths
            .par_iter()
            .filter_map(|p| extract_png(p).ok())
            .collect();

        // 区間別 per-call。**3 区間を 1 本のタプル列に持つ**——別々の Vec に push すると
        // 途中で失敗した path が片方にだけ残り、「同一のアイコンに対する 3 区間の比」という
        // この計測の前提が黙って崩れる。3 区間すべて成功した path だけを積む。
        let mut per_call: Vec<(u128, u128, u128)> = Vec::new();
        for p in &paths {
            let t = Instant::now();
            let Ok(icon) = extract_icon(p) else { continue };
            let shell = t.elapsed().as_micros();

            let t = Instant::now();
            let Some(png) = bgra_to_png(&icon) else {
                continue;
            };
            let encode = t.elapsed().as_micros();

            let t = Instant::now();
            let img = crate::egui_shell::png_to_color_image(&png);
            let decode = t.elapsed().as_micros();
            assert!(
                img.is_some(),
                "自前エンコードの PNG は必ず decode できる: {p}"
            );
            per_call.push((shell, encode, decode));
        }
        for (label, project) in [
            ("shell+gdi", (|t: &(u128, u128, u128)| t.0) as fn(_) -> _),
            ("encode", |t: &(u128, u128, u128)| t.1),
            ("decode", |t: &(u128, u128, u128)| t.2),
        ] {
            let v: Vec<u128> = per_call.iter().map(project).collect();
            println!(
                "[{label:<9}] per-call  p50={}us p95={}us  合計={}us  (n={})",
                pctl(v.clone(), 0.5),
                pctl(v.clone(), 0.95),
                v.iter().sum::<u128>(),
                v.len(),
            );
        }

        // 共有プールでの一括抽出にかかる実時間を測る。製品は専用プールで取るので、
        // キャッシュミス時に 1 回の settle が払う額そのものではない。
        let mut batch_us = Vec::new();
        for _ in 0..5 {
            let t = Instant::now();
            let n = paths.par_iter().filter(|p| extract_png(p).is_ok()).count();
            batch_us.push(t.elapsed().as_micros());
            assert!(
                n > 0,
                "1 件も抽出できていない（対象パスの前提が崩れている）"
            );
        }
        println!(
            "[batch x{} parallel] warm 実時間 p50={}us p95={}us  (frame budget=16700us)",
            paths.len(),
            pctl(batch_us.clone(), 0.5),
            pctl(batch_us.clone(), 0.95),
        );

        // キャッシュヒット経路の decode 単体: icons.bin ヒット時は shell+gdi/encode を払わず
        // decode + load_texture だけになる。load_texture は egui ctx 依存でここでは測れないため、
        // decode 合計を「1 settle ぶんのヒット経路 CPU」の下限として出す。
        // 材料は warm-up で回収済みの `pngs` を使い回す（再抽出しない）。
        let t = Instant::now();
        for png in &pngs {
            let _ = crate::egui_shell::png_to_color_image(png);
        }
        println!(
            "[hit path decode x{}] 直列合計={}us（load_texture 別途）",
            pngs.len(),
            t.elapsed().as_micros(),
        );
    }

    #[test]
    fn wire_compat_hashmap_format_loads() {
        // 受け入れ条件7: 旧 v5 icons.bin（HashMap 書き込み）が IndexMap 化後も読める。
        // HashMap を持つヘルパー struct でバイト列化し、IndexMap 版 IconCacheData で読み戻す。
        use snotra_core::binfmt::{try_deserialize_with_header, try_serialize_with_header};
        use std::collections::HashMap;

        #[derive(serde::Serialize)]
        struct LegacyIconCacheData {
            png: HashMap<String, Vec<u8>>,
        }

        let mut legacy = HashMap::new();
        legacy.insert("c:/a.exe".to_string(), vec![1u8, 2, 3]);
        legacy.insert("c:/b.exe".to_string(), vec![4u8, 5]);
        let bytes = try_serialize_with_header(
            ICON_MAGIC,
            ICON_VERSION,
            &LegacyIconCacheData { png: legacy },
        )
        .expect("serialize legacy");

        let restored: IconCacheData = try_deserialize_with_header(&bytes, ICON_MAGIC, ICON_VERSION)
            .expect("deserialize into IndexMap-backed IconCacheData");
        assert_eq!(restored.png.len(), 2);
        assert_eq!(restored.png.get("c:/a.exe"), Some(&vec![1, 2, 3]));
        assert_eq!(restored.png.get("c:/b.exe"), Some(&vec![4, 5]));
    }
}
