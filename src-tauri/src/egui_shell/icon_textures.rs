//! egui メインウィンドウのアイコン・テクスチャ層（#532）。IconCache（PNG 永続層）とは別に、
//! path→TextureHandle をセッション内で保持する。純粋核（PNG→ColorImage decode・可視集合 retain・
//! 抽出要否述語）をここに置き、worker spawn / load_texture の driver は results_view.rs が持つ
//! （テクスチャは egui Context〔= ウィンドウの renderer〕従属のため・#646）。

use snotra_core::ui_types::SearchResult;
use std::collections::{HashMap, HashSet};

/// worker → driver のメッセージ。token は載せない——アイコンの staleness はアイコンキー付けで
/// 構造的に無害（遅延到着 texture は現行行のキーでしか引かれない・#532）。
pub(crate) enum IconMsg {
    Loaded(String, egui::ColorImage),
    /// 標準の絵のままでよいフォルダだった。
    GenericFolder(String),
    /// 取得できなかった。**第 2 引数は「再試行してよいか」**（#692）——一過性の失敗
    /// （シェルのアイコンキャッシュがコールドな場合など）を恒久的な欠落と同じ扱いにすると、その行は
    /// 可視である限りグレーのプレースホルダのまま戻らない。
    Missing(String, bool),
}

/// 自前エンコードの RGBA8 PNG（icon.rs bgra_to_png）を ColorImage へ decode する。
/// 想定外の色種別/深度は None（自前エンコードは常に RGBA8）。
pub(crate) fn png_to_color_image(png: &[u8]) -> Option<egui::ColorImage> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba = &buf[..info.buffer_size()];
    let pixels: Vec<egui::Color32> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]))
        .collect();
    if pixels.len() != w * h {
        return None;
    }
    Some(egui::ColorImage::new([w, h], pixels))
}

/// 抽出を諦めるまでの試行回数（#692）。`extract_icon` 内のリトライ（シェルのキャッシュが
/// コールドなときの対策）とは別の層で、**worker 往復を含む再試行**の上限である。
pub(crate) const ICON_MAX_ATTEMPTS: u8 = 3;

/// path が未取得かつ試行上限に達していないなら true（抽出 worker に積むべきか）。
///
/// **失敗を「有無」ではなく「回数」で持つ**（#692）。一過性の失敗（シェルのアイコン
/// キャッシュがコールドな場合など）を 1 度で恒久的な欠落として latch すると、その行は可視で
/// ある限りグレーのプレースホルダのまま戻らない。恒久的な失敗（パス不在等）は
/// 呼び出し側が `ICON_MAX_ATTEMPTS` を直接入れて即座に打ち切る。
///
/// 値型 `V` でジェネリック化してあるのは呼び出し側の型（`egui::TextureHandle`）に依存
/// させないため——ctx 無しに生成できない TextureHandle を使わずとも、判定はキー集合と
/// 回数の演算のみで完結する（#532）。
pub(crate) fn needs_extraction<V>(
    path: &str,
    have: &HashMap<String, V>,
    attempts: &HashMap<String, u8>,
) -> bool {
    !have.contains_key(path) && attempts.get(path).copied().unwrap_or(0) < ICON_MAX_ATTEMPTS
}

/// 可視集合に無い path の値を drop（メモリを可視集合に頭打ち・#532）。
/// `needs_extraction` 同様に値型 `V` でジェネリック化（呼び出し側は `egui::TextureHandle`）。
pub(crate) fn retain_visible<V>(textures: &mut HashMap<String, V>, visible: &HashSet<String>) {
    textures.retain(|k, _| visible.contains(k));
}

// ---- 行 → アイコンキーの読み（#1133 / #1134）------------------------------------------
//
// **キーを導くのは `SearchResult::icon_key` ただ 1 つである。** 要求・引き・剪定が別々に導くと、
// 片方だけが `path` を見た瞬間に「抽出したのに引けない」「抽出した直後に剪定で捨てる」が起きる。
// **導出が決めるのは「どのキーか」だけではなく「そもそもキーを持つか」でもある**——列挙失敗行が
// アイコンを持たないことも、要求側の条件ではなくこの導出が担う（#1134）。
// drain（`results_view.rs` の `icon_rx`）は導出点ではない——worker へ渡したキーが返ってくる
// だけで、構造的に `wanted_icon_keys` と一致する。

