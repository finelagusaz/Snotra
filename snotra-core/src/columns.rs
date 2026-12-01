//! 索引の列の記憶域。**ファイルのメモリマップ（または 8 バイト境界の所有バッファ）を指す本体**と、
//! **後から足した要素を持つ所有の末尾**を 1 つの列として見せる（#1563）。
//!
//! 本体は `index.bin`（列ファイル・`crate::indexer::colfile`）の列をそのまま指し、ヒープに写さない。
//! 末尾は PATH エントリのように、ロードの後で足す要素を持つ。**本体を持たない列は末尾だけで
//! 全要素を持つ**——走査して建てる側（`crate::index_tree::IndexTree`）は今までどおり末尾へ積み、
//! 索引は、列ファイルのバイト列を書き出して解析した本体を持つ。
//!
//! # 健全性
//!
//! 本体の要素型は [`Pod`]（どのバイト列も正当な値になる型）に限る。本体の中身は、他の書き手を
//! 共有モードで拒んで開いたファイル（`crate::font_file` と同じ作法）か、所有バッファである。
//! 自プロセスは `index.bin` を tmp → rename でしか書かないので、マップした中身は変わらない。
//! 文字列の本体（[`ColStr`]）は、列ファイルの検証が UTF-8 であることを全件確かめてから作る。

use std::fmt;
use std::marker::PhantomData;
use std::ops::{Deref, Index};
use std::sync::Arc;

#[cfg(not(target_endian = "little"))]
compile_error!("索引の列ファイルはリトルエンディアンを前提にする（crate::indexer::colfile）");

/// 列の本体が指す記憶。
pub(crate) enum Backing {
    /// `index.bin` のメモリマップ。**`map` を `file` より先に置く**。フィールドは宣言順に
    /// 破棄されるので、マップを解いてからハンドルを閉じることになる（`crate::font_file::map_shared`）。
    #[cfg(windows)]
    Mapped {
        map: memmap2::Mmap,
        _file: std::fs::File,
    },
    /// 8 バイト境界に置いた所有バッファ（要素は `u64` 単位で確保し、先頭 `len` バイトを使う）。
    Owned { words: Vec<u64>, len: usize },
}

impl Backing {
    /// `path` をメモリマップで開く。次の場合はマップせず、読んで所有バッファへ写す。
    ///
    /// - マップしない場所（`crate::font_file::map_shared` が `None` を返すとき）
    /// - 開いたままのファイルを置き換えられないボリューム
    ///   （`crate::font_file::replaces_while_open` が偽のとき。FAT や exFAT）
    /// - Windows 以外
    ///
    /// 開けなければ `None`。
    ///
    /// 置き換えられないボリュームでマップすると、自プロセスが `index.bin` を tmp → rename で
    /// 書き直せなくなる（保存が毎回失敗し、`index.bin` は古い中身のまま残る）。
    pub(crate) fn open(path: &std::path::Path) -> Option<Self> {
        #[cfg(windows)]
        return Self::open_with(path, crate::font_file::replaces_while_open);
        #[cfg(not(windows))]
        Some(Self::owned_from(&std::fs::read(path).ok()?))
    }

    /// [`Self::open`] の本体。`replaceable` がマップしたファイルのボリュームを判定する（テストが注入する）。
    #[cfg(windows)]
    fn open_with(
        path: &std::path::Path,
        replaceable: impl FnOnce(&std::fs::File) -> bool,
    ) -> Option<Self> {
        if let Some((map, file)) = crate::font_file::map_shared(path)
            && replaceable(&file)
        {
            return Some(Self::Mapped { map, _file: file });
        }
        Some(Self::owned_from(&std::fs::read(path).ok()?))
    }

    /// `len` バイトの、0 で初期化した 8 バイト境界の所有バッファ（書き手が [`Self::bytes_mut`] で埋める）。
    pub(crate) fn zeroed(len: usize) -> Self {
        Self::Owned {
            words: vec![0u64; len.div_ceil(8)],
            len,
        }
    }

