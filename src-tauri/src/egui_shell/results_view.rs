//! 結果リストウィンドウ（"results"）の egui view（#646）。main（SearchWindowView）が発行する
//! RowsSnapshot を描くだけの従属 view——検索状態の所有者は main のまま（一方向データフロー・
//! #646）。クリックは ResultsShared.clicked へ積んで main を wake する（遅延 dispatch）。
//! ウィンドウの可視性・サイズ・位置の driver は main 側（hidden ウィンドウは update() が走らないため）。
//! hide は外部（`hide_egui_main` / main の `drive_results_window`）が所有する。runtime に
//! view 側から hide する API は無い（#671・#660）。

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use snotra_core::ui_types::SearchResult;
use tauri::Manager;

use crate::commands::IconOutcome;
use crate::egui_shell::icon_textures::ICON_MAX_ATTEMPTS;
use crate::egui_shell::{IconMsg, RowTheme, ScrollbarColors, retain_visible};

/// main が毎フレーム発行する描画用スナップショット（#646）。
#[derive(Clone, Default, PartialEq)]
pub(crate) struct RowsSnapshot {
    /// 描画する行。**空 = results ウィンドウは非表示**（別途 `show` フラグは持たない・/simplify）——
    /// main は「表示すべきでないフレーム」に空の行を発行するため、`rows.is_empty()` が
    /// 可視性そのものを表す。2 つの書き込みを手で同期させる規約を型で消す。
    ///
    /// **`Arc` で持つのは、results が毎フレーム snapshot を `clone` して受け取るためである**
    /// （lock を描画の間じゅう握らないため）。`Vec` だと受け取りのたびに行数ぶんの `String` を
    /// 複製し、ポインタ移動のように毎フレーム描く場面でそれが乗り続ける（額は
    /// `PERFORMANCE.md`「採用: results の snapshot の受け取りで行を複製しない」）。発行側も行を
    /// 複製しない——行の所有者 `SearchState` が同じ `Arc` を持ち、発行はそれを共有する
    /// （[`ResultsShared::publish`]・#1279）。
    pub rows: std::sync::Arc<[snotra_core::ui_types::SearchResult]>, // ui_types が正（engine ではない）・PartialEq/Eq derive 済み
    pub selected: usize,
    /// 結果集合が総入れ替えされるたびに main が加算するカウンタ（#632・#646）。`selected` の値だけでは「打鍵で結果が丸ごと変わったが selected は
    /// 偶然 0 のまま」を検出できないため、この世代番号で ResultsView の scroll gate を
    /// 独立にリセットする。Default=0（PartialEq 比較にも自然に入る）。
    pub generation: u64,
    /// main の `search_debounce` が**armed でない**かどうか（最後の打鍵から armed の窓が過ぎたか、`cancel` されたか。[`crate::egui_shell::layout::Debouncer::is_armed`] の**否定**）。連打中は icon worker を積まない perf 最適化のゲートで（**控えるのは worker の抽出だけである**。icons.bin にあるアイコンは、ゲートによらず描く前に引く・`ResultsView::draw_cached_icons`・#1666）、`ResultsView` は `search_debounce` を持てないため、main が代わりに live 値を snapshot に載せて運ぶ（#532・#646）。Default=false（PartialEq 比較にも自然に入る。armed → 非 armed の遷移だけで snapshot 差分が生まれ wake が 1 回走るのは「打鍵停止後にアイコン要求を起こす」という意図どおりの信号）。
    ///
    /// **「打鍵が止まった」より広い**（#1074）——`armed` は [`crate::egui_shell::layout::Debouncer::cancel`] でも下りるため、Enter の flush 経路を通った直後もここは真になる。名前が言うのは**debounce が armed でないこと**であって、ユーザーが打鍵を止めたことではない。
    ///
    /// **これは perf ヒューリスティックであって正しさの述語ではない。** [`crate::egui_shell::search_state::SearchState::is_unsettled`]（最終クエリの結果が未反映か）とは別概念であり、否定の関係にも無い——食い違うのは `armed == false` かつ、あちらの残る disjunct のいずれかが立つときである（#1079 で `pending != 0` に「folder の往復を跨いで運ばれた未反映」が加わったため、**式ではなく `is_unsettled` の doc を正本として指す**）。**同じ修正を当ててはならない**（worker 走査中のアイコン取得が遅れて悪化する）。
    pub input_idle: bool,
}

impl RowsSnapshot {
    /// 発行前の差分判定。main は無変化フレームでも repaint する（入力欄のキャレット点滅だけでも）
    /// ので、ここは毎フレーム走る。
    ///
    /// **行は `Arc` 同士で比べる（`**` で外してスライス同士にしない）。** std の `Arc` の `==` は
    /// 中身が `Eq` のとき先にポインタの一致を見るので、行の所有者と同じ `Arc` を渡す限り行の比較は
    /// O(1) で終わる。スライス同士に書き換えると毎フレーム全行の中身比較に戻るが、判定の結果は
    /// 変わらないので**どの検査も検出しない**（#1279）。
    ///
    /// **行の比較を `generation` で置き換えてはならない**——表示ゲートが反転したフレームは
    /// 世代を進めずに空の行を発行する（`view.rs` の `plain_hidden`）。比較を世代から始めるのは
    /// 連言の評価順にすぎず、行の差し替え直後（別の `Arc`・世代も進んでいる）に中身比較を
    /// 走らせないためである。
    ///
    /// **フィールドを増やしたらここも増やす**——先頭の分解束縛が漏れを compile-fail にする。
    pub(crate) fn matches(
        &self,
        rows: &std::sync::Arc<[SearchResult]>,
        selected: usize,
        generation: u64,
        input_idle: bool,
    ) -> bool {
        let Self {
            rows: cur_rows,
            selected: cur_selected,
            generation: cur_generation,
            input_idle: cur_input_idle,
        } = self;
        *cur_generation == generation
            && *cur_selected == selected
            && *cur_input_idle == input_idle
            && cur_rows == rows
    }
}

/// main と results が共有する一方向フローの入れ物（managed state）。
#[derive(Default)]
pub(crate) struct ResultsShared {
    pub snapshot: std::sync::Mutex<RowsSnapshot>,
    /// クリックされた行（last-wins）。**世代を同梱する**（#699）——裸の index は、積んだ
    /// フレームと消費するフレームの間に行集合が総入れ替えされると**別の行を指す**。
    /// `activate` の `.get(index)` は境界チェックであって行の同一性チェックではないので、
    /// index が生きていれば別の行が起動してしまう。
    ///
    /// **取り出しは `take_clicked_for` だけを使う**（フィールドが private なので、世代照合を
    /// 迂回して index を得る経路が型から消えている）。不変条件を単一の通過点に閉じ込める形である
    /// （`docs/development-principles.md`「規則を守らせる強さ」の原則 2）。
    ///
    /// **reset-on-show 用の専用クリアは置かない**——`SearchState::reset` が世代を進めるため、
    /// hide を跨いだ stale クリックは同じ照合で失効する。専用クリアを足すと「クリアする経路」と
    /// 「世代で弾く経路」の 2 本立てになり、どちらが正本か読めなくなる。
    clicked: std::sync::Mutex<Option<(u64, usize)>>,
}

/// `take_clicked_for` の結果（#699）。`Option<usize>` にしないのは、**「クリックが無かった」と
/// 「世代不一致で捨てた」を呼び出し側が区別できるようにする**ため——破棄は目に見えない経路で、
/// 手で再現もできないので、trace を出せる形にしておく。
pub(crate) enum ClickTake {
    /// 世代が一致した。起動してよい。
    Current(usize),
    /// 世代が食い違った。**破棄した**（スロットは空になっている）。
    Stale { stamped: u64 },
    /// クリックは積まれていなかった。
    None,
}

impl ResultsShared {
    /// main が描画用 snapshot を発行する。差があったときだけ差し替え、`true` を返す
    /// （呼び出し側が results を wake する。wake を中に持たないのは、ここを `AppHandle` 無しで
    /// テストするため）。
    ///
    /// 行は `Arc::clone` で共有し、複製しない（#1279）——選択の移動や `input_idle` の反転だけの
    /// フレームでも、行の所有者が持つバッファをそのまま指す。
    pub(crate) fn publish(
        &self,
        rows: &std::sync::Arc<[SearchResult]>,
        selected: usize,
        generation: u64,
        input_idle: bool,
    ) -> bool {
        let mut guard = self.snapshot.lock().unwrap();
        if guard.matches(rows, selected, generation, input_idle) {
            return false;
        }
        *guard = RowsSnapshot {
            rows: std::sync::Arc::clone(rows),
            selected,
            generation,
            input_idle,
        };
        true
    }

    /// results 側が積んだクリックを、**世代が一致するときだけ**取り出す（#699）。
    ///
    /// 不一致でも `take` する——残すと次フレーム以降に同じ stale クリックが再評価される。
    pub(crate) fn take_clicked_for(&self, generation: u64) -> ClickTake {
        match self.clicked.lock().unwrap().take() {
            Some((g, i)) if g == generation => ClickTake::Current(i),
            Some((g, _)) => ClickTake::Stale { stamped: g },
            None => ClickTake::None,
        }
    }

    /// results 側からクリックを積む。`generation` は**そのフレームで実際に描いた**
    /// `RowsSnapshot.generation` を渡すこと（別の値を渡すと照合が意味を失う）。
    pub(crate) fn push_clicked(&self, generation: u64, index: usize) {
        *self.clicked.lock().unwrap() = Some((generation, index));
    }
}

pub(crate) struct ResultsView {
    app_handle: tauri::AppHandle,
    /// font_family hot-reload 用（main の applied_font_family と同型・ctx がウィンドウごとに独立
    /// なため複製必須・#646）。
    applied_font_family: String,
    /// 直近に scroll_to_me した選択 index。選択変化時のみ scroll するための gate（#632）。
    last_scrolled_selected: Option<usize>,
    /// 直近に観測した snapshot の世代番号（#632・#646）。
    /// `RowsSnapshot.generation` との差分で「結果集合が総入れ替えされた」を検出し、
    /// `selected` の値が変わらない場合でも scroll gate を強制リセットする。
    last_generation: u64,
    /// path→TextureHandle（セッション内保持。可視集合に頭打ち・#532。TextureHandle はウィンドウの
    /// Context 従属のため、行描画と同じウィンドウに置く・#646）。
    icon_textures: HashMap<String, egui::TextureHandle>,
    /// path→抽出の失敗回数（#692）。**「失敗したか」ではなく「何回失敗したか」を持つ**
    /// ——一過性の失敗（シェルのアイコンキャッシュがコールドな場合など）を 1 度で恒久的な欠落として
    /// latch すると、その行は可視である限りグレーのプレースホルダのまま戻らない。
    /// 恒久的な失敗（パス不在・decode 不能）は `ICON_MAX_ATTEMPTS` を直接入れて即打ち切る。
    icon_attempts: HashMap<String, u8>,
    /// worker へ渡し済みだが IconMsg 未 drain の path（in-flight）。request_icons_for_results の
    /// wanted 収集から除外し、同一 settle に対する repaint 毎の重複 spawn を防ぐ（thread pileup
    /// 対策）。drain 時に remove する。show=false 時の明示 clear は行わない
    /// ——retain_visible が空 rows で textures/missing を自然に刈るのに合わせ、pending も次の
    /// request_icons_for_results 呼び出し（wanted 収集）で自然に収束する（#646）。
    icon_pending: HashSet<String>,
    icon_tx: Sender<IconMsg>,
    icon_rx: Receiver<IconMsg>,
    /// この世代で、描く前に icons.bin から引き済みのキー（#1666）。**世代交代で空にする**——
    /// 空にしないと、新しい世代で同じキーを引かず、worker の経路（ゲートの後）まで待つ。
    /// 引けなかったキー（icons.bin に無い・decode に失敗）も入る（毎フレーム引き直さないため）。
    /// 世代内のスクロールでは増えるだけで、上限は `snapshot.rows` の件数である。
    icon_cache_probed: HashSet<String>,
    /// 前フレームで描いた `ScrollArea` のスクロール位置（`clamped_offset().y`）。描く前に引く
    /// 範囲（`cached_icon_rows`）の材料で、描画より前にはこのフレームの値が無いため前の値を使う。
    last_list_offset_y: f32,
    /// 世代が変わってから、まだ worker へ 1 度も積んでいないか（#1666）。真の間に積んだ最初の
    /// 要求だけが、抽出完了の wake を配送の下限間隔の外へ出す。**世代ごとに 1 回に絞るのは、
    /// 迂回が許されるのは入力の洪水に比例しない要求だけだからである**。回数は世代の変わり目
    /// （打鍵・モードの出入り・索引の再構築後の再検索・表示し直し）の数で抑えられる（`snotra-egui-runtime/CLAUDE.md`
    /// 「配送の規律（フレームスケジューリング契約）」）——スクロールで積まれる 2 回目以降の要求まで
    /// 迂回させると、ホイールの洪水に比例する。
    icon_wake_bypass_pending: bool,
    /// 標準のフォルダの絵。用意が済むまで `None`。
    folder_icon: Option<egui::TextureHandle>,
}