/// このフレームで抽出 worker に積むべきキー（重複排除済み）。
///
/// ここの責務は**重複排除と抽出要否の判定**である（[`needs_extraction`] と in-flight の除外）。
pub(crate) fn wanted_icon_keys<V>(
    rows: &[SearchResult],
    have: &HashMap<String, V>,
    attempts: &HashMap<String, u8>,
    pending: &HashSet<String>,
) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::new();
    for r in rows {
        let Some(key) = r.icon_key() else { continue };
        if needs_extraction(key, have, attempts)
            && !pending.contains(key)
            && !wanted.iter().any(|w| w == key)
        {
            wanted.push(key.to_string());
        }
    }
    wanted
}

/// 描く前に icons.bin から引いてよい行の範囲（#1666）。2 つの半開区間を返し、どちらも
/// `total_rows` でクランプ済みである。
///
/// **描画より前には、このフレームのスクロール位置が分からない**——`scroll_to_me` の行き先は
/// `ScrollArea::end()` が描画の後に決める（`layout::icon_prefetch_range` の呼び出し点の注記）。
/// ゆえに 2 つの近似の和を取る:
/// - `prefetch`: 前フレームのスクロール位置から導いた先読みの範囲（世代内のスクロールを覆う）
/// - 選択行の上下 `rows_in_view` 行（世代交代で選択行へ飛ぶ先を覆う）
///
/// 外れた行は失うものが無い——worker の経路（ゲートの後）がこれまでどおり拾う。
pub(crate) fn cached_icon_rows(
    prefetch: std::ops::Range<usize>,
    selected: usize,
    rows_in_view: usize,
    total_rows: usize,
) -> [std::ops::Range<usize>; 2] {
    let clamp = |r: std::ops::Range<usize>| {
        let end = r.end.min(total_rows);
        r.start.min(end)..end
    };
    let around = selected.saturating_sub(rows_in_view)
        ..selected.saturating_add(rows_in_view).saturating_add(1);
    [clamp(prefetch), clamp(around)]
}

/// [`cached_icon_rows`] の範囲の行のうち、描く前に icons.bin から引くべきキー（重複排除済み）。
///
/// 除くのは、テクスチャを持つキー・この世代で引き済みのキー・worker が抽出を諦めたキー
/// （`attempts` が [`ICON_MAX_ATTEMPTS`] に達した）である。引き済みを引かないのは、icons.bin に無い
/// キーを毎フレーム引き直さないためである（引き済みの集合は世代交代で空にする・`results_view.rs` の
/// `icon_cache_probed`）。諦めたキーを引かないのは、icons.bin のバイト列が decode できないキーを
/// 世代ごとに decode し直さないためである。
///
/// **worker が抽出中（in-flight）のキーは除かない。** worker は 1 回の要求の全件がそろってから
/// 送るので、icons.bin にあるキーでも、同じ要求の中の遅い抽出を待って in-flight のまま残る。除くと、
/// その間に来た新しい世代でそのキーが描かれない。worker の結果が後から届いても、テクスチャを
/// 差し替えるだけで害は無い。
/// キーの導出は [`wanted_icon_keys`] と同じく `SearchResult::icon_key` ただ 1 つである。
pub(crate) fn cached_icon_candidates<V>(
    rows: &[SearchResult],
    ranges: &[std::ops::Range<usize>],
    have: &HashMap<String, V>,
    attempts: &HashMap<String, u8>,
    probed: &HashSet<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for range in ranges {
        let Some(slice) = rows.get(range.clone()) else {
            continue;
        };
        for r in slice {
            let Some(key) = r.icon_key() else { continue };
            if !have.contains_key(key)
                && attempts.get(key).copied().unwrap_or(0) < ICON_MAX_ATTEMPTS
                && !probed.contains(key)
                && !out.iter().any(|k| k == key)
            {
                out.push(key.to_string());
            }
        }
    }
    out
}