    /// 所有バッファの中身を書き換える口。マップは書き換えられないので `None`。
    pub(crate) fn bytes_mut(&mut self) -> Option<&mut [u8]> {
        match self {
            #[cfg(windows)]
            Self::Mapped { .. } => None,
            // SAFETY: `words` は `len` バイト以上を持ち、`u64` の列は `u8` の列として書ける。
            // 返すスライスは `&mut self` の借用に結ばれるので、その間 `words` を他から触れない。
            Self::Owned { words, len } => Some(unsafe {
                std::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), *len)
            }),
        }
    }

    /// バイト列を 8 バイト境界の所有バッファへ写す。
    pub(crate) fn owned_from(bytes: &[u8]) -> Self {
        let mut words = vec![0u64; bytes.len().div_ceil(8)];
        // SAFETY: `words` は `bytes.len()` 以上のバイトを持つ。`u8` の書き込みに整列の要求は無い。
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                words.as_mut_ptr().cast::<u8>(),
                bytes.len(),
            );
        }
        Self::Owned {
            words,
            len: bytes.len(),
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            #[cfg(windows)]
            Self::Mapped { map, .. } => map,
            // SAFETY: `words` は `len` バイト以上を持ち、`u64` の列は `u8` の列として読める。
            Self::Owned { words, len } => unsafe {
                std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), *len)
            },
        }
    }

    /// マップか（計測の出力に添えるため）。
    pub(crate) fn is_mapped(&self) -> bool {
        match self {
            #[cfg(windows)]
            Self::Mapped { .. } => true,
            Self::Owned { .. } => false,
        }
    }
}

/// どのバイト列も正当な値になる型（本体の要素に使える型）。
///
/// # Safety
///
/// 実装する型は、次をすべて満たすこと。
///
/// - どのビットパターンも正当な値である
/// - **パディングを持たない**。列ファイルの書き出し（`crate::indexer::colfile`）が、値をバイト列として読む
/// - `Drop` を持たない
pub(crate) unsafe trait Pod: Copy + 'static {}

// SAFETY: 整数はどのビットパターンも正当である。
unsafe impl Pod for u8 {}
// SAFETY: 同上。
unsafe impl Pod for u32 {}
// SAFETY: 同上。
unsafe impl Pod for u64 {}

/// [`Backing`] の中の連続した `T` の列。
pub(crate) struct Col<T> {
    ptr: *const T,
    len: usize,
    /// 本体の記憶を生かしておく。空の列では持たない。
    keep: Option<Arc<Backing>>,
    _marker: PhantomData<T>,
}

// SAFETY: `Col` は読みだけを提供し、指す中身は生きている間変わらない。`keep` が記憶を生かし、
// マップの中身は他の書き手を拒んでいる（この module の doc）。`T: Sync` なら共有して読める。
unsafe impl<T: Sync> Send for Col<T> {}
// SAFETY: 同上。
unsafe impl<T: Sync> Sync for Col<T> {}

impl<T: Pod> Col<T> {
    /// 空の列。
    pub(crate) fn empty() -> Self {
        Self {
            ptr: std::ptr::NonNull::<T>::dangling().as_ptr(),
            len: 0,
            keep: None,
            _marker: PhantomData,
        }
    }

    /// `backing` の `[offset, offset + len * size_of::<T>())` を `T` の列として見る。
    /// 範囲外・整列違反なら `None`。
    pub(crate) fn new(backing: &Arc<Backing>, offset: usize, len: usize) -> Option<Self> {
        let bytes = backing.bytes();
        let size = len.checked_mul(std::mem::size_of::<T>())?;
        let end = offset.checked_add(size)?;
        let slice = bytes.get(offset..end)?;
        if !(slice.as_ptr() as usize).is_multiple_of(std::mem::align_of::<T>()) {
            return None;
        }
        if len == 0 {
            return Some(Self::empty());
        }
        Some(Self {
            ptr: slice.as_ptr().cast::<T>(),
            len,
            keep: Some(Arc::clone(backing)),
            _marker: PhantomData,
        })
    }
}