impl ResultsView {
    pub(crate) fn new(app_handle: tauri::AppHandle) -> Self {
        let (icon_tx, icon_rx) = channel();
        Self {
            app_handle,
            applied_font_family: String::new(),
            last_scrolled_selected: None,
            last_generation: 0,
            icon_textures: HashMap::new(),
            icon_attempts: HashMap::new(),
            icon_pending: HashSet::new(),
            icon_tx,
            icon_rx,
            icon_cache_probed: HashSet::new(),
            last_list_offset_y: 0.0,
            icon_wake_bypass_pending: false,
            folder_icon: None,
        }
    }

    /// 渡された行の未取得アイコンを worker に積む（[`RowsSnapshot::input_idle`] 相当）。**`rows` は結果全件ではなく `layout::icon_prefetch_range` で絞った viewport 範囲である**——呼び出し側がそのフレームで実際に描いた `ScrollArea` の状態から導く（絞る理由と実測は同関数の doc）。ゆえに**描画より後に呼ぶ**（範囲がスクロール状態に依存するため）。in-flight（icon_pending）の path は除外し、抽出中の repaint（マウス移動・カーソル点滅等）による同一 path 集合への重複 spawn を防ぐ（thread pileup 対策）。spawn した path は icon_pending へ積み、drain で remove する。wanted が空なら insert も spawn もしない。
    fn request_icons_for_results(
        &mut self,
        rows: &[SearchResult],
        show_icons: bool,
        ctx: &egui::Context,
    ) {
        // **ここで config を読み直さない**（#673）。 呼び出し側（update()）が
        // フレーム冒頭で読んだ値を渡す——同一フレーム内で 2 度読むと、間に config_watcher の
        // 適用が挟まったとき「アイコンを積むかどうか」と「アイコン枠を描くかどうか」が
        // 食い違う（枠は描いたのに抽出は走らない、の 1 フレーム）。
        if !show_icons {
            return;
        }
        // **キーの導出は `SearchResult::icon_key` ただ 1 つである**（#1133 / #1134）——要求
        // （`wanted_icon_keys`）・引き（`icon_for_row`）・剪定（`visible_icon_keys`）が同じ導出を
        // 通ることだけが、「抽出したものを引ける」「列挙失敗行が絵を引かない」の根拠である。
        let wanted = crate::egui_shell::wanted_icon_keys(
            rows,
            &self.icon_textures,
            &self.icon_attempts,
            &self.icon_pending,
        );
        if wanted.is_empty() {
            return;
        }
        for p in &wanted {
            self.icon_pending.insert(p.clone());
        }
        // 世代ごとに最初の 1 回だけ迂回する（`icon_wake_bypass_pending` の doc）。旗は UI スレッドで
        // 取り出して worker のクロージャへ**値で**渡す——共有の旗にすると、古い世代の worker が
        // 新しい世代の分を消費する。**`wanted` が空の早期 return より後で取り出す**——描く前に
        // すべて引けて空だった世代でも、後でスクロールやリサイズで積む最初の分は迂回させる。それでも
        // 迂回は世代の変わり目の数で抑えられる（条件は `icon_wake_bypass_pending` の doc）。
        let bypass_gate = std::mem::take(&mut self.icon_wake_bypass_pending);
        crate::trace::spike::mark("request", wanted.len() as i64, 0);
        let folders = crate::egui_shell::folder_icon_keys(rows, &wanted);
        self.spawn_icon_load(wanted, folders, ctx.clone(), bypass_gate);
    }

    /// 標準のフォルダの絵を、用意が済んでいればテクスチャにする。
    fn load_folder_icon(&mut self, ctx: &egui::Context) {
        if self.folder_icon.is_none() {
            self.folder_icon = crate::icon::generic_folder_png()
                .and_then(crate::egui_shell::png_to_color_image)
                .map(|img| ctx.load_texture("generic-folder", img, egui::TextureOptions::LINEAR));
        }
    }

    /// icons.bin にあるアイコンを、描く前に UI スレッドで decode してテクスチャにする（#1666）。
    /// 引く行は [`crate::egui_shell::cached_icon_rows`]、引くキーは
    /// [`crate::egui_shell::cached_icon_candidates`] が決める。icons.bin に無いものは、
    /// worker の経路（`request_icons_for_results`・ゲートの後）がこれまでどおり抽出する。
    ///
    /// **`IconCacheState` のロックを待たない**——worker の `ensure_icon_cache_loaded_if_enabled` は
    /// icons.bin のロードをロックの中で行う。取れなければこのフレームは引かず、引き済みにも入れない
    /// （次のフレームで引き直す。来なければ worker の経路が拾う）。ロックを持つのは PNG のバイト列を
    /// 複製する間だけで、decode と `load_texture` はロックの外で行う。
    /// キャッシュが未ロード（`None`）なら引かない——ロードは worker の仕事のまま。
    ///
    /// **`icon_attempts` と `icon_pending` には触らない。** in-flight のキーも引く（理由は
    /// `cached_icon_candidates` の doc）。worker の結果が後から届けば、テクスチャを差し替えるだけである。
    ///
    /// `generation_changed` のフレームでは、前フレームのスクロール位置を使わない——前の世代の位置で
    /// あり、新しい世代は選択行へ飛ぶので、その位置の行は描かれない。
    fn draw_cached_icons(
        &mut self,
        rows: &[SearchResult],
        selected: usize,
        row_height: f32,
        generation_changed: bool,
        ui: &egui::Ui,
    ) {
        // 描画より前の、このウィンドウの中身の高さ。results ウィンドウは行の領域そのものなので、
        // `ScrollArea` の表示高と同じになる。
        let viewport_h = ui.available_height();
        let prefetch = if generation_changed {
            0..0
        } else {
            crate::egui_shell::layout::icon_prefetch_range(
                self.last_list_offset_y,
                viewport_h,
                row_height,
                rows.len(),
            )
        };
        let rows_in_view = if row_height > 0.0 && viewport_h.is_finite() {
            (viewport_h.max(0.0) / row_height).ceil() as usize + 1
        } else {
            0
        };
        let ranges =
            crate::egui_shell::cached_icon_rows(prefetch, selected, rows_in_view, rows.len());
        let keys = crate::egui_shell::cached_icon_candidates(
            rows,
            &ranges,
            &self.icon_textures,
            &self.icon_attempts,
            &self.icon_cache_probed,
        );
        if keys.is_empty() {
            return;
        }
        let Some(icons) = self.app_handle.try_state::<crate::icon::IconCacheState>() else {
            return;
        };
        let pngs: Vec<(String, Option<Vec<u8>>)> = {
            let Ok(guard) = icons.try_lock() else {
                return;
            };
            let Some(cache) = guard.as_ref() else {
                return;
            };
            keys.into_iter()
                .map(|k| {
                    let png = cache.get(&k).map(<[u8]>::to_vec);
                    (k, png)
                })
                .collect()
        };
        for (key, png) in pngs {
            if let Some(img) = png
                .as_deref()
                .and_then(crate::egui_shell::png_to_color_image)
            {
                let handle = ui
                    .ctx()
                    .load_texture(&key, img, egui::TextureOptions::LINEAR);
                self.icon_textures.insert(key.clone(), handle);
            }
            self.icon_cache_probed.insert(key);
        }
    }

    /// 計測用。マージしない。表示行のうちアイコンを描いた行の数を記録する。
    fn mark_drawn(
        &self,
        snapshot: &RowsSnapshot,
        out: &egui::scroll_area::ScrollAreaOutput<Option<usize>>,
        row_height: f32,
        generation_changed: bool,
    ) {
        use crate::trace::spike::mark;
        let first = (out.state.clamped_offset().y / row_height).floor() as usize;
        let n = (out.inner_rect.height() / row_height).round() as usize;
        let rows: Vec<&SearchResult> = snapshot.rows.iter().skip(first).take(n).collect();
        let ext = |e: &str| {
            rows.iter()
                .filter(|r| r.path.to_ascii_lowercase().ends_with(e))
                .count() as i64
        };
        if generation_changed {
            mark("rows", ext(".lnk"), ext(".exe"));
        }
        let drawn = rows
            .iter()
            .filter(|r| {
                crate::egui_shell::icon_for_row(&self.icon_textures, self.folder_icon.as_ref(), r)
                    .is_some()
            })
            .count();
        mark("drawn", drawn as i64, rows.len() as i64);
    }

    /// 現結果集合の未取得アイコンを別スレッドで抽出し IconMsg を channel へ送る（#532）。folder の
    /// per-nav thread パターン踏襲。token は載せない（staleness はアイコンキーで無害）。
    /// show_icons=false 時は呼ばない（呼び出し側でガード）。worker の wake は、`bypass_gate` が偽なら
    /// clone した results の ctx の `request_repaint()`（#646）、真なら下限間隔を迂回する wake である。
    /// 真にしてよい条件は `icon_wake_bypass_pending` の doc にある（#1666）。
    fn spawn_icon_load(
        &self,
        paths: Vec<String>,
        folders: HashSet<String>,
        egui_ctx: egui::Context,
        bypass_gate: bool,
    ) {
        if paths.is_empty() {
            return;
        }
        let app = self.app_handle.clone();
        let tx = self.icon_tx.clone();
        std::thread::spawn(move || {
            let (Some(state), Some(icons)) = (
                app.try_state::<crate::AppState>(),
                app.try_state::<crate::icon::IconCacheState>(),
            ) else {
                return;
            };
            let bypass = std::sync::atomic::AtomicBool::new(bypass_gate);
            crate::commands::load_icon_pngs(&state, &icons, paths, &folders, |path, outcome| {
                // **「取れなかった」を 1 つに潰さない**（#692）。`retryable=false` は
                // 「このパスにアイコンは無い」に近い恒久的失敗で、driver は即座に打ち切る。
                let msg = match outcome {
                    IconOutcome::Png(bytes) => {
                        match crate::egui_shell::png_to_color_image(&bytes) {
                            Some(img) => IconMsg::Loaded(path, img),
                            // decode 失敗は保存済みバイト列の問題であり、再試行しても同じ。
                            None => {
                                crate::trace_main(
                                    "egui_icon:decode_failed",
                                    serde_json::json!({ "path": path, "bytes": bytes.len() }),
                                );
                                IconMsg::Missing(path, false)
                            }
                        }
                    }
                    IconOutcome::GenericFolder => IconMsg::GenericFolder(path),
                    IconOutcome::Failed(reason) => IconMsg::Missing(path, reason.is_transient()),
                    // キャッシュ自体が使えなかった（show_icons=false / 無効化と競合）。
                    // パス固有の失敗ではないので再試行してよい。
                    IconOutcome::Unavailable => IconMsg::Missing(path, true),
                };
                let changes_picture = !matches!(msg, IconMsg::GenericFolder(_));
                crate::trace::spike::mark("got", matches!(msg, IconMsg::Loaded(..)) as i64, 0);
                if tx.send(msg).is_err() {
                    return;
                }
                // 完了を待たずに起こす。下限間隔の迂回は世代の最初の通知だけ (#1666)。標準の絵の
                // ままという通知に使うと、後から届く個別の絵が下限間隔を待つ。
                if changes_picture && bypass.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    crate::egui_shell::wake_results_bypassing_gate(&app);
                } else {
                    egui_ctx.request_repaint();
                }
            });
        });
    }
}

