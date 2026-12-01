use std::sync::Arc;

use super::*;

fn backing(bytes: &[u8]) -> Arc<Backing> {
    Arc::new(Backing::owned_from(bytes))
}

#[test]
fn owned_backing_is_eight_byte_aligned_and_keeps_the_bytes() {
    let b = backing(&[1, 2, 3, 4, 5]);
    assert_eq!(b.bytes(), &[1, 2, 3, 4, 5]);
    assert!((b.bytes().as_ptr() as usize).is_multiple_of(8));
}

#[test]
fn col_reads_little_endian_elements() {
    let mut bytes = Vec::new();
    for v in [7u32, 0x0102_0304, u32::MAX] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let col = Col::<u32>::new(&backing(&bytes), 0, 3).expect("範囲内・整列済み");
    assert_eq!(&*col, &[7, 0x0102_0304, u32::MAX]);
}

#[test]
fn col_rejects_out_of_range_and_misaligned() {
    let b = backing(&[0u8; 16]);
    assert!(Col::<u64>::new(&b, 0, 3).is_none(), "範囲外");
    assert!(Col::<u64>::new(&b, 4, 1).is_none(), "8 バイト境界でない");
    assert!(Col::<u32>::new(&b, usize::MAX, 1).is_none(), "位置の溢れ");
    assert!(Col::<u64>::new(&b, 0, usize::MAX).is_none(), "長さの溢れ");
    assert!(Col::<u64>::new(&b, 8, 1).is_some());
}

#[test]
fn col_outlives_the_handle_it_was_cut_from() {
    let col = {
        let b = backing(&42u64.to_le_bytes());
        Col::<u64>::new(&b, 0, 1).unwrap()
    };
    assert_eq!(col[0], 42, "記憶は列が生かす");
}

#[test]
fn col_str_rejects_invalid_utf8() {
    let b = backing(&[0x61, 0xff]);
    assert!(ColStr::new(Col::<u8>::new(&b, 0, 2).unwrap()).is_none());
    assert_eq!(
        ColStr::new(Col::<u8>::new(&b, 0, 1).unwrap())
            .unwrap()
            .as_str(),
        "a"
    );
}

#[test]
fn seg_vec_indexes_across_base_and_tail() {
    let mut bytes = Vec::new();
    for v in [10u64, 11] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let mut v = SegVec::from_base(Col::<u64>::new(&backing(&bytes), 0, 2).unwrap());
    v.push(12);
    assert_eq!(v.len(), 3);
    assert_eq!((v[0], v[1], v[2]), (10, 11, 12));
    assert_eq!(v.iter().copied().collect::<Vec<_>>(), vec![10, 11, 12]);
    assert_eq!(*v.tail_mut(2), 12);
    assert_eq!(
        v,
        SegVec::from_vec(vec![10, 11, 12]),
        "分け方によらず中身で比べる"
    );
}

#[test]
#[should_panic(expected = "本体の要素")]
fn seg_vec_refuses_to_write_into_the_base() {
    let b = backing(&1u64.to_le_bytes());
    let mut v = SegVec::from_base(Col::<u64>::new(&b, 0, 1).unwrap());
    v.tail_mut(0);
}

#[test]
fn seg_str_slices_base_and_tail_by_running_offsets() {
    let b = backing("ab".as_bytes());
    let mut s = SegStr::from_base(ColStr::new(Col::<u8>::new(&b, 0, 2).unwrap()).unwrap());
    s.push_str("cd");
    assert_eq!(s.len(), 4);
    assert_eq!(s.slice(0, 2), "ab");
    assert_eq!(s.slice(2, 4), "cd");
    assert_eq!(s.slice(2, 2), "", "本体の末端に置いた空の要素");
    assert_eq!(s, SegStr::from_string("abcd".to_owned()));
}

/// **開いたままのファイルを置き換えられないボリュームではマップしない**（`Backing::open` の doc）。
/// 所有バッファへ読み、ハンドルも持たない。持てば、自プロセスによる tmp → rename の置き換えが通らない。
#[cfg(windows)]
#[test]
fn unreplaceable_volume_is_read_into_an_owned_buffer_without_holding_the_file() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = std::env::temp_dir().join(format!(
        "snotra-columns-unreplaceable-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("一時ディレクトリを作れない");
    let path = dir.join("index.bin");
    let bytes: Vec<u8> = (0..4096u32).map(|i| (i * 7 + 3) as u8).collect();
    std::fs::write(&path, &bytes).expect("書ける");

    let b = Backing::open_with(&path, |_| false).expect("読める");
    assert!(!b.is_mapped(), "置き換えられないボリュームでマップした");
    assert_eq!(b.bytes(), &bytes[..]);
    let exclusive = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&path);
    assert!(
        exclusive.is_ok(),
        "所有で読んだのにファイルを開いたまま持っている"
    );
    drop(exclusive);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}