impl<T: Pod> Default for Col<T> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T> Deref for Col<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        // SAFETY: `ptr` は `keep` が生かす記憶の中の、整列した `len` 個の `T`（`T: Pod` ゆえどの
        // バイト列も正当な値）を指す。空なら dangling で長さ 0。
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl<T> Clone for Col<T> {
    fn clone(&self) -> Self {
        Self {
            ptr: self.ptr,
            len: self.len,
            keep: self.keep.clone(),
            _marker: PhantomData,
        }
    }
}

/// UTF-8 であることを確かめた本体のバイト列。
#[derive(Clone)]
pub(crate) struct ColStr(Col<u8>);

impl ColStr {
    pub(crate) fn empty() -> Self {
        Self(Col::empty())
    }

    /// UTF-8 として検証してから包む。
    #[cfg(test)]
    pub(crate) fn new(col: Col<u8>) -> Option<Self> {
        std::str::from_utf8(&col).ok()?;
        Some(Self(col))
    }

    /// 呼び出し側が UTF-8 であることを確かめた列を包む（塊ごとに並列で検証する
    /// `crate::indexer::colfile` が使う）。
    ///
    /// # Safety
    ///
    /// `col` の全体が UTF-8 として正しいこと。
    pub(crate) unsafe fn from_validated(col: Col<u8>) -> Self {
        debug_assert!(std::str::from_utf8(&col).is_ok());
        Self(col)
    }

    #[inline]
    pub(crate) fn as_str(&self) -> &str {
        // SAFETY: 作る口（`new` か `from_validated`）が全体を UTF-8 として確かめてある。中身は変わらない。
        unsafe { std::str::from_utf8_unchecked(&self.0) }
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// 本体と末尾をつないだ `T` の列。
pub(crate) struct SegVec<T> {
    base: Col<T>,
    tail: Vec<T>,
}

impl<T: Pod> SegVec<T> {
    pub(crate) fn from_base(base: Col<T>) -> Self {
        Self {
            base,
            tail: Vec::new(),
        }
    }
}

impl<T> SegVec<T> {
    pub(crate) fn new() -> Self
    where
        T: Pod,
    {
        Self::from_vec(Vec::new())
    }

    /// 本体を持たず、全要素を末尾に持つ列。
    pub(crate) fn from_vec(tail: Vec<T>) -> Self
    where
        T: Pod,
    {
        Self {
            base: Col::empty(),
            tail,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.base.len() + self.tail.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn push(&mut self, v: T) {
        self.tail.push(v);
    }

    /// `i` 番の要素を書き換える口。**末尾の要素に限る**（本体は読みだけ）。本体を指したら panic。
    pub(crate) fn tail_mut(&mut self, i: usize) -> &mut T {
        let base = self.base.len();
        assert!(i >= base, "SegVec: 本体の要素 {i} は書き換えられない");
        &mut self.tail[i - base]
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.base.iter().chain(self.tail.iter())
    }

    pub(crate) fn extend(&mut self, it: impl IntoIterator<Item = T>) {
        self.tail.extend(it);
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.tail.shrink_to_fit();
    }

    /// 末尾の容量（ヒープに在るのは末尾だけ）。
    pub(crate) fn tail_capacity(&self) -> usize {
        self.tail.capacity()
    }

    /// 末尾の余剰容量（検知器専用）。
    #[cfg(test)]
    pub(crate) fn tail_excess(&self) -> usize {
        self.tail.capacity() - self.tail.len()
    }

    /// 本体（マップか所有バッファを指す部分）のバイト数。
    pub(crate) fn base_bytes(&self) -> usize {
        std::mem::size_of_val::<[T]>(&self.base)
    }

    /// 本体がメモリマップを指すか（計測の出力に添えるため）。
    pub(crate) fn is_mapped(&self) -> bool {
        self.base.keep.as_ref().is_some_and(|b| b.is_mapped())
    }

    /// 本体と末尾の 2 つのスライス。
    pub(crate) fn parts(&self) -> (&[T], &[T]) {
        (&self.base, &self.tail)
    }
}

impl<T> Index<usize> for SegVec<T> {
    type Output = T;
    #[inline]
    fn index(&self, i: usize) -> &T {
        let base = self.base.len();
        if i < base {
            &self.base[i]
        } else {
            &self.tail[i - base]
        }
    }
}

impl<T: Pod> Default for SegVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> Clone for SegVec<T> {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            tail: self.tail.clone(),
        }
    }
}

impl<T: PartialEq> PartialEq for SegVec<T> {
    fn eq(&self, other: &Self) -> bool {
        self.base.len() + self.tail.len() == other.base.len() + other.tail.len()
            && self
                .base
                .iter()
                .chain(self.tail.iter())
                .eq(other.base.iter().chain(other.tail.iter()))
    }
}

impl<T: Eq> Eq for SegVec<T> {}

impl<T> fmt::Debug for SegVec<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegVec")
            .field("base", &self.base.len())
            .field("tail", &self.tail.len())
            .finish()
    }
}