/// 世代交代フレームで保持してよいキーの集合（`retain_visible` の入力）。
///
/// **行の性質でここを絞らない**（#1133）。狭いと、抽出した直後の世代交代でテクスチャを落として
/// 積み直す往復になる。この関数は導出が返したキーをそのまま集める。
pub(crate) fn visible_icon_keys(rows: &[SearchResult]) -> HashSet<String> {
    rows.iter()
        .filter_map(|r| r.icon_key())
        .map(str::to_owned)
        .collect()
}

/// `keys` のうち、フォルダの行のキー。
pub(crate) fn folder_icon_keys(rows: &[SearchResult], keys: &[String]) -> HashSet<String> {
    rows.iter()
        .filter(|r| r.is_folder)
        .filter_map(|r| r.icon_key())
        .filter(|key| keys.iter().any(|k| k == key))
        .map(str::to_owned)
        .collect()
}

/// 行に対応するテクスチャを引く（描画側）。フォルダの行は、キーの絵が無い間 `folder_icon` を引く。**`path` で引いてはならない**——
/// [`snotra_core::ui_types::IconSource::Explicit`] の行は表示文字列とキーが別物である。
pub(crate) fn icon_for_row<'a, V>(
    icons: &'a HashMap<String, V>,
    folder_icon: Option<&'a V>,
    row: &SearchResult,
) -> Option<&'a V> {
    let key = row.icon_key()?;
    icons
        .get(key)
        .or_else(|| folder_icon.filter(|_| row.is_folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_to_color_image_roundtrips_rgba8() {
        // 2x2 RGBA8 PNG を png クレートで作り、decode して画素が一致することを確認。
        let mut png_buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_buf, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            // R,G,B,A の 4 画素（straight alpha）
            w.write_image_data(&[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
            ])
            .unwrap();
        }
        let img = super::png_to_color_image(&png_buf).expect("decode");
        assert_eq!(img.size, [2, 2]);
        assert_eq!(
            img.pixels[0],
            egui::Color32::from_rgba_unmultiplied(255, 0, 0, 255)
        );
        assert_eq!(
            img.pixels[3],
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 128)
        );
    }

    // needs_extraction / retain_visible は値型 V でジェネリック化してある（egui::TextureHandle は
    // ctx 無しに生成できずユニットテストで present/drop 経路を検証できないため）。ダミー値
    // HashMap<String, u32> で present→skip / missing→skip / new→needs、retain の drop/keep を実際に検証する。

    #[test]
    fn needs_extraction_retries_until_attempt_cap() {
        let mut have: HashMap<String, u32> = HashMap::new();
        have.insert("present.exe".into(), 1);
        let mut attempts: HashMap<String, u8> = HashMap::new();
        attempts.insert("once.exe".into(), 1);
        attempts.insert("capped.exe".into(), ICON_MAX_ATTEMPTS);

        assert!(
            super::needs_extraction("new.exe", &have, &attempts),
            "未知は要抽出"
        );
        assert!(
            super::needs_extraction("once.exe", &have, &attempts),
            "1 度失敗しただけでは諦めない（#692: 一過性の失敗を恒久扱いしない）"
        );
        assert!(
            !super::needs_extraction("capped.exe", &have, &attempts),
            "上限に達したら再抽出しない（無限リトライを作らない）"
        );
        assert!(
            !super::needs_extraction("present.exe", &have, &attempts),
            "既取得は再抽出しない"
        );
    }

    #[test]
    fn retain_visible_drops_out_of_set() {
        let mut textures: HashMap<String, u32> = HashMap::new();
        textures.insert("keep.exe".into(), 1);
        textures.insert("drop.exe".into(), 2);
        let mut visible: HashSet<String> = HashSet::new();
        visible.insert("keep.exe".into());

        super::retain_visible(&mut textures, &visible);

        assert_eq!(textures.len(), 1);
        assert!(textures.contains_key("keep.exe"), "可視集合内は保持される");
        assert!(
            !textures.contains_key("drop.exe"),
            "可視集合外は drop される"
        );
    }

    // ---- 行 → アイコンキーの読み（#1133）--------------------------------------------

    fn row(path: &str, icon: snotra_core::ui_types::IconSource) -> SearchResult {
        SearchResult {
            name: "n".into(),
            path: path.into(),
            is_folder: false,
            is_error: false,
            icon,
        }
    }

    #[test]
    fn cached_icon_rows_unions_prefetch_and_the_selected_neighbourhood() {
        // 前フレームの範囲と、選択行の上下 rows_in_view 行。
        assert_eq!(super::cached_icon_rows(0..10, 30, 8, 200), [0..10, 22..39]);
        // 選択行が先頭: 下側だけ。
        assert_eq!(super::cached_icon_rows(0..10, 0, 8, 200), [0..10, 0..9]);
        // 末尾でクランプする（前フレームの範囲が新しい世代の件数を超えても落ちない）。
        assert_eq!(super::cached_icon_rows(150..180, 3, 8, 5), [5..5, 0..5]);
        // 行が無い。
        assert_eq!(super::cached_icon_rows(0..10, 0, 8, 0), [0..0, 0..0]);
        // rows_in_view = 0 でも選択行そのものは引く。
        assert_eq!(super::cached_icon_rows(0..0, 4, 0, 10), [0..0, 4..5]);
    }

    #[test]
    fn cached_icon_candidates_skips_held_given_up_probed_and_keyless_rows() {
        use snotra_core::ui_types::IconSource;
        let rows = vec![
            row(r"C:\held.exe", IconSource::FromPath),
            row(r"C:\given_up.exe", IconSource::FromPath),
            row(r"C:\probed.exe", IconSource::FromPath),
            row("https://example.com", IconSource::Skip),
            row(r"C:\new.exe", IconSource::FromPath),
            row(r"C:\far.exe", IconSource::FromPath),
        ];
        let mut have: HashMap<String, u32> = HashMap::new();
        have.insert(r"C:\held.exe".into(), 1);
        let mut attempts: HashMap<String, u8> = HashMap::new();
        attempts.insert(r"C:\given_up.exe".into(), ICON_MAX_ATTEMPTS);
        attempts.insert(r"C:\new.exe".into(), 1); // 1 度失敗しただけでは諦めていない
        let probed: HashSet<String> = [r"C:\probed.exe".to_string()].into();
        // 2 つの範囲が重なっても 1 回だけ。範囲外（far）は載らない。
        let got = super::cached_icon_candidates(&rows, &[0..5, 3..5], &have, &attempts, &probed);
        assert_eq!(got, vec![r"C:\new.exe".to_string()]);
        // 範囲が行数を超えていたら、その範囲は飛ばす（パニックしない）。
        let beyond = 4..99;
        let got = super::cached_icon_candidates(
            &rows,
            std::slice::from_ref(&beyond),
            &have,
            &attempts,
            &probed,
        );
        assert!(got.is_empty());
    }

    #[test]
    fn wanted_icon_keys_skips_rows_that_take_no_icon() {
        use snotra_core::ui_types::IconSource;
        let rows = vec![
            row("https://example.com/?q={query}", IconSource::Skip),
            row(r"C:\a.exe", IconSource::FromPath),
        ];
        let have: HashMap<String, u32> = HashMap::new();
        let wanted = super::wanted_icon_keys(&rows, &have, &HashMap::new(), &HashSet::new());
        assert_eq!(
            wanted,
            vec![r"C:\a.exe".to_string()],
            "Skip の行は 1 件も載らない（URL 文字列をシェルへ問い合わせない）"
        );
    }

    #[test]
    fn wanted_icon_keys_uses_the_explicit_key_not_the_path() {
        use snotra_core::ui_types::IconSource;
        let rows = vec![row(
            r"C:\Windows\notepad.exe {query}",
            IconSource::Explicit(r"C:\Windows\notepad.exe".into()),
        )];
        let have: HashMap<String, u32> = HashMap::new();
        let wanted = super::wanted_icon_keys(&rows, &have, &HashMap::new(), &HashSet::new());
        assert_eq!(wanted, vec![r"C:\Windows\notepad.exe".to_string()]);
    }

    #[test]
    fn wanted_icon_keys_never_loads_icons_for_error_rows() {
        // **`path` が実在ディレクトリでも載らないことを、その形の行で測る**（#1133 plan-review B-1）。
        // `folder::error_result` は read_dir 失敗時に**実在するディレクトリの絶対パス**を入れる。
        // #1134 でこの関数から `is_error` の条件を外したので、これは導出が要求側まで届いている
        // ことの検知器でもある——**`icon_key` の `is_error` 判定を潰すと赤になることを実測した**
        // （2026-08-19）。
        use snotra_core::ui_types::IconSource;
        let err = SearchResult {
            name: String::new(),
            path: r"C:\Windows".into(),
            is_folder: false,
            is_error: true,
            icon: IconSource::FromPath,
        };
        let explicit_err = SearchResult {
            is_error: true,
            icon: IconSource::Explicit(r"C:\Windows\notepad.exe".into()),
            ..row("x", IconSource::FromPath)
        };
        let have: HashMap<String, u32> = HashMap::new();
        let wanted = super::wanted_icon_keys(
            &[err, explicit_err],
            &have,
            &HashMap::new(),
            &HashSet::new(),
        );
        assert!(
            wanted.is_empty(),
            "エラー行は FromPath でも Explicit でも抽出要求に載らない（実際に得た: {wanted:?}）"
        );
    }

    /// **要求側だけを測るテストでは足りなかった**（足りなかった機序は #1134）。ゆえに**キーが既に
    /// `icon_textures` に在る状態**から、保持（[`visible_icon_keys`]）→ 剪定（[`retain_visible`]）
    /// → 引き（[`icon_for_row`]）の連鎖を通して測る。
    ///
    /// **旧構造を再現する変異**（要求側へ `is_error` の条件を戻し、導出の折り込みを外す）では、
    /// [`wanted_icon_keys`] のエラー行テストは**緑のまま**ここだけが赤になった（2026-08-19 実測）。
    /// **この対照がこのテストを別に置く理由である**——今は両方が同時に赤くなるが、それは両者が
    /// 同じ導出を通るようになった結果であって、片方で足りることの根拠ではない。
    ///
    /// (c) が (a)(b) と独立に在るのは、**引きを保持側の挙動に依存させない**ためである——剪定の方針は
    /// 費用の都合で変わりうるが、エラー行が引けないことはそれと別に成り立たねばならない。
    #[test]
    fn error_row_never_resolves_a_texture_from_a_previous_generation() {
        use snotra_core::ui_types::IconSource;
        // `folder::error_result` と同形の行（`path` は実在ディレクトリ・`name` は空）。
        let err = SearchResult {
            name: String::new(),
            path: r"C:\Windows".into(),
            is_folder: false,
            is_error: true,
            icon: IconSource::FromPath,
        };
        let explicit_err = SearchResult {
            is_error: true,
            icon: IconSource::Explicit(r"C:\Windows\notepad.exe".into()),
            ..row("x", IconSource::FromPath)
        };

        // (a) 保持: 前の世代のキーを可視集合が拾わない
        let visible = super::visible_icon_keys(std::slice::from_ref(&err));
        assert!(
            !visible.contains(r"C:\Windows"),
            "エラー行の path が可視集合に載っている（実際に得た: {visible:?}）"
        );

        // (b) 剪定: 前の世代で抽出済みのテクスチャが落ちる
        let mut icons: HashMap<String, u32> = HashMap::new();
        icons.insert(r"C:\Windows".into(), 1);
        super::retain_visible(&mut icons, &visible);
        assert!(
            icons.is_empty(),
            "エラー行の世代で前の世代のテクスチャが残った（実際に得た: {icons:?}）"
        );

        // (c) 引き: **剪定を通していない**マップからでも引けない
        let mut stale: HashMap<String, u32> = HashMap::new();
        stale.insert(r"C:\Windows".into(), 1);
        assert!(
            super::icon_for_row(&stale, Some(&0), &err).is_none(),
            "剪定を経ずにテクスチャが残っている状態で、エラー行が絵を引いた"
        );

        // (d) Explicit のエラー行も同じ
        stale.insert(r"C:\Windows\notepad.exe".into(), 2);
        assert!(
            super::icon_for_row(&stale, Some(&0), &explicit_err).is_none(),
            "Explicit のエラー行が絵を引いた"
        );
    }

    #[test]
    fn wanted_icon_keys_excludes_present_capped_pending_and_duplicates() {
        use snotra_core::ui_types::IconSource;
        let rows = vec![
            row("present.exe", IconSource::FromPath),
            row("capped.exe", IconSource::FromPath),
            row("pending.exe", IconSource::FromPath),
            row("new.exe", IconSource::FromPath),
            row("new.exe", IconSource::FromPath), // 重複
        ];
        let mut have: HashMap<String, u32> = HashMap::new();
        have.insert("present.exe".into(), 1);
        let mut attempts: HashMap<String, u8> = HashMap::new();
        attempts.insert("capped.exe".into(), ICON_MAX_ATTEMPTS);
        let mut pending: HashSet<String> = HashSet::new();
        pending.insert("pending.exe".into());

        let wanted = super::wanted_icon_keys(&rows, &have, &attempts, &pending);

        assert_eq!(wanted, vec!["new.exe".to_string()]);
    }

    #[test]
    fn visible_icon_keys_omits_rows_that_take_no_icon() {
        use snotra_core::ui_types::IconSource;
        let rows = vec![
            row("https://example.com", IconSource::Skip),
            row(r"C:\a.exe", IconSource::FromPath),
            row("b args", IconSource::Explicit(r"C:\b.exe".into())),
        ];
        let visible = super::visible_icon_keys(&rows);
        assert!(!visible.contains("https://example.com"));
        assert!(visible.contains(r"C:\a.exe"));
        assert!(
            visible.contains(r"C:\b.exe"),
            "Explicit の行は **キー** で保持集合に入る（path で入れると抽出直後に drop される）"
        );
    }

    #[test]
    fn folder_row_uses_the_generic_icon_until_its_own_arrives() {
        use snotra_core::ui_types::IconSource;
        let folder = SearchResult {
            is_folder: true,
            ..row(r"C:\d", IconSource::FromPath)
        };
        let file = row(r"C:\a.exe", IconSource::FromPath);
        let error = SearchResult {
            is_error: true,
            ..folder.clone()
        };
        let mut icons: HashMap<String, u32> = HashMap::new();
        assert_eq!(super::icon_for_row(&icons, Some(&1), &folder), Some(&1));
        assert_eq!(super::icon_for_row(&icons, None, &folder), None);
        assert_eq!(super::icon_for_row(&icons, Some(&1), &file), None);
        assert_eq!(super::icon_for_row(&icons, Some(&1), &error), None);
        icons.insert(r"C:\d".into(), 2);
        assert_eq!(super::icon_for_row(&icons, Some(&1), &folder), Some(&2));

        let keys = [r"C:\d".to_string(), r"C:\a.exe".to_string()];
        let rows = [folder, file, error];
        assert_eq!(
            super::folder_icon_keys(&rows, &keys),
            HashSet::from([r"C:\d".to_string()])
        );
        assert!(super::folder_icon_keys(&rows, &keys[1..]).is_empty());
    }

    #[test]
    fn icon_for_row_looks_up_by_key_not_by_path() {
        use snotra_core::ui_types::IconSource;
        let mut icons: HashMap<String, u32> = HashMap::new();
        icons.insert(r"C:\Windows\notepad.exe".into(), 7);
        let r = row(
            r"C:\Windows\notepad.exe {query}",
            IconSource::Explicit(r"C:\Windows\notepad.exe".into()),
        );
        assert_eq!(super::icon_for_row(&icons, None, &r), Some(&7));
        // Skip の行は、たとえ `path` に一致するキーが在っても引かない。
        icons.insert("https://example.com".into(), 9);
        let s = row("https://example.com", IconSource::Skip);
        assert_eq!(super::icon_for_row(&icons, None, &s), None);
    }

    /// アイコン抽出ゲートが [`crate::egui_shell::results_view::RowsSnapshot::input_idle`] の
    /// **意味論のまま**立っていることを、**ソーステキストで**固定する（#1133）。
    ///
    /// **述語のテストでは呼び出し点の脱落を検出できない**（この規範の正本は
    /// `launcher_controller/activation/tests.rs` の
    /// `activation_entry_points_consult_the_display_gate` の doc）。
    /// `input_idle` が運ぶのは「main の `search_debounce` が armed でないか」だけで、
    /// `ResultsView` にはテスト席が無い（構築が `AppHandle` を要求する）——ソーステキスト検査は
    /// そのどちらも要らない。
    ///
    /// **この検査が `view.rs` にも `results_view.rs` にも住めない理由**（移設してはならない）:
    /// 探す綴りは assert 自身の文字列リテラルとして**この検査のソースに書かれている**。検査を
    /// 被検査ファイルへ置くと `include_str!` の母集団に needle が混入し、**本物のゲートを消しても
    /// 自分自身のリテラルが見つかって緑のまま通る**——永久に落ちない不動点になる。#1133 で、
    /// 実際に `results_view.rs` へ置いた版がゲートの削除の変異では検出されなかった。
    /// **両方のファイルから独立した第三の場所に置くことが、この検査の成立条件である。**
    ///
    /// **これが落ちたとき失うもの**: instant 行のアイコンを出さない仕様（`SPEC.md` §3.4 / §19.5）を
    /// **キー側ではなくこのゲート側で**表現すると、`input_idle` は「打鍵が止まった」より広い述語
    /// なので、**worker 走査中のアイコン取得まで一緒に遅れる**退行が入る（`RowsSnapshot::input_idle`
    /// の doc が `is_unsettled` について「同じ修正を当ててはならない」と名指ししている・#1074）。
    /// しかも**絵は正しく見える**ため、挙動テストでは検出されない。
    ///
    /// **残る死角は 2 つある。**
    /// 1. 測っているのは部分文字列一致であって呼び出しではない。ゲートを別ヘルパーへ移しても、
    ///    本体にこの綴りが残れば緑のまま通る。
    /// 2. **より踏みやすい迂回がある**——`view.rs` が呼ぶ `is_search_armed()` の**中身**へ instant の
    ///    条件を足せば、同じ害を、ここが見ている `view.rs` の 1 行を 1 文字も変えずに達成できる。
    ///    **そこまで綴りで縛る形は採らない**——正当なリファクタリングまで赤にする検知器は無視される
    ///    ようになる（#1133 のユーザー裁定「必要な分だけ縛る」）。
    ///
    /// **icons.bin からの描画（`ResultsView::draw_cached_icons`）はこのゲートの外にある**（#1666）。
    /// ゲートが控えるのはシェルへの問い合わせ（worker の抽出）であって、icons.bin からの decode では
    /// ない。この検査はゲートの綴りを見るだけで、その外に何があるかは見ない。
    ///
    /// **存在形の assert だけで書く**（否定形は母集団が消えたときに沈黙する）。`include_str!` の
    /// 母集団は実ファイル全体なので空になりえない。
    #[test]
    fn icon_gate_keeps_input_idle_semantics() {
        let view = include_str!("view.rs");
        assert!(
            view.contains("let input_idle = !self.controller.is_search_armed();"),
            "view.rs の input_idle が search_debounce の armed 以外を材料にしている——\
             instant のスキップをこのゲートで表現すると worker 走査中のアイコン取得まで遅れる（#1074 / #1133）"
        );
        let results_view = include_str!("results_view.rs");
        assert!(
            results_view.contains("if snapshot.input_idle {"),
            "アイコン抽出要求が input_idle ゲートの内側に無い——連打中に icon worker を積む\
             perf 退行が戻る（#532 SU4 の系譜）"
        );
    }
}