/// 行スクロールの指示（#714）。世代交代（結果集合の総入れ替え）は前のリストの位置を
/// 持ち越さず瞬時に選択行へ、選択移動（世代不変・↑↓）はアニメーションで寄せる。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RowScroll {
    None,
    Animated,
    Instant,
}

/// scroll gate（#632・選択変化時のみ）と世代検知（#714）から行スクロールの指示を導く純粋核。
/// 「先頭へ」ではなく「選択行へ」が正しい目標である——`on_escape` の folder/tool 復帰と
/// index 再構築後の再検索は selected≠0 のまま世代を進める（offset=0 直置き案を採らない理由・
/// #714）。
fn scroll_directive(selected: bool, do_scroll: bool, generation_changed: bool) -> RowScroll {
    if !(selected && do_scroll) {
        RowScroll::None
    } else if generation_changed {
        RowScroll::Instant
    } else {
        RowScroll::Animated
    }
}

fn row_hover_target(hovered: bool, is_error: bool) -> bool {
    hovered && !is_error
}

/// 1 行を描画。scroll の指示に従い選択行へ寄せる（gate は呼び出し側 `scroll_directive`・#632/#714）。
/// 返り値:
/// single_clicked。ダブルクリックは扱わない（§4.8 の double-click=選択は到達不能ゆえ落とす。
/// 単クリック=起動のみ・#532）。self を借りない関連関数
/// （借用衝突回避）。色/サイズは呼び出し側が都度導出する `RowTheme` から取る。
/// 2 行表示(#646): 上段名前・下段パス。行高は Metrics::row_height(呼び出し側注入)。
/// `show_icons=false` はアイコン枠自体を畳む（skip でなくレイアウト変更・#532）
/// ——文字が main の文字の列（`layout::text_column`）へ寄り、枠の分の空白が残らない（#1582）。
/// `bar_inset` は `Metrics::bar_inset`（縦の線の導出に使う。`layout::result_text_left` ほか）。
/// `reset_hover_animation` は結果集合の世代交代フレームだけ true。固定した行 ID の進捗を
/// 現在のポインタ状態へスナップし、古いホバーを別の行へ引き継がない（#724）。
#[allow(clippy::too_many_arguments)] // raster.rs::fill_mesh と同型（描画関数は座標/テーマ引数が集中する）
pub(crate) fn draw_result_row(
    ui: &mut egui::Ui,
    result: &SearchResult,
    selected: bool,
    scroll: RowScroll,
    reset_hover_animation: bool,
    icon: Option<&egui::TextureHandle>,
    show_icons: bool,
    theme: &RowTheme,
    row_h: f32,
    bar_inset: f64,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_h),
        egui::Sense::click(),
    );
    // **スクロール要求は可視性より前に出す。** 画面外の選択行を viewport へ引き戻すことが
    // この機構の目的そのものであり、下の早期 return より後ろへ落とすと、選択行が画面外の
    // ときに `scroll_to_me` が発火せず世代交代で選択行へ戻れなくなる（`show_rows` による
    // 仮想化を却下したのと同じ理由が、同じ形で戻ってくる・`layout::icon_prefetch_range` の doc）。
    if selected {
        match scroll {
            RowScroll::None => {}
            RowScroll::Animated => {
                // 選択変化時のみ（#632）。None=可視化に必要な最小限だけ（WebView2 の
                // block:"nearest" parity・Center だと中央維持で早期スクロール・#532）
                response.scroll_to_me(None);
            }
            RowScroll::Instant => {
                // 世代交代フレーム（#714）: 別のリストへの切り替えに前のリストの
                // スクロール位置は持ち越さない。アニメーション経路（0.1〜0.3s の連続描画）を
                // 通さず、次の repaint で offset を中間フレームなしに target へ置く。
                // 受容する残余（#714）: (a) ↑↓ 直後の in-flight
                // アニメーション中に世代が来ると target 置換までの残り時間が食い込みうる
                // （目標位置は正しい）。(b) 内容同一の reindex 再検索でも世代は進むため
                // 「アニメーション付きで選択行へ戻る」が「瞬時に戻る」へ変わる（頻度稀・目標は同じ）。
                response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
            }
        }
    }
    // **viewport の外に出た行は、ここから下を一切やらない。** 行の確保（＝ウィンドウ高・
    // スクロールバー・ピッチ）とスクロール要求は上で済んでおり、以降は「見えるものを描く」
    // 仕事だけである。`snapshot.rows` は可視行数ではなく `effective_result_limit`
    // （既定 200・設定次第で 1000）ゆえ、間引かないと画面に 8 行しか出ないフレームでも
    // 全行ぶんのアイコン描画とテキストレイアウトを払う。
    //
    // 実測（release・`kittest_row_draw_cost_probe`・可視 8 行の実寸ウィンドウ）: 画面外 1 行あたり
    // 約 0.8us で、1 フレームは rows=8 で 13us・200 で 156us・1000 で 807us だった。
    // 同じ idiom の先例は `snotra-settings/src/tabs/visual.rs` の `is_rect_visible`。
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    // hover のアニメーションは**間引きの下**で足りる。画面外の行は `hovered()` が偽ゆえ
    // 進捗は 0 へ向かうだけであり、スクロールで入ってきた行が 0 から立ち上がるのは
    // 望ましい挙動である（画面外で進んだ進捗を持ち込まない）。
    let hover_id = response.id.with("hover");
    let hover_target = row_hover_target(response.hovered(), result.is_error);
    let hover_progress = if reset_hover_animation {
        ui.ctx().animate_bool_with_time(hover_id, hover_target, 0.0)
    } else {
        ui.ctx().animate_bool_responsive(hover_id, hover_target)
    };
    let band_radius = crate::egui_shell::layout::RESULT_ROW_CORNER_RADIUS as f32;
    if selected {
        ui.painter().rect_filled(rect, band_radius, theme.selection);
    } else if hover_progress > 0.0 {
        ui.painter().rect_filled(
            rect,
            band_radius,
            theme.hover.gamma_multiply(hover_progress),
        );
    }
    // アイコン: show_icons=true のときのみ、アイコン枠（左端は面の線）の中心にテクスチャを
    // その一辺のまま描く。欠落（icon=None）は drawn placeholder（draw_icon_fallback）で埋める。
    // 位置は `layout.rs` の `//!`「余白と文字の位置の文法」から導く（#1582）。
    if show_icons {
        match icon {
            Some(tex) => {
                let icon_rect = egui::Rect::from_center_size(
                    egui::pos2(rect.left() + icon_center_x(bar_inset), rect.center().y),
                    egui::Vec2::splat(crate::icon::ICON_SIZE as f32),
                );
                ui.painter().image(
                    tex.id(),
                    icon_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            // 通常の欠落のみ placeholder。エラー行（is_error＝フォルダ列挙失敗行等）には
            // アイコン形の装飾を描かない（エラーメッセージに不要・#532）。
            None if !result.is_error => draw_icon_fallback(ui, rect, result, theme, bar_inset),
            None => {}
        }
    }
    // 2 行表示(#646): 上段 = 名前(全幅・末尾省略)、下段 = パス(全幅・左寄せ・
    // 幅超過時のみ中間省略)。name と path は別の行なので幅を取り合わない。
    // 文字の左端はアイコンの有無で決まり、右の限界は右の縁から文字の線（左右対称）である。
    let text_x =
        rect.left() + crate::egui_shell::layout::result_text_left(bar_inset, show_icons) as f32;
    let text_right = rect.right() - crate::egui_shell::layout::text_column(bar_inset) as f32;
    let avail = (text_right - text_x).max(0.0);
    let mut name_job = egui::text::LayoutJob::single_section(
        result.name.clone(),
        egui::TextFormat {
            font_id: egui::FontId::proportional(theme.name_size),
            color: theme.name_color,
            ..Default::default()
        },
    );
    name_job.wrap = egui::text::TextWrapping::truncate_at_width(avail);
    let name_galley = ui.painter().layout_job(name_job);
    // path 空(エラー行等)は名前 1 行を縦中央に単独描画
    if result.path.is_empty() {
        ui.painter().galley(
            egui::pos2(text_x, rect.center().y - name_galley.size().y / 2.0),
            name_galley,
            theme.name_color,
        );
        return response.clicked();
    }
    let path_font = egui::FontId::proportional(theme.path_size);
    let path_full =
        ui.painter()
            .layout_no_wrap(result.path.clone(), path_font.clone(), theme.path_color);
    let path_str = if path_full.size().x <= avail {
        result.path.clone()
    } else {
        // per-char 幅は実 galley から実測(CJK 過小評価対策・#632 の方針を継承)
        let per_char_px = path_full.size().x / (result.path.chars().count().max(1) as f32);
        truncate_middle(&result.path, avail, per_char_px)
    };
    let path_galley = ui
        .painter()
        .layout_no_wrap(path_str, path_font, theme.path_color);
    // 鏡像ケース(folder 列挙エラー行・snotra-core/src/folder.rs の error_result は
    // name 空・path 非空): 上段を空白にせず path 1 行を縦中央に単独描画
    //(上の path 空分岐と対称・#646)。
    if result.name.is_empty() {
        ui.painter().galley(
            egui::pos2(text_x, rect.center().y - path_galley.size().y / 2.0),
            path_galley,
            theme.path_color,
        );
        return response.clicked();
    }
    // 2 行ブロックを、**字形のインクの範囲**で rect の縦中央へ置く（#1578）。
    //
    // egui の galley は行送りを含み、公称の文字サイズより高い（Segoe UI で約 1.33 倍）。行の高さ
    // （`Metrics::row_height`）は公称サイズで積むので、galley の箱を中央に置いて行間 4 を足していた頃は
    // ブロックが行より高くなり、パスのディセンダーが選択の帯の下端を突き抜けた。そこで
    // (1) galley の間に行間を足さない（galley の行送りが行間を兼ねる）
    // (2) 中央に置くのは箱ではなくインク（`mesh_bounds`）——galley の上側には行送りの空きがあり、
    //     箱で中央に置くとインクが下へ偏る。
    // 収まることは `kittest_row_text_stays_inside_the_row` が `font_size` の全域で縛る。
    let name_h = name_galley.size().y;
    let ink_top = name_galley.mesh_bounds.top();
    let ink_bottom = name_h + path_galley.mesh_bounds.bottom();
    let top = rect.center().y - (ink_top + ink_bottom) / 2.0;
    ui.painter()
        .galley(egui::pos2(text_x, top), name_galley, theme.name_color);
    ui.painter().galley(
        egui::pos2(text_x, top + name_h),
        path_galley,
        theme.path_color,
    );
    response.clicked()
}

/// 行のリストを 1 フレーム分描く。**`tauri::AppHandle` にも `ResultsShared` にも触らない**ので、
/// `egui_kittest` の `Harness` から実コードのまま駆動できる（`mod tests` の kittest 検査）。
/// 先例と理由は `view.rs` の `search_input_ui`——純粋核へ出せない描画の不変条件は、実コードを
/// ヘッドレスで走らせる以外に測る手段が無い。
///
/// **返す `ScrollAreaOutput.content_size.y` が検出器の測定点である。** これは
/// `content_ui.min_size()`（egui 0.35 `scroll_area.rs`）＝**実際に積んだ行の総高**であり、
/// viewport にクランプされない。`layout::results_window_height(N, row_height)` と等しいことが
/// 「ウィンドウに N 行がちょうど収まる」の機械的な表現になる——**この 2 つを結ぶ検査は他に無い**
/// （`layout.rs` からは行間の余白が見えず、式が式であることしか測れない）。
///
/// `clicked` は `ScrollArea` の inner として返す。呼び出し側は `.inner` だけを読み、
/// `content_size` はテストだけが読む。
#[allow(clippy::too_many_arguments)] // draw_result_row と同型（描画関数は座標/テーマ引数が集中する）
pub(crate) fn results_list_ui(
    ui: &mut egui::Ui,
    rows: &[SearchResult],
    selected: usize,
    generation_changed: bool,
    do_scroll: bool,
    icons: &HashMap<String, egui::TextureHandle>,
    folder_icon: Option<&egui::TextureHandle>,
    show_icons: bool,
    theme: &RowTheme,
    scrollbar: ScrollbarColors,
    row_height: f32,
    bar_inset: f64,
) -> egui::scroll_area::ScrollAreaOutput<Option<usize>> {
    // **行ピッチを `row_height` ちょうどにする。** ウィンドウ高（`layout::results_window_height`）は
    // `max_results × row_height` で**行間を勘定していない**ため、egui 既定の
    // `item_spacing.y`（3.0）が入ると `(N-1) × 3.0` だけ中身がウィンドウを超え、最終行が切れる
    // （実測: `visible_rows` 8 で 0.38 行・20 で 1.38 行はみ出していた）。
    //
    // **高さの式へ `(N-1) × spacing` を足す形は採らない**——`layout.rs` は egui 非依存の
    // 純粋核であり、egui の style 既定値をあちらへ書き写すと、上流が変えたときに黙って
    // ずれる（あちらからは spacing を読めないので検知もできない）。ここで 0 にすれば
    // 「行ピッチ = `row_height`」が構造的に真になり、式は件数だけの関数のままでいられる。
    //
    // **`ScrollArea` の構築より前に置くこと**——visuals の適用点（`view.rs`）と同型の
    // 順序制約であり、後ろへ動かすと既定の spacing で積まれる。**この位置は
    // `kittest_row_pitch_equals_row_height` が縛る**（後ろへ動かすと落ちる）。
    ui.spacing_mut().item_spacing.y = 0.0;
    // スクロールバーの色と形も同じ順序制約を負う（`ScrollArea` の構築より前・#1578・#1580）。
    // 書き換えは `scope` の内側に閉じる（`styled_scroll_area` の doc）。
    ui.scope(|ui| {
        styled_scroll_area(ui, scrollbar).show(ui, |ui| {
            let mut clicked: Option<usize> = None;
            for (i, result) in rows.iter().enumerate() {
                let sel = i == selected;
                if draw_result_row(
                    ui,
                    result,
                    sel,
                    scroll_directive(sel, do_scroll, generation_changed),
                    generation_changed,
                    crate::egui_shell::icon_for_row(icons, folder_icon, result),
                    show_icons,
                    theme,
                    row_height,
                    bar_inset,
                ) {
                    clicked = Some(i);
                }
            }
            clicked
        })
    })
    .inner
}

/// results のスクロールバーの色と形を `ui` へ適用し、そのスクロールバーで描く縦の
/// `ScrollArea` を返す（#1578・#1580）。
/// **results ウィンドウは他に visuals を書かないので、これが無いとスクロールバーは egui 既定の
/// 暗いテーマの灰色で、ウィンドウの縁に貼り付いて描かれる。**
///
/// - 色: つまみの色は、`spacing.scroll.foreground_color` が真なら `widgets.*.fg_stroke.color`、
///   偽なら `widgets.*.bg_fill` から来る（egui 0.37 `scroll_area.rs`）。既定
///   （`ScrollStyle::floating`・真）に頼らないよう、両方へ同じ値を書く。`widgets` の 3 状態は
///   休止中・ホバー中・つかんでいる間に当たる。トラックは `extreme_bg_color` である
/// - 形: つまみもトラックも `widgets.*.corner_radius` で描かれるので、そこへピルの半径を書く。
///   右の余白は `bar_outer_margin` に書き、上下の余白は `scroll_bar_rect` の y の範囲で取る
///   （egui には縦の余白を渡す口が無い）。
///   どちらも `bar_width` から導く（[`layout::scrollbar_edge_inset`](crate::egui_shell::layout::scrollbar_edge_inset)。
///   規則の表は `layout.rs` の `//!`「角丸の文法」）。floating の休止中は幅が `floating_width`
///   へ縮むが、半径はそのまま渡す——epaint が短辺の半分へ切り詰めるので、細いピルになる
///
/// **呼び出し側は `ui.scope` の内側で呼ぶ**（`results_list_ui`）。`widgets`・`extreme_bg_color`・
/// `spacing.scroll` はほかのウィジェットも読む値なので、書き換えをスクロール領域の外へ漏らさない。
/// 領域の中の行は painter で直接描き、`widgets` を読まない（`draw_result_row`）。
fn styled_scroll_area(ui: &mut egui::Ui, colors: ScrollbarColors) -> egui::ScrollArea {
    use crate::egui_shell::layout::{pill_corner_radius, scrollbar_edge_inset};
    let bar_width = f64::from(ui.spacing().scroll.bar_width);
    let inset = scrollbar_edge_inset(bar_width) as f32;
    let radius = egui::CornerRadius::from(pill_corner_radius(bar_width) as f32);
    ui.spacing_mut().scroll.bar_outer_margin = inset;
    let visuals = ui.visuals_mut();
    for (widget, color) in [
        (&mut visuals.widgets.inactive, colors.handle),
        (&mut visuals.widgets.hovered, colors.handle),
        (&mut visuals.widgets.active, colors.handle_active),
    ] {
        widget.fg_stroke.color = color;
        widget.bg_fill = color;
        widget.corner_radius = radius;
    }
    visuals.extreme_bg_color = colors.track;
    let track = ui
        .available_rect_before_wrap()
        .shrink2(egui::vec2(0.0, inset));
    egui::ScrollArea::vertical().scroll_bar_rect(track)
}

/// アイコン欠落時の fallback（drawn placeholder）。§3.4 は 📁📄 を規定するが softbuffer +
/// 単一 TTF で色 emoji が描けない懸念があるため単色プレースホルダにする（#532）。
fn draw_icon_fallback(
    ui: &egui::Ui,
    rect: egui::Rect,
    result: &SearchResult,
    theme: &RowTheme,
    bar_inset: f64,
) {
    let center = egui::pos2(rect.left() + icon_center_x(bar_inset), rect.center().y);
    let r = egui::Rect::from_center_size(
        center,
        egui::Vec2::splat(crate::egui_shell::layout::ICON_FRAME_SIZE as f32),
    );
    let col = if result.is_folder {
        theme.glyph_folder
    } else {
        theme.glyph_file
    };
    ui.painter()
        .rect_filled(r, fallback_glyph_corner_radius(bar_inset), col);
}

/// 行の左端からアイコン枠の中心までの距離（`layout::icon_frame_center_x`）。アイコンも代わりの
/// 図形もここに置く。
fn icon_center_x(bar_inset: f64) -> f32 {
    crate::egui_shell::layout::icon_frame_center_x(bar_inset) as f32
}

/// アイコンの代わりの図形の角丸（#1580）。図形はアイコン枠いっぱいに描き、枠の左端は面の線
/// （`layout::surface_inset`）にある。入れ子の規則で、外側は行の帯・余白は帯の左端から図形の
/// 左端まで（= 面の余白。既定 7）である（規則の表は `layout.rs` の `//!`「角丸の文法」）。帯が
/// 描かれない行（選択もホバーもない）でも同じ値にする——帯の有無で図形の形を変えない。
fn fallback_glyph_corner_radius(bar_inset: f64) -> f32 {
    use crate::egui_shell::layout::{
        RESULT_ROW_CORNER_RADIUS, nested_corner_radius, surface_inset,
    };
    nested_corner_radius(RESULT_ROW_CORNER_RADIUS, surface_inset(bar_inset)) as f32
}

/// path を avail_px におよそ収める中間省略（`C:\a\...\app.exe`）。`per_char_px` は呼び出し側が
/// 実 galley（`Painter::layout_no_wrap`）から実測した平均文字幅を渡す（固定係数 size*0.55 は
/// Latin 想定で CJK グリフ（~1.0-1.8×）を過小評価し under-truncate する・#532）。
/// release は panic=abort ゆえ、`max_chars < MIN_MIDDLE_KEEP` ガードと空文字境界で範囲外
/// アクセスを避ける（どちらも `truncate_middle_chars` 側が持つ）。
///
/// **px → 文字数の換算だけがここの責務である**（#870）。head/tail 分割の本体は
/// `layout::truncate_middle_chars` にあり、フォルダ現在地の hint（`view.rs`）と共有する
/// ——実装を 2 本並べると片方だけ直る。
pub(crate) fn truncate_middle(s: &str, avail_px: f32, per_char_px: f32) -> String {
    let per = per_char_px.max(1.0);
    let max_chars = (avail_px / per).floor() as usize;
    crate::egui_shell::layout::truncate_middle_chars(s, max_chars)
}

impl snotra_egui_runtime::EguiView for ResultsView {
    fn setup(&mut self, context: &egui::Context) {
        // 日本語フォント: main と同じ config font_family を適用（ctx はウィンドウごとに独立）。
        let font_family = crate::egui_shell::font_stack::font_family_from_config(&self.app_handle);
        crate::egui_shell::font_stack::configure_japanese_font(context, &font_family);
        self.applied_font_family = font_family;
        // 外部 wake 用の ctx 登録はここに無い（#671・main の setup と同じ理由）。
    }

    fn update(&mut self, ui: &mut egui::Ui, frame: &mut snotra_egui_runtime::RuntimeFrame) {
        // テーマ値は 1 フレーム 1 読み（#673）。**早期 return より前**で取る——
        // 背景（clear color）は rows が空でも塗られるからである。
        let visual = crate::egui_shell::read_visual(&self.app_handle, &self.applied_font_family);
        frame.set_clear_color(visual.background);

        // app_handle を clone してから State を取る: `shared` の借用を `self.app_handle`
        // （＝self 全体）ではなくこのローカル変数に結び付け、後段の `self.request_icons_for_results`
        // （&mut self）呼び出しと `shared` の同時生存を両立させる（`self.app_handle` から取ると E0502）。
        let app_handle = self.app_handle.clone();
        let Some(shared) = app_handle.try_state::<ResultsShared>() else {
            return;
        };
        // 受け取りは行を複製しない。
        let snapshot = shared.snapshot.lock().unwrap().clone();
        if snapshot.rows.is_empty() {
            // #632 の不変条件「再表示後に確実に一度 scroll し直す」の実ゲート。本 view が
            // gate の唯一の所有者ゆえここでリセットする（#646）——hide/非表示の
            // たびに戻し、次に見えるフレームで選択行への scroll_to_me を再度発火させる。
            self.last_scrolled_selected = None;
            return; // ウィンドウは main が hide 済みのはず(backstop で何も描かない)
        }
        // font_family hot-reload(view.rs の applied_font_family 比較と同型を複製・
        // ctx はウィンドウごとに独立なため main 側の適用はこのウィンドウに効かない)。
        if let Some(name) = &visual.font_family_changed {
            crate::egui_shell::font_stack::configure_japanese_font(ui.ctx(), name);
            self.applied_font_family = name.clone();
        }
        let theme = &visual.row;
        let metrics = &visual.metrics;
        let show_icons = visual.show_icons;
        // アイコン drain（token 無し・アイコンキーで適用）。到着したら load_texture して map へ。
        // load_texture は egui context 必須ゆえ、ここ（results の update()・自ウィンドウ ctx）でのみ呼ぶ
        // ——worker（spawn_icon_load）は ColorImage を送るだけで load_texture は呼ばない。
        // TextureHandle はウィンドウの Context 従属のため、行描画と同じウィンドウに置く（#646）。
        let icon_ctx = ui.ctx().clone();
        let mut icon_arrived = false;
        self.load_folder_icon(&icon_ctx);
        while let Ok(msg) = self.icon_rx.try_recv() {
            match msg {
                IconMsg::Loaded(path, img) => {
                    self.icon_pending.remove(&path); // in-flight 解除（thread pileup 対策）
                    let handle = icon_ctx.load_texture(&path, img, egui::TextureOptions::LINEAR);
                    self.icon_textures.insert(path, handle);
                    icon_arrived = true;
                }
                IconMsg::GenericFolder(path) => {
                    self.icon_pending.remove(&path);
                    // 用意は、フレーム冒頭の読みとこの通知の間にも済みうる。
                    self.load_folder_icon(&icon_ctx);
                    match &self.folder_icon {
                        Some(tex) => {
                            self.icon_textures.insert(path, tex.clone());
                        }
                        // decode できない絵は何度試しても同じなので、再要求を止める。
                        None => {
                            self.icon_attempts.insert(path, ICON_MAX_ATTEMPTS);
                        }
                    }
                }
                IconMsg::Missing(path, retryable) => {
                    self.icon_pending.remove(&path); // in-flight 解除（thread pileup 対策）
                    // 一過性なら 1 回ぶん加算して次の要求で再試行、恒久なら上限を直接入れて
                    // 打ち切る（#692）。`retain_visible` で可視集合外は自然に忘れる。
                    let entry = self.icon_attempts.entry(path).or_insert(0);
                    *entry = if retryable {
                        entry.saturating_add(1)
                    } else {
                        ICON_MAX_ATTEMPTS
                    };
                }
            }
        }
        if icon_arrived {
            icon_ctx.request_repaint();
        }
        // #632・#646: 結果集合が総入れ替えされた
        // （`SearchState::rows_generation` が進んだ）フレームは、selected の値が変わらなくても scroll gate を
        // 強制リセットする——selected のみの比較では「打鍵で結果が丸ごと変わったが selected は
        // 偶然 0 のまま」を検出できず、選択行への scroll_to_me が発火しないままになるため。
        let generation_changed = snapshot.generation != self.last_generation;
        if generation_changed {
            self.last_scrolled_selected = None;
            self.last_generation = snapshot.generation;
            // 描く前に引いた集合と、抽出完了の wake の迂回は世代ごとに 1 からやり直す（#1666）。
            // **`draw_cached_icons` より前に置く**——後ろへ動かすと、世代交代のフレームで前の世代の
            // 引き済みの集合のまま引き、新しい世代の行を引かない。
            self.icon_cache_probed.clear();
            self.icon_wake_bypass_pending = true;
        }
        // 選択変化時のみ scroll_to_me(#632 のゲートを view 内フィールドで維持)。
        // 世代交代フレームはアニメーションなし（#714・指示の導出は scroll_directive）。
        let do_scroll = self.last_scrolled_selected != Some(snapshot.selected);
        // 行の描画は `results_list_ui`（`AppHandle` 非依存の自由関数）へ出してある——
        // 行ピッチとウィンドウ高の対を kittest が実コードのまま測れるようにするため（同関数の doc）。
        let row_height = metrics.row_height as f32;
        // icons.bin にあるアイコンは、描く前に引いてこのフレームで一緒に描く（#1666）。抽出ゲート
        // （`snapshot.input_idle`）の外である——ゲートが控えるのは worker の抽出（シェルへの問い合わせ）
        // であって、icons.bin からの decode ではない。
        if show_icons {
            self.draw_cached_icons(
                &snapshot.rows,
                snapshot.selected,
                row_height,
                generation_changed,
                ui,
            );
        }
        let list_out = results_list_ui(
            ui,
            &snapshot.rows,
            snapshot.selected,
            generation_changed,
            do_scroll,
            &self.icon_textures,
            self.folder_icon.as_ref(),
            show_icons,
            theme,
            visual.scrollbar,
            row_height,
            metrics.bar_inset,
        );
        let clicked = list_out.inner;
        self.last_list_offset_y = list_out.state.clamped_offset().y;
        if do_scroll {
            self.last_scrolled_selected = Some(snapshot.selected);
        }
        self.mark_drawn(&snapshot, &list_out, row_height, generation_changed);
        // アイコン: 可視集合（このフレームで実際に描画した rows）に頭打ちして drop（メモリ境界・
        // #532）。この一連の処理は update() 冒頭の早期 return（rows 空 = 非表示）を通過した
        // フレーム、すなわち results 可視中にしか走らない（隠れている間は先読みしない）。
        // reindexing 明けの再表示でアイコンが一瞬 placeholder → 追いつく体感になりうるが、
        // クラッシュ・不整合ではなく hidden 中の update 停止（#532）と整合する自然な帰結として
        // 受容する（#646）。
        //
        // **世代交代フレームだけで足りる**（毎フレームやらない）。世代内で 3 つの map/set に
        // 入る path は先読み範囲 ⊆ `snapshot.rows` ゆえ必ず `visible` に含まれ、retain は
        // 構造的に no-op である。刈る必要が生じるのは rows が入れ替わった瞬間だけで、それは
        // `rows_generation` が必ず進む——`search_state.rs` の `rows_generation` の doc が
        // 「`self.results` へ代入・`clear` するメソッドは、必ずここを進める」と定めており、
        // 代入・`clear` の 6 箇所すべてで成立している（逆向きに数え上げて確認済み）。
        // 毎フレームやると、可視集合の構築だけで結果件数ぶんの `String` 確保を
        // 払う（`result_limit` は既定 200・設定次第で 1000）。
        if generation_changed {
            let visible = crate::egui_shell::visible_icon_keys(&snapshot.rows);
            crate::trace::spike::set_current(visible.iter().map(|k| k.to_string()));
            retain_visible(&mut self.icon_textures, &visible);
            self.icon_attempts.retain(|p, _| visible.contains(p));
            // **pending も可視集合で刈る**（#692）。worker が 1 通も送らずに終わる経路
            // （managed state 不在で早期 return）があり、刈らないと path が永久に in-flight
            // 扱いのまま `needs_extraction` を検出されずに通れず、その行のアイコンは戻らない。
            self.icon_pending.retain(|p| visible.contains(p));
        }
        // snapshot.input_idle は連打中は icon worker を積まない perf 最適化のゲートである（#532）。
        // main の search_debounce は ResultsView から参照できないため、live 値を snapshot 経由で
        // 運ぶ（#646）。
        if snapshot.input_idle {
            // **抽出だけを viewport 範囲へ絞る**（描画・テクスチャ保持は全件のまま）。
            // `snapshot.rows` は可視行数ではなく `effective_result_limit`（既定 200）ゆえ、
            // 絞らなければ画面に出る 8 個のために 200 回シェルへ問い合わせる
            // （実測 105ms／settle。内訳と却下した代替は `layout::icon_prefetch_range` の doc）。
            //
            // **範囲は「この描画の結果として次に見えることになる行」である**——`state` の offset は
            // `ScrollArea::end()` が `scroll_to_me` の行き先を適用した**後**の値で（egui 0.37
            // `scroll_area.rs` の `show_viewport_dyn` は content closure の後に `end()` を呼び、
            // その戻り値を `ScrollAreaOutput.state` に載せる）、`inner_rect` は `begin()` が
            // 決めた矩形である。両者は厳密には別の時点の値だが、**この混成は利点である**：
            // 世代交代フレーム（`RowScroll::Instant`）で「飛び先の行」を同じフレームのうちに
            // 先読みでき、追加の repaint を待たない。
            //
            // **`ScrollArea::show_viewport` へ移してはならない**——あれが渡す `Rect` は
            // `begin()` 由来ゆえ `scroll_to_me` 適用前で、飛び先ではなく元の位置を先読みする。
            //
            // **`clamped_offset` を読む**——0.37 で入った端の跳ね返り（rubber-band）の間、
            // `unclamped_offset` は有効範囲の外へ出る。先読みするのは実在する行だけでよい。
            let range = crate::egui_shell::layout::icon_prefetch_range(
                list_out.state.clamped_offset().y,
                list_out.inner_rect.height(),
                row_height,
                snapshot.rows.len(),
            );
            // 計測用。見えている行の結果がすべて返るまで、その外を積まない。返った結果を受け取る
            // フレームはここまで来るので、残りを積むための描き直しは要らない。
            let range = if crate::trace::spike::visible_first() {
                let visible = crate::egui_shell::layout::icon_visible_range(
                    list_out.state.clamped_offset().y,
                    list_out.inner_rect.height(),
                    row_height,
                    snapshot.rows.len(),
                );
                self.request_icons_for_results(
                    &snapshot.rows[visible.clone()],
                    show_icons,
                    &icon_ctx,
                );
                let waiting = snapshot.rows[visible.clone()]
                    .iter()
                    .filter_map(SearchResult::icon_key)
                    .any(|key| self.icon_pending.contains(key));
                if waiting { visible } else { range }
            } else {
                range
            };
            self.request_icons_for_results(&snapshot.rows[range], show_icons, &icon_ctx);
        }
        // クリック逆流(#646): 共有スロットへ積み、main を起こして起動処理させる。
        // ToastAction と同じ遅延 dispatch 型——起動ロジックは main の一箇所に保つ。
        if let Some(i) = clicked {
            // 世代は**このフレームで実際に描いた** snapshot のものを添える（#699）。
            // main が同フレームで行を差し替えていれば、消費側が照合で破棄する。
            shared.push_clicked(snapshot.generation, i);
            crate::egui_shell::wake_main(&self.app_handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::results_list_ui;
    use super::truncate_middle;
    use super::{ClickTake, ResultsShared};
    use super::{RowScroll, row_hover_target, scroll_directive};
    use crate::egui_shell::layout::results_window_height;
    use crate::egui_shell::{RowTheme, ScrollbarColors};
    use snotra_core::ui_types::{IconSource, SearchResult};
    use std::collections::HashMap;

    // ---- 行ピッチとウィンドウ高の対（kittest・実コードをヘッドレスで走らせる）----------------
    //
    // **ここが `layout.rs` の式と実際の描画を結ぶ唯一の点である。** あちらのユニットテストは
    // 「式が式であること」しか測れない（行間の余白は egui 側にあって見えない）。「設定した件数が
    // ウィンドウに収まらない」欠陥は、どちらの検査からも見えないこの隙間に居た（#945）。

    fn theme_for_test(row_font: f32) -> RowTheme {
        RowTheme {
            name_color: egui::Color32::WHITE,
            path_color: egui::Color32::GRAY,
            selection: egui::Color32::DARK_BLUE,
            hover: egui::Color32::DARK_GRAY,
            glyph_folder: egui::Color32::WHITE,
            glyph_file: egui::Color32::GRAY,
            name_size: row_font,
            path_size: row_font * 0.78,
            status_size: row_font,
            button_size: row_font,
        }
    }

    /// 検査用のスクロールバーの色。**3 色とも egui のどの既定色とも違う非既定色にする**——
    /// 既定色と偶然一致すると、適用が抜けても検査が通る。
    const TEST_SCROLLBAR: ScrollbarColors = ScrollbarColors {
        handle: egui::Color32::from_rgb(0xC0, 0x40, 0x80),
        handle_active: egui::Color32::from_rgb(0x40, 0xC0, 0x80),
        track: egui::Color32::from_rgb(0x20, 0x60, 0xA0),
    };

    /// 検査用の `bar_inset`（既定の `bar_padding` 28 の 1/4。`Metrics::from_config` の値と同じ）。
    const TEST_BAR_INSET: f64 = 7.0;

    fn rows_for_test(n: usize) -> Vec<SearchResult> {
        (0..n)
            .map(|i| SearchResult {
                name: format!("item {i}"),
                path: format!("C:\\test\\item{i}.exe"),
                is_folder: false,
                is_error: false,
                icon: IconSource::FromPath,
            })
            .collect()
    }

    /// 描いた行の総高（`ScrollAreaOutput.content_size.y`）を返す。**`row_height` を変えて
    /// 呼べる**ことが対照実験の足場になる。
    ///
    /// 測定値を `Harness` の state に持たせるのは借用のためである——ローカル変数をクロージャへ
    /// 貸すと、`harness` の drop まで借用が続いて読み出せない。
    fn measure_content_height(rows: &[SearchResult], row_height: f32) -> f32 {
        let icons: HashMap<String, egui::TextureHandle> = HashMap::new();
        let theme = theme_for_test(12.0);
        let rows = rows.to_vec();
        let mut harness = egui_kittest::Harness::builder()
            // ウィンドウの実寸に近い幅と、行が全部収まる高さ。**高さは content_size に影響しない**
            // （`content_ui.min_size()` は viewport にクランプされない）が、狭いと
            // `scroll_to_me` が働いて測定が読みにくくなる。
            .with_size(egui::vec2(600.0, 2000.0))
            .build_ui_state(
                move |ui, measured: &mut f32| {
                    let out = results_list_ui(
                        ui,
                        &rows,
                        0,
                        false,
                        false,
                        &icons,
                        None,
                        true,
                        &theme,
                        TEST_SCROLLBAR,
                        row_height,
                        TEST_BAR_INSET,
                    );
                    *measured = out.content_size.y;
                },
                0.0_f32,
            );
        harness.run();
        *harness.state()
    }

    /// 行描画の **per-row コスト**計測（`/simplify` の Efficiency 指摘の検証）。
    /// `cargo test -p snotra --release kittest_row_draw_cost_probe -- --ignored --nocapture`
    ///
    /// 測りたいのは「画面外の行に毎フレーム払っているコスト」なので、**ウィンドウは実寸**
    /// （可視 8 行相当）にする——`measure_content_height` の 2000px ウィンドウでは clip rect が
    /// 全行を含み、画面外という状態自体が作れない。`step()`（1 フレーム固定）で測るのは
    /// `run()` が安定するまでの可変フレーム数を割り算に持ち込まないため。
    ///
    /// **撤去条件**: 結果の行を仮想化しない方針（全行を描いて clip に任せる）を変える変更と同じ PR で消すか、
    /// 測り方を直す。`PERFORMANCE.md` が行描画の額を比べる基準として指名している。
    #[test]
    #[ignore = "計測プローブ（release 実行専用）"]
    fn kittest_row_draw_cost_probe() {
        use std::time::Instant;

        let row_height = 34.0_f32;
        let measure = |n: usize| -> u128 {
            let icons: HashMap<String, egui::TextureHandle> = HashMap::new();
            let theme = theme_for_test(12.0);
            let rows = rows_for_test(n);
            let mut harness = egui_kittest::Harness::builder()
                .with_size(egui::vec2(600.0, row_height * 8.0))
                .build_ui(move |ui| {
                    let _ = results_list_ui(
                        ui,
                        &rows,
                        0,
                        false,
                        false,
                        &icons,
                        None,
                        true,
                        &theme,
                        TEST_SCROLLBAR,
                        row_height,
                        TEST_BAR_INSET,
                    );
                });
            // galley キャッシュとフォントアトラスをウォームアップする（cold 初回を混ぜない）。
            for _ in 0..5 {
                harness.step();
            }
            const N: u32 = 50;
            let t = Instant::now();
            for _ in 0..N {
                harness.step();
            }
            t.elapsed().as_micros() / u128::from(N)
        };

        for n in [8_usize, 200, 1000] {
            println!(
                "[rows={n:>4}] 1 フレーム {}us（frame budget=16700us）",
                measure(n)
            );
        }
    }

    /// results が毎フレーム snapshot を受け取る `clone` は、行を複製しない。
    ///
    /// 回帰テスト: 行を `Vec` で持っていた頃は、受け取りのたびに行数ぶんの `String` を
    /// 複製していた。型を戻すと 2 つの snapshot が別々のバッファを指し、これが落ちる。
    /// **検索結果も描画も変わらない退行なので、挙動テストでは検出されない。** 見るのは型だけで、
    /// 受け取り側で行を写し直す形（`to_vec` 等）はこの検査の対象外である。
    #[test]
    fn snapshot_clone_shares_rows_instead_of_copying_them() {
        let snapshot = super::RowsSnapshot {
            rows: rows_for_test(200).into(),
            ..Default::default()
        };
        let taken = snapshot.clone();
        assert!(
            std::ptr::eq(snapshot.rows.as_ptr(), taken.rows.as_ptr()),
            "snapshot の clone が行を複製している（受け取りのたびに 200 行ぶんの String を確保する）"
        );
    }

    /// 選択だけが変わったフレームの発行は、行を作り直さず所有者の `Arc` を共有する（#1279）。
    ///
    /// 回帰テスト: 発行が `&[SearchResult]` から `Arc` を作っていた頃は、↑↓ のたびに行数ぶんの
    /// `String` を複製していた。挙動は変わらない退行なので、見るのはポインタだけである。
    #[test]
    fn publish_shares_rows_when_only_selection_changes() {
        let shared = super::ResultsShared::default();
        let rows: std::sync::Arc<[SearchResult]> = rows_for_test(200).into();
        assert!(shared.publish(&rows, 0, 1, true));
        assert!(shared.publish(&rows, 1, 1, true), "選択の移動は発行する");
        let published = shared.snapshot.lock().unwrap().rows.clone();
        assert!(
            std::sync::Arc::ptr_eq(&published, &rows),
            "発行が行を複製している（↑↓ のたびに 200 行ぶんの String を確保する）"
        );
    }

    /// 無変化なら発行しない（wake しない）。**中身が同じ別の `Arc` でも発行しない**——行の比較が
    /// ポインタの一致だけに縮むと、ここが落ちる。
    #[test]
    fn publish_skips_when_nothing_changed() {
        let shared = super::ResultsShared::default();
        let rows: std::sync::Arc<[SearchResult]> = rows_for_test(8).into();
        assert!(shared.publish(&rows, 2, 5, false));
        assert!(!shared.publish(&rows, 2, 5, false));
        let same_content: std::sync::Arc<[SearchResult]> = rows_for_test(8).into();
        assert!(!shared.publish(&same_content, 2, 5, false));
    }

    /// 表示ゲートが閉じたフレームは、世代を進めずに空の行を発行する（`view.rs` の
    /// `plain_hidden`）。行の比較を世代で置き換えると、ここが落ちる。
    #[test]
    fn publish_hides_rows_without_generation_change() {
        let shared = super::ResultsShared::default();
        let rows: std::sync::Arc<[SearchResult]> = rows_for_test(8).into();
        assert!(shared.publish(&rows, 0, 3, true));
        assert!(shared.publish(&std::sync::Arc::default(), 0, 3, true));
        assert!(shared.snapshot.lock().unwrap().rows.is_empty());
    }

    /// 結果行の 2 行（表示名・パス）が、行の矩形（選択の帯・ホバーの帯と同じ矩形）の中に収まる。
    /// はみ出すと、パスの `p` のようなディセンダーが帯の下端を突き抜けて見える（実機で報告された）。
    ///
    /// 行の高さ（`Metrics::row_height`）は文字の**公称サイズ**で積むが、egui が置く 1 行（galley）は
    /// 行送りを含んで公称サイズより高い。測るのは galley の外形であって字形のインクではないので、
    /// 収まっていればインクも収まる。設定 UI の `font_size` の全域（8..=48）を回す。
    #[test]
    fn kittest_row_text_stays_inside_the_row() {
        use crate::egui_shell::layout::Metrics;
        for f in 8_u32..=48 {
            let row_h = Metrics::from_config(f, 6, 28).row_height as f32;
            let theme = theme_for_test(f as f32);
            let theme = RowTheme {
                path_size: crate::egui_shell::layout::path_size(f) as f32,
                ..theme
            };
            let rows = rows_for_test(1);
            let icons: HashMap<String, egui::TextureHandle> = HashMap::new();
            let ctx = egui::Context::default();
            // 製品と同じフォントの組で測る——行送りはフォントで違い、egui 既定のフォントは
            // 既定の Segoe UI より行送りが小さいので、既定のままでは font 24 未満の超過が見えない（実測）。
            crate::egui_shell::font_stack::configure_japanese_font(
                &ctx,
                &snotra_core::config::VisualConfig::default().font_family,
            );
            let mut row_top = None;
            let mut out = None;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 400.0),
                    )),
                    ..Default::default()
                };
                let mut frame = ctx.run_ui(input, |ui| {
                    row_top = Some(ui.cursor().top());
                    let _ = results_list_ui(
                        ui,
                        &rows,
                        0,
                        false,
                        false,
                        &icons,
                        None,
                        false,
                        &theme,
                        TEST_SCROLLBAR,
                        row_h,
                        TEST_BAR_INSET,
                    );
                });
                frame.textures_delta.clear();
                out = Some(frame);
            }
            let top = row_top.expect("1 フレーム以上走らせた");
            let bottom = top + row_h;
            let texts: Vec<egui::Rect> = out
                .expect("1 フレーム以上走らせた")
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.visual_bounding_rect()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                texts.len(),
                2,
                "font={f}: 表示名とパスの 2 つを描いていない"
            );
            for r in texts {
                assert!(
                    r.top() >= top - 0.01 && r.bottom() <= bottom + 0.01,
                    "font={f}: 文字 {r:?} が行の矩形 {top}..{bottom} からはみ出している"
                );
            }
        }
    }

    /// **行ピッチが `row_height`（を egui の UI 丸めに通した値）ちょうどである**
    /// ——`item_spacing.y = 0.0` の代入が消えるか、`ScrollArea::show` の後ろへ動くと落ちる
    /// （どちらも今日は他のどの検査にも掛からない）。
    ///
    /// **`round_ui()` を噛ませるのは egui の実挙動だからである。** egui は UI 座標を
    /// `GUI_ROUNDING`（1/32）の倍数へ丸めるため、`row_height = 34.92` の行は実際には
    /// 34.90625 で積まれる。丸めを無視して素の値と比べると、**行間の余白が 0 でも落ちる**
    /// 検査になり、何を縛っているのか読めなくなる（実測して気づいた）。
    ///
    /// 総高を行数で割る形にするのは、1 行だけでは行間が現れないためである。
    #[test]
    fn kittest_row_pitch_equals_row_height() {
        use egui::emath::GuiRounding as _;
        let row_height = 34.92_f32;
        let expected = row_height.round_ui(); // egui が実際に積む 1 行分
        for n in [2_usize, 8, 20] {
            let total = measure_content_height(&rows_for_test(n), row_height);
            let pitch = total / n as f32;
            assert!(
                (pitch - expected).abs() < 1e-4,
                "n={n}: 行ピッチ {pitch} が {expected}（row_height {row_height} の UI 丸め）と\
                 一致しない。総高 {total}・1 行あたり {} の超過は行間に余白が入っている徴候",
                pitch - expected
            );
        }
    }

    /// スクロールバーの上でポインタが居る場所。つまみの色は、この 3 つで `widgets` の別の状態から来る。
    #[derive(Clone, Copy, Debug)]
    enum Pointer {
        /// つまみの外（トラックの上）→ `widgets.inactive`
        OffHandle,
        /// つまみの上 → `widgets.hovered`
        OnHandle,
        /// つまみを押している → `widgets.active`
        Pressing,
    }

    /// 行がウィンドウに収まらないリストを描き、ポインタをスクロールバーの上に置いたフレームの
    /// 矩形（塗り・位置・角丸）を集める。`scroll` を渡すとスクロールバーの様式を差し替える（`None` は egui 既定）。
    ///
    /// **ポインタを置くのは、置かないとスクロールバーが描かれないからである**——既定の
    /// `ScrollStyle::floating` は休止中の不透明度が 0 で、つまみもトラックも透明な色になる。
    ///
    /// 選択行は 0 でスクロールしていないので、つまみはトラックの上端にある（40 行 × 34px を
    /// 高さ 200px で見せると、つまみの長さはおよそ 29px）。
    fn scrollbar_shapes(
        scroll: Option<egui::style::ScrollStyle>,
        at: Pointer,
    ) -> (Vec<egui::epaint::RectShape>, egui::style::ScrollStyle) {
        let ctx = egui::Context::default();
        let rows = rows_for_test(40);
        let size = egui::vec2(600.0, 200.0);
        let y = match at {
            Pointer::OffHandle => 150.0,
            Pointer::OnHandle | Pointer::Pressing => 8.0,
        };
        // バーの幅の中央に置く。バーは縁から離れて浮くので（`styled_scroll_area`）、
        // 縁からの距離は様式の幅から導く。
        let bar_width = scroll.unwrap_or_default().bar_width;
        let inset = crate::egui_shell::layout::scrollbar_edge_inset(f64::from(bar_width)) as f32;
        let pointer = egui::pos2(size.x - inset - bar_width / 2.0, y);
        let mut out = None;
        // ホバーの判定は前のフレームの応答から決まり、不透明度も数フレームかけて上がる。
        // 押すのは途中の 1 フレームで、以後は押したまま（離さない）。
        for frame_no in 0..30 {
            let mut events = vec![egui::Event::PointerMoved(pointer)];
            if matches!(at, Pointer::Pressing) && frame_no == 20 {
                events.push(egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            out = Some(list_frame_rects(&ctx, events, &rows, false, scroll));
        }
        out.expect("1 フレーム以上走らせた")
    }

    /// 600×200 の領域に `rows` のリストを 1 フレーム描き、塗りの矩形と、そのフレームで使った
    /// スクロールバーの様式を返す。`scroll` を渡すと様式を差し替える（`None` は egui 既定）。
    fn list_frame_rects(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        rows: &[SearchResult],
        show_icons: bool,
        scroll: Option<egui::style::ScrollStyle>,
    ) -> (Vec<egui::epaint::RectShape>, egui::style::ScrollStyle) {
        let (shapes, used) = list_frame_shapes(
            ctx,
            events,
            rows,
            show_icons,
            scroll,
            &HashMap::new(),
            TEST_BAR_INSET,
        );
        let rects = shapes
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect();
        (rects, used)
    }

    /// [`list_frame_rects`] の一般形: アイコンのテクスチャと `bar_inset` を渡し、1 フレームの図形を
    /// すべて返す（`Shape::Vec` は平らにする）。
    fn list_frame_shapes(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        rows: &[SearchResult],
        show_icons: bool,
        scroll: Option<egui::style::ScrollStyle>,
        icons: &HashMap<String, egui::TextureHandle>,
        bar_inset: f64,
    ) -> (Vec<egui::Shape>, egui::style::ScrollStyle) {
        fn flatten(shape: egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(v) => v.into_iter().for_each(|s| flatten(s, out)),
                s => out.push(s),
            }
        }
        let theme = theme_for_test(12.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 200.0),
            )),
            events,
            ..Default::default()
        };
        let mut used = None;
        let mut frame = ctx.run_ui(input, |ui| {
            // 様式は製品と同じく `ui` へ書く（`global_style_mut` は同じ pass に届かない・#751）。
            if let Some(scroll) = scroll {
                ui.spacing_mut().scroll = scroll;
            }
            used = Some(ui.spacing().scroll);
            let _ = results_list_ui(
                ui,
                rows,
                0,
                false,
                false,
                icons,
                None,
                show_icons,
                &theme,
                TEST_SCROLLBAR,
                34.0,
                bar_inset,
            );
        });
        // 描画しないので、フォントアトラスの差分は捨てる（捨てずに drop すると epaint が panic する）。
        frame.textures_delta.clear();
        let mut shapes = Vec::new();
        for c in frame.shapes {
            flatten(c.shape, &mut shapes);
        }
        (shapes, used.expect("1 フレーム走らせた"))
    }

    /// #1578: results のスクロールバーのつまみとトラックは、テーマから渡した色で描く（egui 既定の暗い
    /// テーマの灰色に委ねない）。ポインタを載せた状態の不透明度は egui の様式から読む。
    ///
    /// つまみの色の出所は様式で分かれる（`styled_scroll_area` の doc）ので、既定の
    /// `floating`（`fg_stroke`）と `solid`（`bg_fill`）の両方で見る。`widgets` の 3 状態
    /// （つまみの外・つまみの上・押している）を 1 つずつ通す——1 状態だけでは、残りの状態の
    /// 書き換えが抜けても通る。
    #[test]
    fn scrollbar_is_painted_with_theme_colors() {
        for (name, scroll) in [
            ("floating（既定）", None),
            ("solid", Some(egui::style::ScrollStyle::solid())),
        ] {
            for at in [Pointer::OffHandle, Pointer::OnHandle, Pointer::Pressing] {
                let (shapes, style) = scrollbar_shapes(scroll, at);
                let fills: Vec<egui::Color32> = shapes.iter().map(|r| r.fill).collect();
                let (handle_opacity, track_opacity) = if style.floating {
                    (
                        style.interact_handle_opacity,
                        style.interact_background_opacity,
                    )
                } else {
                    (1.0, 1.0)
                };
                let expected_handle = match at {
                    Pointer::Pressing => TEST_SCROLLBAR.handle_active,
                    Pointer::OffHandle | Pointer::OnHandle => TEST_SCROLLBAR.handle,
                };
                let handle = expected_handle.gamma_multiply(handle_opacity);
                let track = TEST_SCROLLBAR.track.gamma_multiply(track_opacity);
                assert!(
                    fills.contains(&handle),
                    "{name} {at:?}: つまみがテーマの色 {handle:?} で描かれていない（塗り: {fills:?}）"
                );
                assert!(
                    fills.contains(&track),
                    "{name} {at:?}: トラックがテーマの色 {track:?} で描かれていない（塗り: {fills:?}）"
                );
            }
        }
    }

    /// #1580: スクロールバーは右・上・下の縁から `scrollbar_edge_inset` だけ離れて浮き、つまみと
    /// トラックはピル（半径 = 幅の半分）で描く。幅いっぱいのとき、スクロールしていないつまみの
    /// 上端の半円は、ウィンドウの角と同じ中心（右上から角の半径だけ内側）を持つ。
    ///
    /// 領域はウィンドウ全体（600×200）なので、領域の端がウィンドウの縁である。2 つの様式で
    /// 幅が違う（floating 10・solid 6）ので、余白と半径は様式の幅から導いて比べる。
    #[test]
    fn scrollbar_floats_off_the_edges_as_a_concentric_pill() {
        use crate::egui_shell::layout::{
            WINDOW_CORNER_RADIUS, pill_corner_radius, scrollbar_edge_inset,
        };
        let (right, bottom) = (600.0_f32, 200.0_f32);
        for (name, scroll) in [
            ("floating（既定）", None),
            ("solid", Some(egui::style::ScrollStyle::solid())),
        ] {
            let (shapes, style) = scrollbar_shapes(scroll, Pointer::OnHandle);
            let w = style.bar_width;
            let inset = scrollbar_edge_inset(f64::from(w)) as f32;
            let radius = pill_corner_radius(f64::from(w)) as f32;
            let pick = |base: egui::Color32, opacity: f32| {
                let color = base.gamma_multiply(if style.floating { opacity } else { 1.0 });
                shapes
                    .iter()
                    .find(|r| r.fill == color)
                    .unwrap_or_else(|| panic!("{name}: 色 {color:?} の矩形が無い"))
                    .clone()
            };
            let track = pick(TEST_SCROLLBAR.track, style.interact_background_opacity);
            let handle = pick(TEST_SCROLLBAR.handle, style.interact_handle_opacity);
            for (part, r) in [("トラック", &track), ("つまみ", &handle)] {
                assert_eq!(r.rect.right(), right - inset, "{name} {part}: 右の余白");
                assert_eq!(r.rect.width(), w, "{name} {part}: 幅いっぱいでない");
                assert_eq!(
                    r.corner_radius,
                    egui::CornerRadius::from(radius),
                    "{name} {part}: ピルでない"
                );
            }
            assert_eq!(track.rect.top(), inset, "{name}: トラックの上の余白");
            assert_eq!(
                track.rect.bottom(),
                bottom - inset,
                "{name}: トラックの下の余白"
            );
            assert_eq!(
                handle.rect.top(),
                inset,
                "{name}: つまみがトラックの上端に無い"
            );
            let cap_center = egui::pos2(handle.rect.right() - radius, handle.rect.top() + radius);
            let corner_center = egui::pos2(
                right - WINDOW_CORNER_RADIUS as f32,
                WINDOW_CORNER_RADIUS as f32,
            );
            assert_eq!(cap_center, corner_center, "{name}: 半円が角と同心でない");
        }
    }

    /// #1580: アイコンの代わりの図形は、行の帯の中へ入れ子に置く角丸（既定の余白 7 で下限の 4）で
    /// 描く。帯の無い行（選択していない行）でも同じ角である。
    #[test]
    fn fallback_glyph_corner_is_nested_in_the_row_band() {
        let theme = theme_for_test(12.0);
        let rows = rows_for_test(3);
        let (rects, _) = list_frame_rects(&egui::Context::default(), Vec::new(), &rows, true, None);
        let glyphs: Vec<egui::CornerRadius> = rects
            .iter()
            .filter(|r| {
                r.fill == theme.glyph_file
                    && r.rect.size()
                        == egui::Vec2::splat(crate::egui_shell::layout::ICON_FRAME_SIZE as f32)
            })
            .map(|r| r.corner_radius)
            .collect();
        assert_eq!(glyphs.len(), rows.len(), "図形が行ごとに描かれていない");
        for r in glyphs {
            assert_eq!(
                r,
                egui::CornerRadius::same(4),
                "図形の角が入れ子の規則の値でない"
            );
        }
    }

    /// 1 フレームの図形から、文字（`Shape::Text`）の左端・代わりの図形の矩形・画像（テクスチャを
    /// 貼った `Shape::Mesh`）の矩形を集める。
    fn row_columns(
        shapes: &[egui::Shape],
        theme: &RowTheme,
    ) -> (Vec<f32>, Vec<egui::Rect>, Vec<egui::Rect>) {
        let mut text_left = Vec::new();
        let mut glyphs = Vec::new();
        let mut images = Vec::new();
        for s in shapes {
            match s {
                egui::Shape::Text(t) => text_left.push(t.pos.x),
                egui::Shape::Rect(r) if r.fill == theme.glyph_file => glyphs.push(r.rect),
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    images.push(m.calc_bounds());
                }
                _ => {}
            }
        }
        (text_left, glyphs, images)
    }

    /// #1582: results の文字の左端は、アイコンなしで main の文字の列（既定 11）、アイコンありで
    /// アイコン枠の右端 + 面の余白（既定 28）にある。代わりの図形はアイコン枠いっぱい（既定 7〜21）で、
    /// 枠の左端は面の線である。`bar_inset` が小数（2.5）でも、入力欄の `Frame` と同じ丸め（3）で
    /// 面の線に置く。
    #[test]
    fn row_text_and_icon_frame_sit_on_the_vertical_lines() {
        let theme = theme_for_test(12.0);
        let rows = rows_for_test(3);
        let none = HashMap::new();
        // (bar_inset, 図形の左端, アイコンありの文字, アイコンなしの文字)
        for (inset, glyph_left, icon_text, plain_text) in
            [(7.0, 7.0, 28.0, 11.0), (2.5, 3.0, 20.0, 7.0)]
        {
            let ctx = egui::Context::default();
            let (shapes, _) = list_frame_shapes(&ctx, Vec::new(), &rows, true, None, &none, inset);
            let (text_left, glyphs, _) = row_columns(&shapes, &theme);
            assert_eq!(glyphs.len(), rows.len(), "bar_inset {inset}: 図形の数");
            for g in &glyphs {
                assert_eq!(g.left(), glyph_left, "bar_inset {inset}: 図形の左端");
                assert_eq!(g.width(), 14.0, "bar_inset {inset}: 図形の幅");
            }
            assert!(!text_left.is_empty());
            for x in &text_left {
                assert_eq!(*x, icon_text, "bar_inset {inset}: アイコンありの文字の左端");
            }
            let (shapes, _) = list_frame_shapes(&ctx, Vec::new(), &rows, false, None, &none, inset);
            let (text_left, glyphs, _) = row_columns(&shapes, &theme);
            assert!(glyphs.is_empty(), "アイコンなしで図形を描いた");
            assert!(!text_left.is_empty());
            for x in &text_left {
                assert_eq!(
                    *x, plain_text,
                    "bar_inset {inset}: アイコンなしの文字の左端"
                );
            }
        }
    }

    /// #1582: results の文字の右の限界は、右の縁から文字の線（左と対称。既定 11）である。名前の行は
    /// 末尾省略の幅（`wrap.max_width`）で右の限界を持つので、`左端 + 幅` が限界に一致することで測る
    /// （パスの行は `layout_no_wrap` で描くので幅が無限大になり、ここでは除く）。
    #[test]
    fn row_text_right_limit_mirrors_the_text_column() {
        let rows = rows_for_test(3);
        let none = HashMap::new();
        let right_limit = 600.0 - crate::egui_shell::layout::text_column(TEST_BAR_INSET) as f32;
        for show_icons in [true, false] {
            let ctx = egui::Context::default();
            let (shapes, _) = list_frame_shapes(
                &ctx,
                Vec::new(),
                &rows,
                show_icons,
                None,
                &none,
                TEST_BAR_INSET,
            );
            let limits: Vec<f32> = shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.job.wrap.max_width.is_finite() => {
                        Some(t.pos.x + t.galley.job.wrap.max_width)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                limits.len(),
                rows.len(),
                "show_icons {show_icons}: 名前の行の数"
            );
            for x in limits {
                assert_eq!(x, right_limit, "show_icons {show_icons}: 文字の右の限界");
            }
        }
    }

    /// #1582: 実アイコン（テクスチャ）は、アイコン枠の中心にテクスチャの一辺（16）のまま描く。
    /// 既定では x 6〜22 で、#1582 より前と同じ位置である（枠より 1px ずつはみ出す）。既存の
    /// kittest は `icons` を空で渡し、この分岐を描かない。
    #[test]
    fn real_icon_is_centered_on_the_icon_frame() {
        let theme = theme_for_test(12.0);
        let rows = rows_for_test(3);
        let ctx = egui::Context::default();
        let tex = ctx.load_texture(
            "test-icon",
            egui::ColorImage::filled([16, 16], egui::Color32::WHITE),
            egui::TextureOptions::default(),
        );
        let icons: HashMap<String, egui::TextureHandle> =
            rows.iter().map(|r| (r.path.clone(), tex.clone())).collect();
        let (shapes, _) =
            list_frame_shapes(&ctx, Vec::new(), &rows, true, None, &icons, TEST_BAR_INSET);
        let (text_left, glyphs, images) = row_columns(&shapes, &theme);
        assert!(
            glyphs.is_empty(),
            "テクスチャがあるのに代わりの図形を描いた"
        );
        assert_eq!(images.len(), rows.len(), "アイコンが行ごとに描かれていない");
        for r in images {
            assert_eq!((r.left(), r.right()), (6.0, 22.0), "アイコンの x の範囲");
        }
        for x in text_left {
            assert_eq!(x, 28.0, "アイコンありの文字の左端");
        }
    }

    /// **`layout::results_window_height` が返す高さと、egui が実際に積む高さが厳密に一致する。**
    /// 式（`layout.rs`）と描画（egui）を直に突き合わせる——一方だけを変えれば落ちる。
    ///
    /// **`row_height` を設定 UI の全域（`font_size` 8..=48）で回す。1 つの値に固定しない**——
    /// 34.92 は丸めが**下**へ向かう側の値で、上へ向かう 13/41 の font_size（12・26〜37）を
    /// 見逃す（#945）。
    ///
    /// **等式で測れるのは `results_window_height` が丸めてから掛けるからである**（#945）。
    #[test]
    fn kittest_rows_exactly_fill_the_window_height() {
        use crate::egui_shell::layout::Metrics;
        for f in 8_u32..=48 {
            let row_height = Metrics::from_config(f, 6, 28).row_height;
            for n in [1_u32, 8, 20, 50] {
                let drawn = measure_content_height(&rows_for_test(n as usize), row_height as f32);
                let window = results_window_height(n, row_height) as f32;
                assert!(
                    (window - drawn).abs() < 1e-3,
                    "font={f} n={n}: ウィンドウ {window} と描画 {drawn} が一致しない（差 {}）。\
                     正なら {} 行目の頭が覗き、負なら最終行が切れる",
                    window - drawn,
                    n + 1
                );
            }
        }
    }

    /// **検出器が発火することの検算**（フォールトインジェクション・`.claude/rules/safety-nets.md`）。
    ///
    /// 上の 2 検査が縛れているかは、**縛りが破れた入力で実際に落ちること**でしか確かめられない。
    /// 実コードを変異させる代わりに、同じ `Harness` へ**行間の余白が入ったのと同じ総高**を
    /// 作る——`row_height` に spacing 相当（3.0）を足して描けば、行が 1 本ずつ高くなる。
    /// これは `item_spacing.y` が戻ったときに起きることと総高において等価である。
    ///
    /// **ずれの大きさまで見る**——「一致しない」だけでは、1/32 の丸め誤差で落ちても同じ
    /// 判定になり、検出器の分解能が確かめられない。
    #[test]
    fn kittest_detector_fires_when_rows_are_taller_than_the_formula_assumes() {
        use egui::emath::GuiRounding as _;
        let row_height = 34.92_f32;
        let n = 8_u32;
        let drawn = measure_content_height(&rows_for_test(n as usize), row_height + 3.0);
        let window = results_window_height(n, f64::from(row_height)) as f32;
        let overflow = drawn - window;
        assert!(
            overflow > 0.0,
            "行が高くなったのにウィンドウへ収まった＝上の 2 検査は何も縛っていない\
             （描画 {drawn} / ウィンドウ {window}）"
        );
        // 超過は「1 行あたり 3.0 が N 行」の規模になる。**両辺とも丸めを通る**——
        // `results_window_height` も掛ける前に `round_ui` するので、差は
        // 丸め済みどうしの引き算で表せる（#945）。
        let expected = ((row_height + 3.0).round_ui() - row_height.round_ui()) * n as f32;
        assert!(
            (overflow - expected).abs() < 1e-3,
            "超過 {overflow} が行間相当 {expected} と規模で合わない"
        );
    }

    /// #724: ホバー開始と終了は同じ述語の true / false で対称に駆動する。選択はポインタと
    /// 直交するため target を変えず、描画側で選択色を優先する。起動不能なエラー行だけを除く。
    #[test]
    fn row_hover_target_tracks_pointer_and_excludes_error_rows() {
        assert!(row_hover_target(true, false));
        assert!(!row_hover_target(false, false));
        assert!(!row_hover_target(true, true));
    }

    #[test]
    fn scroll_directive_maps_gate_and_generation() {
        // 非選択・gate 閉はスクロールしない（選択行以外が寄せを撃つと毎行スクロールになる）。
        assert_eq!(scroll_directive(false, true, true), RowScroll::None);
        assert_eq!(scroll_directive(true, false, false), RowScroll::None);
        // 世代不変の選択移動（↑↓）はアニメーション維持（#714 issue 要件）。
        assert_eq!(scroll_directive(true, true, false), RowScroll::Animated);
        // 世代交代（結果集合の総入れ替え）は瞬時——前のリストの位置を持ち越さない（#714）。
        assert_eq!(scroll_directive(true, true, true), RowScroll::Instant);
    }

    // ---- クリック逆流の世代照合（#699）----
    //
    // 実機の競合ウィンドウ（results がクリックを積んでから main が消費するまでに行が総入れ替え
    // される）は**手で再現できない**。純粋核をここで固定するのが唯一の担保である。

    #[test]
    fn clicked_survives_matching_generation() {
        let shared = ResultsShared::default();
        shared.push_clicked(7, 2);
        assert!(matches!(shared.take_clicked_for(7), ClickTake::Current(2)));
    }

    /// 世代が食い違えば破棄する。**かつスロットが空く**——残すと次フレーム以降に
    /// 同じ stale クリックが再評価される。
    #[test]
    fn clicked_is_discarded_on_generation_mismatch() {
        let shared = ResultsShared::default();
        shared.push_clicked(7, 2);
        assert!(matches!(
            shared.take_clicked_for(8),
            ClickTake::Stale { stamped: 7 }
        ));
        assert!(
            matches!(shared.take_clicked_for(7), ClickTake::None),
            "破棄後は空であること（元の世代で引いても戻らない）"
        );
    }

    /// 積まれていなければ `None`。`Stale` と区別できることが trace の前提。
    #[test]
    fn clicked_is_none_when_never_pushed() {
        let shared = ResultsShared::default();
        assert!(matches!(shared.take_clicked_for(0), ClickTake::None));
    }

    /// last-wins（既存契約の回帰）。世代同梱で壊れていないこと。
    #[test]
    fn clicked_is_last_wins() {
        let shared = ResultsShared::default();
        shared.push_clicked(3, 0);
        shared.push_clicked(3, 5);
        assert!(matches!(shared.take_clicked_for(3), ClickTake::Current(5)));
    }

    #[test]
    fn truncate_middle_shortens_long_path() {
        // 第3引数は per_char_px（実測 galley 幅から呼び出し側が導出する平均文字幅）。
        // 11.0 の意味は「1 文字の実測幅」である（#632）。
        let long = r"C:\Users\Eoh\AppData\Local\Programs\app\bin\tool.exe";
        let out = truncate_middle(long, 100.0, 11.0);
        assert!(out.chars().count() < long.chars().count(), "省略される");
        assert!(out.contains('…'), "中間省略記号を含む");
        // 短い文字列・極小幅は原文（max_chars<4 ガード）。
        assert_eq!(truncate_middle("a.exe", 1.0, 11.0), "a.exe");
        assert_eq!(truncate_middle("short", 1000.0, 11.0), "short");
        // 空文字列は範囲外アクセスなく原文（空文字）を返す（#532）。
        assert_eq!(truncate_middle("", 50.0, 11.0), "");
    }
}