impl<T: Pod> FromIterator<T> for SegVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(it: I) -> Self {
        Self::from_vec(it.into_iter().collect())
    }
}

/// 本体と末尾をつないだ連結バイト列（文字列アリーナの blob）。
///
/// アリーナの要素は本体か末尾のどちらか一方に収まる（末尾の要素は本体の後ろに足すので、
/// またぐ要素は作れない）。オフセットは本体の先頭からの通し番号である。
#[derive(Clone)]
pub(crate) struct SegStr {
    base: ColStr,
    pub(crate) tail: String,
}

impl SegStr {
    pub(crate) fn new() -> Self {
        Self::from_string(String::new())
    }

    pub(crate) fn from_string(tail: String) -> Self {
        Self {
            base: ColStr::empty(),
            tail,
        }
    }

    pub(crate) fn from_base(base: ColStr) -> Self {
        Self {
            base,
            tail: String::new(),
        }
    }

    pub(crate) fn with_capacity(bytes: usize) -> Self {
        Self::from_string(String::with_capacity(bytes))
    }

    /// 通しのバイト数。
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.base.len() + self.tail.len()
    }

    /// 通しの位置 `[a, b)` の文字列。範囲が本体と末尾をまたぐか、文字境界でなければ panic。
    #[inline]
    pub(crate) fn slice(&self, a: usize, b: usize) -> &str {
        let base = self.base.len();
        if a < base {
            &self.base.as_str()[a..b]
        } else {
            &self.tail[a - base..b - base]
        }
    }

    pub(crate) fn push_str(&mut self, s: &str) {
        self.tail.push_str(s);
    }

    /// 本体と末尾の 2 つの文字列（存在判定専用。要素の境界を持たない）。
    pub(crate) fn parts(&self) -> [&str; 2] {
        [self.base.as_str(), &self.tail]
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.tail.shrink_to_fit();
    }

    pub(crate) fn tail_capacity(&self) -> usize {
        self.tail.capacity()
    }

    #[cfg(test)]
    pub(crate) fn tail_excess(&self) -> usize {
        self.tail.capacity() - self.tail.len()
    }

    pub(crate) fn base_bytes(&self) -> usize {
        self.base.len()
    }
}

impl PartialEq for SegStr {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self
                .parts()
                .iter()
                .flat_map(|s| s.bytes())
                .eq(other.parts().iter().flat_map(|s| s.bytes()))
    }
}

impl Eq for SegStr {}

impl fmt::Debug for SegStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegStr")
            .field("base", &self.base.len())
            .field("tail", &self.tail.len())
            .finish()
    }
}

#[cfg(test)]
mod tests;
