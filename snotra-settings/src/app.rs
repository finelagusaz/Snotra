//! 設定画面のアプリ（`host::HostApp` の実装）。タブ管理（About 含む）と保存/破棄/リセットロジック。
//!
//! 色・余白などの描画は `style` のトークン/ヘルパー経由で行い、各タブに直書きしない。

use egui::{CornerRadius, Stroke};
use snotra_core::config::{Config, ConfigError, LoadOutcome};
use snotra_core::window_data::{self, WindowPlacement};

use crate::i18n::{Tr, TrKey};
use crate::style;
use crate::style::{
    ACCENT, BANNER_CAUTION_BG, BANNER_CAUTION_FG, CONTENT_BG, FOOTER_BG, SIDEBAR_BG, TAB_HOVER,
    TAB_SELECTED_BG, TEXT_PRIMARY, TEXT_SECONDARY, WIDGET_ACTIVE_BG, WIDGET_BG, WIDGET_BORDER,
};
use crate::tabs;

/// 設定画面の配色を `ctx` に登録する。OS のテーマがライトでもダークでも、同じ配色で描く。
///
/// **`set_visuals` ではなく `all_styles_mut` で、明暗両方の style に書く。** `set_visuals` が
/// 書くのは、呼んだ時点のテーマの style だけである。`run()` がこれを呼ぶのは最初のフレームより前で、
/// egui はまだ OS のテーマを知らず、ダークとみなす。OS がライトなら、最初のフレームで書いていない
/// 側へ切り替わり、配色が消える（#1690）。
pub(crate) fn apply_win11_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();

    // Panel backgrounds
    visuals.panel_fill = CONTENT_BG;
    visuals.window_fill = CONTENT_BG;

    // Widget styles
    visuals.widgets.noninteractive.bg_fill = CONTENT_BG;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, WIDGET_BORDER);

    visuals.widgets.inactive.bg_fill = WIDGET_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, WIDGET_BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = TAB_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = WIDGET_ACTIVE_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    // 選択の色。選択中の項目は、この塗りの上に下の `stroke` の色で文字を描く。塗りを濃くすると
    // 文字とのコントラスト比が下がる（比の下限は `selected_item_text_is_readable`）。
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.1);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    // Hyperlink color
    visuals.hyperlink_color = ACCENT;

    ctx.all_styles_mut(|style| style.visuals = visuals.clone());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabId {
    General,
    Search,
    Index,
    Visual,
    Opener,
    InstantCommand,
    Backup,
}

impl TabId {
    const ALL: &[TabId] = &[
        TabId::General,
        TabId::Search,
        TabId::Index,
        TabId::Visual,
        TabId::Opener,
        TabId::InstantCommand,
        TabId::Backup,
    ];

    fn label(self, tr: &Tr) -> &'static str {
        match self {
            TabId::General => tr.t(TrKey::TabGeneral),
            TabId::Search => tr.t(TrKey::TabSearch),
            TabId::Index => tr.t(TrKey::TabIndex),
            TabId::Visual => tr.t(TrKey::TabVisual),
            TabId::Opener => tr.t(TrKey::TabOpener),
            TabId::InstantCommand => tr.t(TrKey::TabInstantCommand),
            TabId::Backup => tr.t(TrKey::TabBackup),
        }
    }

    fn from_str(s: &str) -> Option<TabId> {
        match s {
            "general" => Some(TabId::General),
            "search" => Some(TabId::Search),
            "index" => Some(TabId::Index),
            "visual" => Some(TabId::Visual),
            "opener" => Some(TabId::Opener),
            "instant_command" => Some(TabId::InstantCommand),
            "backup" => Some(TabId::Backup),
            _ => None,
        }
    }

    /// タブ別ダーティ点（`•`）の判定を [`SECTION_TABLE`] から導出する。
    ///
    /// 新セクション追加時に手で更新するのは [`SECTION_TABLE`] の 1 箇所だけでよい。**その更新漏れを
    /// 検出する機構は無い**——適用範囲は [`SECTION_TABLE`] の doc が正本。
    fn has_changes(self, draft: &Config, saved: &Config) -> bool {
        SECTION_TABLE
            .iter()
            .any(|(tab, diff)| *tab == self && diff(draft, saved))
    }
}

/// Config セクション → TabId の対応表（SSOT）。`search` だけはセクションの一部をインデックスタブが
/// 持つので、その分けかたは `tabs::index` の 2 関数に置く。
///
/// タブ別ダーティ点（[`TabId::has_changes`]）はここから導出される。全体判定
/// （[`SettingsApp::has_changes`]）は構造体全体の `PartialEq`（`draft != saved`）を使うため
/// 新フィールド追加時も自動追従するが、この表を更新し忘れるとタブ点だけが無反応になりうる。
///
/// **保証は狭い**: `section_table_covers_all_config_fields` が照合するのは、`field_mutations()` の
/// `vec!` に現に並んでいるフィールドについてだけである——**Config の全フィールドを網羅する検査ではない**。
/// 新フィールドをその `vec!` にも本表にも足さないままコンパイルを通す書き方が在り（`..` なし
/// destructure は `新フィールド: _,` の 1 行で黙る・2026-08-09 実測 #1008）、そのときタブ点だけが
/// 無反応のまま 2 本とも緑になる。**足し忘れを検出するのは人のレビューだけである。**
type SectionDiff = fn(&Config, &Config) -> bool;

const SECTION_TABLE: &[(TabId, SectionDiff)] = &[
    (TabId::General, |d, s| d.hotkey != s.hotkey),
    (TabId::General, |d, s| d.general != s.general),
    // `search` の一部（隠し/システム項目・PATH）はインデックスタブで編集する。その一覧の正本は
    // `tabs::index` の `adopt_index_owned_search`。
    (TabId::Search, tabs::index::search_differs_outside_index),
    (TabId::Index, |d, s| d.paths != s.paths),
    (TabId::Index, tabs::index::index_owned_search_differs),
    (TabId::Visual, |d, s| d.visual != s.visual),
    (TabId::Visual, |d, s| d.appearance != s.appearance),
    (TabId::Opener, |d, s| d.openers != s.openers),
    (TabId::InstantCommand, |d, s| {
        d.instant_commands != s.instant_commands
    }),
];

/// 「初期設定に戻す」の確認を解くまでの秒数（SPEC.md §7.3）。
const RESET_CONFIRM_SECS: f64 = 3.0;

struct SettingsApp {
    draft: Config,
    saved: Config,
    active_tab: TabId,
    status: String,
    status_timer: f64,
    index_state: tabs::index::IndexTabState,
    opener_state: tabs::opener::OpenerTabState,
    instant_state: tabs::instant::InstantTabState,
    backup_state: tabs::backup::BackupTabState,
    /// 全般タブのうち `Config` に属さない状態（スタートアップ登録）。
    /// **`draft` / `saved` に参加しない**——正本はレジストリであり、Save を経由しない。
    general_state: tabs::general::GeneralTabState,
    font_list: Vec<String>,
    hotkey_state: crate::hotkey_input::HotkeyInputState,
    last_position: Option<WindowPlacement>,
    /// 最後にウィンドウへ送ったタイトル。変わったときだけ送る——`send_viewport_cmd` は送るたびに
    /// 再描画を要求するので、毎フレーム送ると、何も起きていなくても描き続ける。
    sent_title: Option<String>,
    /// 「初期設定に戻す」の確認の期限（`egui::InputState::time` の秒）。`None` は確認中でない。
    reset_confirm_until: Option<f64>,
    tr: Tr,
    sidebar_focused: bool,
    /// 起動時の読み込みが一時的失敗（`ReadFailed`）で既定値表示中か（finding C）。
    loaded_read_failed: bool,
    /// 上記のとき、既存設定喪失リスクを承知で保存する確認チェック。保存成功でリセット。
    confirm_overwrite_despite_read_failure: bool,
}

impl SettingsApp {
    /// `startup` は**呼び出し側が観測して渡す**——ここで
    /// [`snotra_core::autostart::is_enabled`] や分離プロファイルの判定を呼ぶと、`en_harness` 経由でヘッドレス UI テストが
    /// 開発機の実レジストリを読み、初期状態が開発者のマシン状態に依存する（#963 で
    /// `HistoryStore::load()` を fixture に使うのを禁じたのと同型で、**食い違いは CI では緑のまま
    /// 開発機でだけ現れる**）。**スタートアップ登録を読むのは [`run`] だけである。**
    ///
    /// **`new()` がホスト状態を読まないという意味ではない**——`OpenerTabState::new()` は
    /// `detect_opener_presets()` で PATH を走査し、`font::list_system_fonts()` は Win32 を呼ぶ。
    /// あちらを引数化していないのは、**読み取り専用の列挙**であって、UI から直接トグルされて
    /// 書き込みの副作用を持つこの値とはリスクが違うためである。
    fn new(
        config: Config,
        first_run: bool,
        initial_tab: Option<String>,
        load_outcome: LoadOutcome,
        startup: tabs::general::StartupObservation,
    ) -> Self {
        let tab = initial_tab
            .as_deref()
            .and_then(TabId::from_str)
            .unwrap_or(if first_run {
                TabId::Index
            } else {
                TabId::General
            });
        let tr = Tr(config.general.language);
        Self {
            draft: config.clone(),
            saved: config,
            active_tab: tab,
            status: String::new(),
            status_timer: 0.0,
            index_state: tabs::index::IndexTabState::new(),
            opener_state: tabs::opener::OpenerTabState::new(),
            instant_state: tabs::instant::InstantTabState::default(),
            backup_state: tabs::backup::BackupTabState::default(),
            general_state: tabs::general::GeneralTabState::new(startup),
            font_list: crate::font::list_system_fonts(),
            hotkey_state: Default::default(),
            last_position: None,
            sent_title: None,
            reset_confirm_until: None,
            tr,
            sidebar_focused: true,
            loaded_read_failed: load_outcome == LoadOutcome::ReadFailed,
            confirm_overwrite_despite_read_failure: false,
        }
    }

    fn has_changes(&self) -> bool {
        self.draft != self.saved
    }

    fn save(&mut self) {
        // finding C: 一時的 read 失敗起因で既定値を表示している間は、明示確認なしに
        // 保存させない（ロック解除済みの実 config.toml を既定値で上書きする事故を防ぐ）。
        if self.loaded_read_failed && !self.confirm_overwrite_despite_read_failure {
            self.status = self.tr.t(TrKey::StatusReadFailedBlocked).to_string();
            self.status_timer = 5.0;
            return;
        }
        let mut config = self.draft.clone();
        config.paths.normalize_scan_paths();
        config.normalize_openers();
        let errors = config.validate();
        if !errors.is_empty() {
            self.status = format!(
                "{}{}",
                self.tr.t(TrKey::StatusValidationError),
                config_error_message(&errors[0], &self.tr)
            );
            self.status_timer = 5.0;
            return;
        }
        if let Err(e) = config.save() {
            self.status = format!("{}{e}", self.tr.t(TrKey::StatusSaveFailed));
            self.status_timer = 5.0;
            return;
        }
        self.saved = config.clone();
        self.draft = config;
        // 保存成功で read 失敗ガードを解除（実 config.toml がユーザー設定で書かれた）
        self.loaded_read_failed = false;
        self.confirm_overwrite_despite_read_failure = false;
        // Update tr for potential language change
        self.tr = Tr(self.draft.general.language);
        self.status = self.tr.t(TrKey::StatusSaved).to_string();
        self.status_timer = 2.0;
    }

    fn reset_to_default(&mut self) {
        // Config::normalized_default() が正規化（apply_migrations 相当）済みの既定値を返すため、
        // ここで呼び忘れても draft/saved の PartialEq が tab 遷移順序に依存する心配はない。
        self.draft = Config::normalized_default();
        self.tr = Tr(self.draft.general.language);
        self.hotkey_state = Default::default();
        self.index_state = tabs::index::IndexTabState::new();
        self.instant_state = tabs::instant::InstantTabState::default();
        self.opener_state = tabs::opener::OpenerTabState::new();
    }
}

pub(crate) fn config_error_message(error: &ConfigError, tr: &Tr) -> String {
    match error {
        ConfigError::HotkeyModifierEmpty => tr.t(TrKey::ErrHotkeyModifierEmpty).to_string(),
        ConfigError::HotkeyUnknownModifier { modifier } => {
            tr.t_params(TrKey::ErrHotkeyUnknownModifier, &[("value", modifier)])
        }
        ConfigError::HotkeyKeyEmpty => tr.t(TrKey::ErrHotkeyKeyEmpty).to_string(),
        ConfigError::HotkeyUnsupportedKey { key } => {
            tr.t_params(TrKey::ErrHotkeyUnsupportedKey, &[("value", key)])
        }
        ConfigError::HotkeySystemConflict { modifier, key } => tr.t_params(
            TrKey::ErrHotkeySystemConflict,
            &[("value", &format!("{modifier}+{key}"))],
        ),
        ConfigError::VisibleRowsZero => tr.t(TrKey::ErrVisibleRowsZero).to_string(),
        ConfigError::WindowWidthTooSmall(w) => {
            tr.t_params(TrKey::ErrWindowWidthTooSmall, &[("value", &w.to_string())])
        }
        ConfigError::FuzzyCapRatioOutOfRange { value } => tr.t_params(
            TrKey::ErrFuzzyCapRatioOutOfRange,
            &[("value", &value.to_string())],
        ),
        ConfigError::ScanPathEmpty { index } => {
            tr.t_params(TrKey::ErrScanPathEmpty, &[("n", &(index + 1).to_string())])
        }
        ConfigError::InstantCommandPrefixEmpty => tr.t(TrKey::ErrInstantPrefixEmpty).to_string(),
        ConfigError::InstantCommandPrefixSlash => tr.t(TrKey::ErrInstantPrefixSlash).to_string(),
        ConfigError::InstantCommandDuplicateName { name } => {
            tr.t_params(TrKey::ErrInstantDuplicateName, &[("name", name)])
        }
        ConfigError::InstantCommandUnknownModifier { name, modifier } => tr.t_params(
            TrKey::ErrInstantUnknownModifier,
            &[("name", name), ("modifier", modifier)],
        ),
        ConfigError::MigemoMinCharsZero => tr.t(TrKey::ErrMigemoMinCharsZero).to_string(),
    }
}

impl crate::host::HostApp for SettingsApp {
    fn on_exit(&mut self) {
        if let Some(pos) = self.last_position {
            window_data::save_settings_placement(pos);
        }
    }

    // 全レイアウトをルート Ui 上に置き、各 Panel は show(ui) で描画する。ctx はルート Ui から取得する。
    // 本体は `ui_impl` に委譲する（egui_kittest の `Harness::new_ui_state` から同じ本体を呼ぶため）。
    fn ui(&mut self, ui: &mut egui::Ui) {
        self.ui_impl(ui);
    }
}

impl SettingsApp {
    /// 1 フレームの UI の本体。本番は [`crate::host::HostApp::ui`] から、テストは egui_kittest の
    /// Harness から呼ぶ。egui 描画コードはここに集約する。
    fn ui_impl(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Update window title (language change + dirty indicator)
        let title = if self.has_changes() {
            format!("{}*", self.tr.t(TrKey::WindowTitle))
        } else {
            self.tr.t(TrKey::WindowTitle).to_string()
        };
        if self.sent_title.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.sent_title = Some(title);
        }

        // Sentinel ID: 0-size focusable widget at the top of CentralPanel.
        // Tab order: sidebar (↑↓) → sentinel (transparent) → content widgets → footer buttons
        //            → sentinel → sidebar (wrap-around).
        // The two blocks below must stay in this order: auto-sync first, sentinel detection second.
        // Rationale: when sentinel has focus, sidebar_focused is still false (previous frame),
        // so auto-sync does not fire (its guard is `self.sidebar_focused`). Sentinel detection
        // then sets sidebar_focused=true before surrendering focus, leaving no race window.
        let sidebar_sentinel_id = egui::Id::unique("sidebar_sentinel");

        // Single memory read for both focus-sync checks below.
        let focused_id = ctx.memory(|m| m.focused());

        // Auto-sync: any pointer click (including on empty content area) clears sidebar focus.
        // The sidebar tab click handler will re-assert sidebar_focused=true if appropriate.
        // Skip during hotkey capture to avoid clearing sidebar state unexpectedly.
        if !self.hotkey_state.is_capturing()
            && self.sidebar_focused
            && ctx.input(|i| i.pointer.any_click())
        {
            self.sidebar_focused = false;
        }

        // Secondary auto-sync: if a widget takes keyboard focus without a pointer click
        // (e.g. programmatic focus), clear sidebar focus as well.
        if !self.hotkey_state.is_capturing()
            && self.sidebar_focused
            && focused_id
                .map(|id| id != sidebar_sentinel_id)
                .unwrap_or(false)
        {
            self.sidebar_focused = false;
        }

        // When sentinel gets focus (Shift+Tab from first content widget, or Tab wrap-around),
        // return keyboard control to the sidebar.
        // Skip during hotkey capture for symmetry with the auto-sync guard above.
        if !self.hotkey_state.is_capturing()
            && !self.sidebar_focused
            && focused_id == Some(sidebar_sentinel_id)
        {
            self.sidebar_focused = true;
            ctx.memory_mut(|m| m.surrender_focus(sidebar_sentinel_id));
        }

        if !self.hotkey_state.is_capturing() && self.sidebar_focused {
            // ↑↓: navigate sidebar tabs.
            let tabs = TabId::ALL;
            let current = tabs.iter().position(|&t| t == self.active_tab).unwrap_or(0);
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) && current > 0 {
                self.active_tab = tabs[current - 1];
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) && current + 1 < tabs.len() {
                self.active_tab = tabs[current + 1];
            }
            // Tab: move focus to content.
            // begin_pass already set focus_direction=Next from RawInput, so the sentinel's
            // interested_in_focus() will fire give_to_next=true and transparently hand focus
            // to the first focusable content widget without the sentinel ever appearing focused.
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
                self.sidebar_focused = false;
                ctx.memory_mut(|m| m.request_focus(sidebar_sentinel_id));
            }
        }

        // 入力待ちかモーダルの間は、Escape をそちらに任せる。モーダルの入力は `has_changes()` に入らないので、
        // ここで閉じると警告なしに失われる。キーリピートを数えると、それらを閉じた Escape を押し続けただけで
        // 設定画面まで閉じる。
        let escape_pressed = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            })
        });
        if escape_pressed
            && !self.hotkey_state.is_capturing()
            && ctx.memory(|m| m.top_modal_layer()).is_none()
        {
            if self.has_changes() {
                self.status = self.tr.t(TrKey::StatusUnsaved).to_string();
                self.status_timer = 3.0;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        // Prevent close via × button / Alt+F4 when there are unsaved changes
        if ctx.input(|i| i.viewport().close_requested()) && self.has_changes() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.status = self.tr.t(TrKey::StatusUnsaved).to_string();
            self.status_timer = 3.0;
        }

        // Decrement status timer
        let dt = ctx.input(|i| i.stable_dt) as f64;
        if self.status_timer > 0.0 {
            self.status_timer -= dt;
            if self.status_timer <= 0.0 {
                self.status.clear();
            }
            ctx.request_repaint();
        }

        // 期限切れは、フッターのクリックを見る前に解く。後にすると、眠っている間に期限が過ぎたときの
        // 最初のクリックが実行になる。予約は 1 フレーム描くと消えるので、確認中は毎フレーム出し直す。
        let now = ctx.input(|i| i.time);
        if let Some(until) = self.reset_confirm_until {
            if now < until {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            } else {
                self.reset_confirm_until = None;
            }
        }

        // Sidebar
        egui::Panel::left("tabs_panel")
            .resizable(false)
            .exact_size(140.0)
            .frame(egui::Frame::NONE.fill(SIDEBAR_BG).inner_margin(egui::Margin::symmetric(8, 8)))
            .show(ui, |ui| {
                let available_width = ui.available_width();

                // Tab list
                for &tab in TabId::ALL {
                    let selected = self.active_tab == tab;
                    // Sense::CLICK (without FOCUSABLE) keeps sidebar tabs out of the Tab key order.
                    // Sidebar navigation uses ↑↓ keys; Tab should go directly to content.
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(available_width, 28.0),
                        egui::Sense::CLICK,
                    );

                    // Background
                    if selected {
                        ui.painter().rect_filled(rect, CornerRadius::same(4), TAB_SELECTED_BG);
                        // Left accent indicator (WinUI style)
                        let indicator = egui::Rect::from_min_size(
                            rect.left_top() + egui::vec2(0.0, 6.0),
                            egui::vec2(3.0, rect.height() - 12.0),
                        );
                        ui.painter().rect_filled(indicator, CornerRadius::same(2), ACCENT);
                        // Keyboard focus ring: shown when sidebar holds logical focus
                        if self.sidebar_focused {
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(4),
                                egui::Stroke::new(1.5, ACCENT),
                                egui::StrokeKind::Inside,
                            );
                        }
                    } else if response.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(4), TAB_HOVER);
                    }

                    // Text
                    let text_pos = rect.left_center() + egui::vec2(12.0, 0.0);
                    let label = if tab.has_changes(&self.draft, &self.saved) {
                        format!("{} •", tab.label(&self.tr))
                    } else {
                        tab.label(&self.tr).to_string()
                    };
                    ui.painter().text(
                        text_pos,
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::TextStyle::Body.resolve(ui.style()),
                        if selected { TEXT_PRIMARY } else { TEXT_SECONDARY },
                    );

                    if response.clicked() {
                        self.active_tab = tab;
                        self.sidebar_focused = true;
                        ctx.memory_mut(|m| m.surrender_focus(sidebar_sentinel_id));
                    }
                }

                // Version info at the bottom of sidebar
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        // Use non-focusable sense so links don't appear in Tab order.
                        let link_sense = egui::Sense::CLICK;
                        if ui.add(egui::Label::new(egui::RichText::new("Web").small().color(ui.visuals().hyperlink_color)).sense(link_sense)).clicked() {
                            let _ = open::that("https://blankrune.sakura.ne.jp/");
                        }
                        if ui.add(egui::Label::new(egui::RichText::new("Mail").small().color(ui.visuals().hyperlink_color)).sense(link_sense)).clicked() {
                            let _ = open::that("mailto:algiz.rune@gmail.com?subject=Snotra%E3%81%AB%E3%81%A4%E3%81%84%E3%81%A6");
                        }
                    });
                    ui.label(egui::RichText::new("Fine Lagusaz").small().color(TEXT_SECONDARY));
                    let version = env!("CARGO_PKG_VERSION");
                    ui.label(egui::RichText::new(format!("v{version}")).small().color(TEXT_SECONDARY));
                    ui.label(egui::RichText::new("Snotra").small().color(TEXT_SECONDARY));
                });
            });

        // Footer (hide action buttons on Backup tab)
        egui::Panel::bottom("footer")
            .exact_size(40.0)
            .frame(
                egui::Frame::NONE
                    .fill(FOOTER_BG)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    // Status (timer message takes priority; otherwise show persistent unsaved indicator)
                    let status_text = if !self.status.is_empty() {
                        Some(&self.status as &str)
                    } else if self.has_changes() {
                        Some(self.tr.t(TrKey::StatusUnsaved))
                    } else {
                        None
                    };
                    if let Some(text) = status_text {
                        ui.label(text);
                        ui.separator();
                    }

                    if self.active_tab != TabId::Backup {
                        // 明示 id でアクションボタン群の auto-id を status ラベルの有無から独立させる。
                        // status ラベルが dirty の切り替わりで出現/消失すると前置ウィジェット数が変わり、
                        // 明示 id がないと RTL（矩形固定）のボタン auto-id がフレーム間で変化する（egui の
                        // `warn_if_rect_changes_id` が見つける形）。`push_id`/`id_salt`
                        // （`IdSource::Child`）は unique_id に親カウンタを混ぜるため解消できず、
                        // `UiBuilder::scope_id`（`IdSource::Explicit`）のみがカウンタ混入を断つ（#456）。
                        // `with_layout` は `scope_builder(UiBuilder::new().layout(..), ..)` の薄いラッパ
                        // なので、`.scope_id()` を足すだけでレイアウト・挙動は不変。
                        let action_group = egui::UiBuilder::new()
                            .scope_id(egui::Id::unique("footer_actions"))
                            .layout(egui::Layout::right_to_left(egui::Align::Center));
                        ui.scope_builder(action_group, |ui| {
                            ui.spacing_mut().button_padding = egui::vec2(12.0, 4.0);

                            // Save button (disabled when no changes; finding C: also gated by
                            // the read-failure confirm checkbox so a temporarily-unreadable
                            // config is not silently overwritten with defaults)
                            let can_save = self.has_changes()
                                && (!self.loaded_read_failed
                                    || self.confirm_overwrite_despite_read_failure);
                            if ui
                                .add_enabled(can_save, egui::Button::new(self.tr.t(TrKey::BtnSave)))
                                .clicked()
                            {
                                self.save();
                            }

                            // Discard button (always visible, disabled when no changes)
                            if ui
                                .add_enabled(
                                    self.has_changes(),
                                    egui::Button::new(self.tr.t(TrKey::BtnDiscard)),
                                )
                                .clicked()
                            {
                                self.draft = self.saved.clone();
                                self.tr = Tr(self.draft.general.language);
                            }

                            // Reset to default（二段階押し・SPEC.md §7.3）
                            let label = if self.reset_confirm_until.is_some() {
                                TrKey::BtnResetDefaultConfirm
                            } else {
                                TrKey::BtnResetDefault
                            };
                            // egui はフォーカス中の Enter / Space のキーリピートもクリックにする。
                            // 数えると、1 回の押しっぱなしで確認を通り抜ける。
                            let key_repeat = ui.input(|i| {
                                i.events.iter().any(|e| {
                                    matches!(
                                        e,
                                        egui::Event::Key {
                                            key: egui::Key::Enter | egui::Key::Space,
                                            repeat: true,
                                            ..
                                        }
                                    )
                                })
                            });
                            if ui.button(self.tr.t(label)).clicked() && !key_repeat {
                                if self.reset_confirm_until.take().is_some() {
                                    self.reset_to_default();
                                } else {
                                    self.reset_confirm_until = Some(now + RESET_CONFIRM_SECS);
                                }
                                ctx.request_repaint();
                            }
                        });
                    }
                });
            });

        // ホットキーの入力待ちは、全般タブを離れたら解く。別のタブではボタンが描かれず、`hotkey_input`
        // では解けない。タブを切り替えた同じフレームで解くため、サイドバーの後に置く。
        if self.active_tab != TabId::General {
            self.hotkey_state = Default::default();
        }

        // Main content
        egui::CentralPanel::default().show(ui, |ui| {
            // Sentinel: 0-size focusable widget placed first in Tab order.
            // Shift+Tab from the first content widget lands here (via id_next_frame),
            // which is detected next frame to return focus to the sidebar.
            // ui.interact() does not advance the layout cursor, so rendering is unaffected.
            let sentinel_rect =
                egui::Rect::from_min_size(ui.next_widget_position(), egui::vec2(0.0, 0.0));
            ui.interact(
                sentinel_rect,
                sidebar_sentinel_id,
                egui::Sense::focusable_noninteractive(),
            );

            // finding C: read 失敗起因で既定値表示中の警告バナー + 保存確認チェック。
            // チェックを入れるまで Save は無効（下の footer 参照）。
            if self.loaded_read_failed {
                egui::Frame::NONE
                    .fill(BANNER_CAUTION_BG)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.colored_label(BANNER_CAUTION_FG, self.tr.t(TrKey::ReadFailedBanner));
                        ui.checkbox(
                            &mut self.confirm_overwrite_despite_read_failure,
                            self.tr.t(TrKey::ReadFailedConfirm),
                        );
                    });
                ui.add_space(8.0);
            }

            match self.active_tab {
                TabId::General => tabs::general::ui(
                    ui,
                    &mut self.draft,
                    &mut self.hotkey_state,
                    &mut self.general_state,
                    &self.tr,
                ),
                TabId::Search => tabs::search::ui(ui, &mut self.draft, &self.tr),
                TabId::Index => tabs::index::ui(
                    ui,
                    &ctx,
                    &mut self.draft,
                    &self.saved,
                    &mut self.index_state,
                    &self.tr,
                ),
                TabId::Visual => tabs::visual::ui(ui, &mut self.draft, &self.font_list, &self.tr),
                TabId::Opener => {
                    tabs::opener::ui(ui, &ctx, &mut self.draft, &mut self.opener_state, &self.tr)
                }
                TabId::InstantCommand => {
                    tabs::instant::ui(ui, &ctx, &mut self.draft, &mut self.instant_state, &self.tr)
                }
                TabId::Backup => {
                    if let Some(result) =
                        tabs::backup::ui(ui, &ctx, &mut self.backup_state, &self.tr)
                    {
                        self.draft = result.imported_config.clone();
                        self.saved = result.imported_config;
                        self.tr = Tr(self.draft.general.language);
                        // 明示インポートで良い config を読み込んだので read 失敗ガードは解除
                        // （save() 成功パスと対称に両フラグを戻す）
                        self.loaded_read_failed = false;
                        self.confirm_overwrite_despite_read_failure = false;
                    }
                }
            }
        });

        // Track window position for save on exit (skip when minimized to avoid saving 0,0)
        let minimized = ctx.input(|i| i.viewport().minimized).unwrap_or(false);
        if !minimized && let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
            let pos = rect.left_top();
            self.last_position = Some(WindowPlacement {
                x: pos.x as i32,
                y: pos.y as i32,
            });
        }
    }
}

fn load_icon() -> egui::IconData {
    let png = include_bytes!("../../src-tauri/icons/32x32.png");
    let img = image::load_from_memory(png).expect("icon png").into_rgba8();
    let (w, h) = img.dimensions();
    egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    }
}

pub fn run(
    config: Config,
    first_run: bool,
    initial_tab: Option<String>,
    load_outcome: LoadOutcome,
) -> Result<(), crate::host::HostError> {
    let icon = load_icon();
    let title = Tr(config.general.language).t(TrKey::WindowTitle);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([760.0, 560.0])
        .with_min_inner_size([520.0, 360.0])
        .with_icon(icon);

    if let Some(pos) = window_data::load_settings_placement() {
        viewport = viewport.with_position(egui::pos2(pos.x as f32, pos.y as f32));
    }

    crate::host::run(viewport, move |ctx| {
        let heading_semibold = crate::font::configure_fonts(ctx);
        apply_win11_theme(ctx);
        style::apply_type_ramp(ctx, heading_semibold);
        // **実レジストリと分離プロファイルを観測する唯一の地点。**
        // 分離プロファイルではレジストリを読まない（普段使いの Snotra の登録は表示の対象ではない・SPEC.md §7.7）。
        let startup = if Config::isolated_profile_key().is_some() {
            tabs::general::StartupObservation::IsolatedProfile
        } else {
            tabs::general::StartupObservation::Registered(snotra_core::autostart::is_enabled())
        };
        SettingsApp::new(config, first_run, initial_tab, load_outcome, startup)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::index::IndexSubTab;
    use snotra_core::config::{
        InstantAction, InstantCommand, Language, OpenerRule, OpenerTool, ScanPath,
    };

    /// Config の全トップレベルフィールドを1つずつ変更する mutation の一覧。
    ///
    /// **保証は狭い**: 冒頭の `..` なし destructure が見るのは「新フィールドを一度は目にしたか」
    /// だけである。Config に新フィールドを足すとここが E0027 になるが、`新フィールド: _,` の 1 行で
    /// コンパイルは通り、下の `vec!` にも `SECTION_TABLE` にも足さないまま 2 本とも緑になる
    /// （2026-08-09 実測・#1008）——「両方への追記を強制する」機構ではなく、追記の要否を人が
    /// 判断する契機を 1 度だけ作る仕掛けである。
    type FieldMutation = (&'static str, fn(&mut Config));

    fn field_mutations() -> Vec<FieldMutation> {
        // 新フィールド追加でここを E0027 にするための destructure（`..` を使わないこと）。
        // 網羅を強制はしない——適用範囲は上の doc。
        let Config {
            hotkey: _,
            general: _,
            appearance: _,
            visual: _,
            paths: _,
            search: _,
            openers: _,
            instant_commands: _,
        } = Config::normalized_default();
        vec![
            ("hotkey", |c: &mut Config| c.hotkey.key = "Z".to_string()),
            ("general", |c: &mut Config| {
                c.general.show_on_startup = !c.general.show_on_startup;
            }),
            ("appearance", |c: &mut Config| {
                c.appearance.window_width += 10
            }),
            ("visual", |c: &mut Config| {
                c.visual.background_color = "#123456".to_string();
            }),
            ("paths", |c: &mut Config| {
                c.paths.scan.push(ScanPath {
                    path: "C:/mutation".to_string(),
                    extensions: vec![".txt".to_string()],
                    include_folders: false,
                });
            }),
            // `search` はインデックスタブとも分け合うので、両方の側を 1 つずつ変える。
            ("search", |c: &mut Config| {
                c.search.show_hidden_system = !c.search.show_hidden_system;
            }),
            ("search (search tab)", |c: &mut Config| {
                c.search.migemo_enabled = !c.search.migemo_enabled;
            }),
            ("openers", |c: &mut Config| {
                c.openers.push(OpenerRule {
                    target: "folder".to_string(),
                    tools: vec![OpenerTool {
                        name: "t".to_string(),
                        exe: "x.exe".to_string(),
                        args: String::new(),
                    }],
                });
            }),
            ("instant_commands", |c: &mut Config| {
                c.instant_commands.push(InstantCommand {
                    name: "mutation".to_string(),
                    description: String::new(),
                    action: InstantAction::Url {
                        url: "https://example.com".to_string(),
                    },
                });
            }),
        ]
    }

    // 不変条件: SECTION_TABLE（全 TabId の対応の合成）は全体判定 `draft != saved` と一致する。
    // Config のどのフィールドを変えても、少なくとも1つのタブ点が点灯しなければならない。
    #[test]
    fn section_table_covers_all_config_fields() {
        let saved = Config::normalized_default();
        for (name, mutate) in field_mutations() {
            let mut draft = saved.clone();
            mutate(&mut draft);
            assert_ne!(
                draft, saved,
                "mutation `{name}` must actually change the config"
            );
            let any_tab_dirty = TabId::ALL.iter().any(|t| t.has_changes(&draft, &saved));
            assert!(
                any_tab_dirty,
                "SECTION_TABLE lacks a mapping for config field `{name}`: \
                 tab dot would stay off while overall draft != saved is true"
            );
        }
    }

    // 不変条件: draft == saved のとき、どのタブ点も点灯しない（偽陽性なし）。
    // 不変条件: `search` のうちインデックスタブで編集する 2 項目の変更はインデックスタブにだけ点を付け、
    // 検索タブで編集する項目の変更は検索タブにだけ付ける。
    #[test]
    fn index_owned_search_fields_light_only_the_index_tab() {
        let saved = Config::normalized_default();
        let owned: [fn(&mut Config); 2] = [
            |c| c.search.show_hidden_system = !c.search.show_hidden_system,
            |c| c.search.include_path_env = !c.search.include_path_env,
        ];
        for mutate in owned {
            let mut draft = saved.clone();
            mutate(&mut draft);
            assert!(TabId::Index.has_changes(&draft, &saved));
            assert!(!TabId::Search.has_changes(&draft, &saved));
        }
        let mut draft = saved.clone();
        draft.search.migemo_enabled = !draft.search.migemo_enabled;
        assert!(TabId::Search.has_changes(&draft, &saved));
        assert!(!TabId::Index.has_changes(&draft, &saved));
    }

    #[test]
    fn section_table_no_false_positive_when_unchanged() {
        let saved = Config::normalized_default();
        let draft = saved.clone();
        for &tab in TabId::ALL {
            assert!(
                !tab.has_changes(&draft, &saved),
                "{tab:?} must not light when unchanged"
            );
        }
    }

    // 不変条件: Backup タブは draft/saved に参加しないため、どの変更でも点灯しない。
    #[test]
    fn backup_tab_never_shows_dirty_dot() {
        let saved = Config::normalized_default();
        for (name, mutate) in field_mutations() {
            let mut draft = saved.clone();
            mutate(&mut draft);
            assert!(
                !TabId::Backup.has_changes(&draft, &saved),
                "Backup tab must not light for `{name}`"
            );
        }
    }

    // === egui_kittest による AccessKit ヘッドレス操作テスト（#440） ===
    //
    // 対象は「フッターボタン（Save/Discard/Reset）の wiring + draft/saved フロー」——
    // 実 UI を操作して初めて検証できる死角。dirty-dot 導出（`section_table_*`）と
    // モーダル状態機械（`tabs::common::tests`）は純ロジックテスト済みのため重複させない。
    //
    // 実装メモ:
    // - `Harness::new_ui_state` に SettingsApp を state として渡し、Frame 非依存の
    //   `ui_impl` を呼ぶ。`harness.state()` で内部状態（private フィールド含む・同 mod）を観測。
    // - 観測対象は描画の収束ではなく draft の内部状態なので、固定ステップ（`settle`）で
    //   クリック（press→release）を処理させれば十分。`run()`（再描画の要求が止まるまで回す）は、
    //   アイドルで描き続けないことの検査に使う。wgpu 不要 = GPU なし
    //   CI で決定的に回る。
    // - 言語は En 固定（`default_language()` は OS 依存でラベルが非決定的になるため）。

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// En 言語の SettingsApp を Harness に載せる（未編集 = clean 状態）。
    fn en_harness(config: Config) -> Harness<'static, SettingsApp> {
        // スタートアップ登録は固定値で構築する。**実 OS を読ませない**——読ませると
        // このハーネスを使う全テストの初期状態が開発機のレジストリに依存する。
        en_harness_with(config, tabs::general::StartupObservation::Registered(false))
    }

    fn en_harness_with(
        config: Config,
        startup: tabs::general::StartupObservation,
    ) -> Harness<'static, SettingsApp> {
        let app = SettingsApp::new(config, false, None, LoadOutcome::Loaded, startup);
        // **グリフの欠落を許す**（egui_kittest 0.37 は既定で panic する）。ハーネスは日本語
        // フォントを読まず、言語選択肢などの日本語は描けない。kittest が見るのは操作と状態で
        // あって描画ではない（`snotra-settings/CLAUDE.md`「境界（kittest で検証できないもの）」）。
        // **アクセシビリティの検査は切る。** egui_kittest は `run()` が収束したときに、名前の無い
        // ウィジェットを数えて panic する。製品は AccessKit を有効にしていない（読み上げ環境へ木を
        // 出さない）ので、この検査が守るものが製品に無い。
        Harness::builder()
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui_state(|ui, app: &mut SettingsApp| app.ui_impl(ui), app)
    }

    fn en_config() -> Config {
        let mut config = Config::normalized_default();
        config.general.language = Language::En;
        config
    }

    /// クリック（press→release）とアニメーションを固定ステップで処理する。
    fn settle(harness: &mut Harness<'static, SettingsApp>) {
        for _ in 0..4 {
            harness.step();
        }
    }

    /// ホットキーのボタンを押し、入力待ちにした画面。
    fn capturing_harness() -> Harness<'static, SettingsApp> {
        let mut harness = en_harness(en_config());
        settle(&mut harness);
        click_hotkey_button(&mut harness);
        assert!(
            harness.state().hotkey_state.is_capturing(),
            "前提: 入力待ち"
        );
        harness
    }

    fn click_hotkey_button(harness: &mut Harness<'static, SettingsApp>) {
        let hotkey = &harness.state().draft.hotkey;
        let label = format!("{} + {}", hotkey.modifier, hotkey.key);
        harness.get_by_label(&label).click();
        settle(harness);
    }

    fn key_event(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn release_at(pos: egui::Pos2) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// 待ちが解けていて、続く Backspace がホットキーを消さない。
    fn assert_released(harness: &mut Harness<'static, SettingsApp>, how: &str) {
        assert!(
            !harness.state().hotkey_state.is_capturing(),
            "{how}: 待ちが残った"
        );
        harness.key_press(egui::Key::Backspace);
        settle(harness);
        assert_eq!(
            harness.state().draft.hotkey,
            en_config().hotkey,
            "{how}: 後のキーでホットキーが変わった"
        );
    }

    // 不変条件: 入力待ちのまま別のタブへ移ると待ちが解け、サイドバーの ↑↓ が効く（#1697）
    #[test]
    fn kittest_hotkey_capture_ends_when_another_tab_is_clicked() {
        let mut harness = capturing_harness();
        // タブの行にはラベルが無いので、上から 2 行目の位置を押す。
        let second_tab = egui::pos2(70.0, 55.0);
        harness.hover_at(second_tab);
        harness.drag_at(second_tab);
        harness.drop_at(second_tab);
        settle(&mut harness);
        assert!(
            harness.state().active_tab == TabId::ALL[1],
            "前提: 2 番目のタブへ移った"
        );
        harness.key_press(egui::Key::ArrowDown);
        settle(&mut harness);
        assert!(harness.state().active_tab == TabId::ALL[2], "↓ が効かない");
        harness.state_mut().active_tab = TabId::General;
        settle(&mut harness);
        assert_released(&mut harness, "別のタブ");
    }

    // 不変条件: タブを切り替えたフレームのうちに解ける（次のフレームのキーが塞がれない）（#1697）
    #[test]
    fn kittest_hotkey_capture_ends_in_the_frame_that_switches_tabs() {
        let mut harness = en_harness(en_config());
        // 初めて描くタブは同じフレームで描き直されることがあり、遅れが隠れる。先に描いておく。
        for tab in [TabId::ALL[1], TabId::General] {
            harness.state_mut().active_tab = tab;
            settle(&mut harness);
        }
        click_hotkey_button(&mut harness);
        assert!(
            harness.state().hotkey_state.is_capturing(),
            "前提: 入力待ち"
        );
        let second_tab = egui::pos2(70.0, 55.0);
        harness.hover_at(second_tab);
        harness.drag_at(second_tab);
        harness.step();
        harness.input_mut().events.push(release_at(second_tab));
        harness.step();
        assert!(harness.state().active_tab == TabId::ALL[1], "前提: 移った");
        assert!(!harness.state().hotkey_state.is_capturing());
    }

    // 不変条件: 全般タブが描かれていない間は、どの経路で移っても入力待ちにならない（#1697）
    #[test]
    fn kittest_hotkey_capture_ends_on_any_other_tab() {
        for &tab in TabId::ALL.iter().filter(|&&t| t != TabId::General) {
            let mut harness = capturing_harness();
            harness.state_mut().active_tab = tab;
            harness.step();
            assert!(!harness.state().hotkey_state.is_capturing());
        }
    }

    // 不変条件: 別の部品をクリックすると待ちが解け、その部品の操作も効く（#1697）
    #[test]
    fn kittest_hotkey_capture_ends_when_another_widget_is_clicked() {
        let mut harness = capturing_harness();
        let before = harness.state().draft.general.show_tray_icon;
        harness
            .get_by_label(Tr(Language::En).t(TrKey::CbTrayIcon))
            .click();
        settle(&mut harness);
        assert_eq!(harness.state().draft.general.show_tray_icon, !before);
        assert_released(&mut harness, "別の部品のクリック");
    }

    // 不変条件: 外のクリックと同じフレームに届いたキーは取り込まない（#1697）
    #[test]
    fn kittest_hotkey_capture_ignores_a_key_in_the_frame_of_an_outside_click() {
        let mut harness = capturing_harness();
        let outside = harness
            .get_by_label(Tr(Language::En).t(TrKey::CbTrayIcon))
            .rect()
            .center();
        harness.hover_at(outside);
        harness.drag_at(outside);
        harness.step();
        assert!(
            harness.state().hotkey_state.is_capturing(),
            "前提: 押しただけ"
        );
        harness
            .input_mut()
            .events
            .extend([release_at(outside), key_event(egui::Key::Backspace)]);
        harness.step();
        assert_released(&mut harness, "クリックと同じフレームのキー");
    }

    // 不変条件: キーボードで別の部品へ移っても待ちが解ける（#1697）
    #[test]
    fn kittest_hotkey_capture_ends_when_keyboard_focus_moves_away() {
        // ボタンをマウスで押した後（どの部品にもフォーカスが無い）
        let mut harness = capturing_harness();
        harness.key_press(egui::Key::Tab);
        settle(&mut harness);
        assert_released(&mut harness, "マウスで始めて Tab");

        // ボタンにフォーカスを置いて Space で押した後
        let mut harness = en_harness(en_config());
        settle(&mut harness);
        let hotkey = en_config().hotkey;
        harness
            .get_by_label(&format!("{} + {}", hotkey.modifier, hotkey.key))
            .focus();
        settle(&mut harness);
        harness.key_press(egui::Key::Space);
        settle(&mut harness);
        assert!(
            harness.state().hotkey_state.is_capturing(),
            "前提: 入力待ち"
        );
        harness.key_press(egui::Key::Tab);
        settle(&mut harness);
        assert_released(&mut harness, "Space で始めて Tab");
    }

    // 不変条件: 別の部品にフォーカスがあっても、ボタンを押せば入力待ちが続く（#1697）
    #[test]
    fn kittest_hotkey_capture_starts_while_another_widget_has_focus() {
        let mut harness = en_harness(en_config());
        settle(&mut harness);
        harness
            .get_by_label(Tr(Language::En).t(TrKey::CbTrayIcon))
            .focus();
        settle(&mut harness);
        assert!(harness.ctx.memory(|m| m.focused()).is_some(), "前提");
        click_hotkey_button(&mut harness);
        assert!(harness.state().hotkey_state.is_capturing());
    }

    // 不変条件: 設定画面が前面から外れると待ちが解ける。最小化から戻したときは、外れたことと
    // 戻ったことが同じフレームに届く（最小化の間は `host.rs` が入力を取り出さない）（#1697）
    #[test]
    fn kittest_hotkey_capture_ends_when_the_window_loses_focus() {
        use egui::Event::WindowFocused;
        let mut harness = capturing_harness();
        harness.input_mut().focused = false;
        harness.input_mut().events.push(WindowFocused(false));
        harness.step();
        harness.input_mut().focused = true;
        harness.input_mut().events.push(WindowFocused(true));
        harness.step();
        assert_released(&mut harness, "別のウィンドウへ移って戻る");

        let mut harness = capturing_harness();
        harness
            .input_mut()
            .events
            .extend([WindowFocused(false), WindowFocused(true)]);
        harness.step();
        assert_released(&mut harness, "最小化して戻す");

        // ボタンを離したのと同じフレームで前面から外れる
        let mut harness = en_harness(en_config());
        settle(&mut harness);
        let hotkey = en_config().hotkey;
        let button = harness
            .get_by_label(&format!("{} + {}", hotkey.modifier, hotkey.key))
            .rect()
            .center();
        harness.hover_at(button);
        harness.drag_at(button);
        harness.step();
        harness.input_mut().focused = false;
        harness
            .input_mut()
            .events
            .extend([release_at(button), WindowFocused(false)]);
        harness.step();
        harness.step();
        assert_released(&mut harness, "押した瞬間に外れる");
    }

    // 不変条件: 入力待ちの間、↑↓ はタブを動かさず、Escape は待ちだけを解き、もう一度押せば解ける。
    // 修飾キーを伴うキーは取り込む（SPEC.md 7.1）
    #[test]
    fn kittest_hotkey_capture_keeps_its_keys_while_waiting() {
        let close = |harness: &Harness<'static, SettingsApp>| {
            harness.output().viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close)
        };
        let mut harness = capturing_harness();
        harness.state_mut().sidebar_focused = true;
        harness.key_press(egui::Key::ArrowDown);
        settle(&mut harness);
        assert!(harness.state().active_tab == TabId::General);
        assert!(harness.state().hotkey_state.is_capturing(), "↓ で解けた");

        harness.key_down(egui::Key::Escape);
        harness.step();
        assert!(!harness.state().hotkey_state.is_capturing());
        assert!(!close(&harness), "待ちを解く Escape で閉じた");
        harness.key_up(egui::Key::Escape);
        harness.step();
        harness.key_down(egui::Key::Escape);
        harness.step();
        assert!(close(&harness), "対照: 待ちでなければ Escape で閉じる");

        let mut harness = capturing_harness();
        harness
            .get_by_label(Tr(Language::En).t(TrKey::HotkeyPressKey))
            .click();
        settle(&mut harness);
        assert_released(&mut harness, "もう一度押す");

        let mut harness = capturing_harness();
        harness.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::ALT, egui::Key::J);
        settle(&mut harness);
        assert!(!harness.state().hotkey_state.is_capturing());
        assert_eq!(harness.state().draft.hotkey.key, "J");

        // Shift+Tab は、egui がフォーカスの移動にも使う。
        let mut harness = capturing_harness();
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        settle(&mut harness);
        assert!(!harness.state().hotkey_state.is_capturing());
        assert_eq!(harness.state().draft.hotkey.key, "Tab");
    }

    // 不変条件: 分離プロファイルでは、スタートアップのチェックボックスが無効で、理由が出る
    // （SPEC.md §7.7）。**クリックはしない**——無効化が壊れていると実レジストリへ書く。
    #[test]
    fn kittest_startup_checkbox_is_disabled_in_isolated_profile() {
        use egui_kittest::kittest::NodeT;
        let tr = Tr(Language::En);
        let mut harness = en_harness_with(
            en_config(),
            tabs::general::StartupObservation::IsolatedProfile,
        );
        settle(&mut harness);
        assert!(
            harness
                .get_by_label(tr.t(TrKey::CbLaunchAtLogon))
                .accesskit_node()
                .is_disabled(),
            "分離プロファイルではスタートアップのチェックボックスを無効にする"
        );
        harness.get_by_label(tr.t(TrKey::NoteAutostartIsolatedProfile));

        let mut harness = en_harness(en_config());
        settle(&mut harness);
        assert!(
            !harness
                .get_by_label(tr.t(TrKey::CbLaunchAtLogon))
                .accesskit_node()
                .is_disabled(),
            "実プロファイルでは有効のまま"
        );
        assert!(
            harness
                .query_by_label(tr.t(TrKey::NoteAutostartIsolatedProfile))
                .is_none()
        );
    }

    /// モーダルの「保存」。フッターにも同じラベルのボタンがあり、モーダルは木の後ろに来る。
    fn modal_save<'a>(harness: &'a Harness<'static, SettingsApp>) -> egui_kittest::Node<'a> {
        harness
            .get_all_by_label(Tr(Language::En).t(TrKey::BtnSave))
            .last()
            .unwrap()
    }

    /// モーダルの 1 行入力（背後の絞り込み欄より木の後ろに来る）。
    fn modal_text_input<'a>(harness: &'a Harness<'static, SettingsApp>) -> egui_kittest::Node<'a> {
        harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .last()
            .unwrap()
    }

    fn index_harness() -> Harness<'static, SettingsApp> {
        let mut harness = en_harness(en_config());
        harness.state_mut().active_tab = TabId::Index;
        settle(&mut harness);
        harness
    }

    /// インデックスタブのサブタブを、見出しのボタンを押して選ぶ。
    fn open_sub_tab(harness: &mut Harness<'static, SettingsApp>, sub_tab: IndexSubTab) {
        let tr = Tr(Language::En);
        let n = |len: usize| len.to_string();
        let label = match sub_tab {
            IndexSubTab::Targets => tr.t_params(
                TrKey::SubTabTargets,
                &[("n", &n(harness.state().draft.paths.scan.len()))],
            ),
            IndexSubTab::Exclusions => tr.t_params(
                TrKey::SubTabExclusions,
                &[("n", &n(harness.state().draft.paths.exclude.len()))],
            ),
            IndexSubTab::Options => tr.t(TrKey::SubTabOptions).to_string(),
        };
        harness.get_by_label(&label).click();
        settle(harness);
        assert_eq!(harness.state().index_state.sub_tab, sub_tab);
    }

    fn open_presets_menu(harness: &mut Harness<'static, SettingsApp>) {
        let tr = Tr(Language::En);
        harness
            .get_by_label(&format!("{} ▼", tr.t(TrKey::BtnAddFromPresets)))
            .click();
        settle(harness);
    }

    // 不変条件: よく使う除外の候補（除外サブタブの「候補から追加」メニュー）を押すと、その除外が
    // draft に足され、押した候補は「追加済み」になって 2 回目は押せない（同じ除外を重ねて足さない）。
    // メニューは候補を押しても閉じない。
    #[test]
    fn kittest_exclude_preset_adds_rules_once() {
        use egui_kittest::kittest::NodeT;
        let tr = Tr(Language::En);
        let mut harness = index_harness();
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);
        open_presets_menu(&mut harness);
        let presets = snotra_core::exclude::exclude_presets().len();
        assert!(harness.state().draft.paths.exclude.is_empty());
        assert_eq!(
            harness.get_all_by_label(tr.t(TrKey::BtnAddPreset)).count(),
            presets
        );

        harness
            .get_all_by_label(tr.t(TrKey::BtnAddPreset))
            .next()
            .unwrap()
            .click();
        settle(&mut harness);

        let first = &snotra_core::exclude::exclude_presets()[0];
        assert_eq!(*harness.state().draft.paths.exclude, first.rules());
        assert!(harness.state().has_changes());
        assert_eq!(
            harness.get_all_by_label(tr.t(TrKey::BtnAddPreset)).count(),
            presets - 1
        );
        assert!(
            harness
                .get_by_label(tr.t(TrKey::LabelAlreadyAdded))
                .accesskit_node()
                .is_disabled(),
            "追加済みの候補は押せない"
        );
    }

    fn exclusion_config(names: &[&str]) -> Config {
        let mut config = en_config();
        config.paths.scan = vec![ScanPath {
            path: "C:\\Tools".to_string(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        }];
        config.paths.exclude = names
            .iter()
            .map(|n| snotra_core::config::ExcludeRule::Name((*n).to_string()))
            .collect::<Vec<_>>()
            .into();
        config
    }

    /// 除外サブタブを開いた状態。読めない除外は読み込みでしか作れないので、TOML から作る。
    fn exclusions_harness(exclude: &str) -> Harness<'static, SettingsApp> {
        let mut config = en_config();
        config.paths.exclude = Config::from_toml_str(&format!("[paths]\nexclude = {exclude}"))
            .unwrap()
            .paths
            .exclude;
        let mut harness = en_harness(config);
        harness.state_mut().active_tab = TabId::Index;
        settle(&mut harness);
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);
        harness
    }

    fn unreadable_description(n: usize) -> String {
        Tr(Language::En).t_params(
            TrKey::UnreadableExclusionsDescription,
            &[("n", &n.to_string())],
        )
    }

    // 不変条件: 読めない除外は、件数・書かれたままの値・理由を示すだけで、編集のボタンを持たない。
    // 絞り込みにも隠れない。
    #[test]
    fn kittest_unreadable_exclusions_are_listed_read_only() {
        let tr = Tr(Language::En);
        let mut harness = exclusions_harness("['name:.git', 'regex:.*', 'name:a/b']");
        let assert_listed = |harness: &Harness<'static, SettingsApp>| {
            harness.get_by_label(&unreadable_description(2));
            harness.get_by_label("\"regex:.*\"");
            harness.get_by_label(tr.t(TrKey::ErrExcludeUnknownKind));
            harness.get_by_label("\"name:a/b\"");
            harness.get_by_label(tr.t(TrKey::UnreadableExcludeNameSeparator));
        };
        assert_listed(&harness);
        assert_eq!(
            harness.query_all_by_label(tr.t(TrKey::BtnEdit)).count(),
            1,
            "編集できるのは読めた除外だけ"
        );

        let filter = harness.get_by_role(egui::accesskit::Role::TextInput);
        filter.focus();
        filter.type_text("zz");
        settle(&mut harness);
        assert!(harness.query_by_label(".git").is_none());
        assert_listed(&harness);
        // 件数は読めた除外だけを数える。
        harness
            .get_by_label(&tr.t_params(TrKey::LabelFilterCount, &[("shown", "0"), ("total", "1")]));
    }

    /// 索引を読めることにして除外サブタブを開き、数え終わるまで進める。
    fn counted_harness(saved: &[&str], draft: &[&str]) -> Harness<'static, SettingsApp> {
        use tabs::exclude_preview::{PreviewState, tests as preview};
        let rules = |names: &[&str]| names.iter().map(|n| preview::name(n)).collect::<Vec<_>>();
        let mut config = preview::config(&rules(saved));
        config.general.language = Language::En;
        let mut harness = en_harness(config);
        let app = harness.state_mut();
        app.index_state.preview = PreviewState::with_source(preview::readable_source());
        app.draft.paths.exclude = rules(draft).into();
        app.active_tab = TabId::Index;
        settle(&mut harness);
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);
        settle_counts(&mut harness);
        harness
    }

    /// ワーカーの結果が画面に出るまで進める。
    fn settle_counts(harness: &mut Harness<'static, SettingsApp>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while harness.state().index_state.preview.is_counting() {
            assert!(std::time::Instant::now() < deadline, "数え終わらない");
            std::thread::sleep(std::time::Duration::from_millis(1));
            harness.step();
        }
        settle(harness);
    }

    // 不変条件: 件数が出るのは未保存の除外の行だけで、合計は重なりを二重に数えない。
    #[test]
    fn kittest_only_unsaved_exclusions_show_how_many_entries_they_remove() {
        let tr = Tr(Language::En);
        let harness = counted_harness(&[".git"], &[".git", "cache", "a"]);
        let row = |n: &str| {
            let count = tr.t_params(TrKey::ExcludeCountDrops, &[("n", n)]);
            format!("{}  {count}", tr.t(TrKey::ExcludeKindName))
        };
        harness.get_by_label(&row("201"));
        harness.get_by_label(&row("203"));
        // 保存済みの `.git` の行は種類だけを示す。
        harness.get_by_label(tr.t(TrKey::ExcludeKindName));
        harness.get_by_label(&tr.t_params(
            TrKey::ExcludeUnsavedTotal,
            &[("n", "203"), ("total", "204")],
        ));
    }

    // 不変条件: 件数の多いフォルダのモーダルは、開いた後に縮めたウィンドウにも収まる。
    #[test]
    fn kittest_heavy_folders_fit_a_window_shrunk_after_opening() {
        let tr = Tr(Language::En);
        let mut harness = counted_harness(&[], &[]);
        harness.set_size(egui::vec2(760.0, 560.0));
        settle(&mut harness);
        open_presets_menu(&mut harness);
        harness
            .get_by_label(tr.t(TrKey::BtnOpenHeavyFolders))
            .click();
        settle(&mut harness);
        let window = egui::vec2(520.0, 360.0);
        harness.set_size(window);
        settle(&mut harness);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, window);
        for label in [TrKey::ModalHeavyFolders, TrKey::BtnClose] {
            let rect = harness.get_by_label(tr.t(label)).rect();
            assert!(window.contains_rect(rect), "{rect:?}");
        }
    }

    // 不変条件: 届いた結果は、それを受け取ったフレームで描く（次のフレームは入力まで来ない）。
    #[test]
    fn kittest_counts_are_drawn_in_the_frame_that_receives_them() {
        let tr = Tr(Language::En);
        let mut harness = counted_harness(&[], &[]);
        let rule = tabs::exclude_preview::tests::name("cache");
        harness.state_mut().draft.paths.exclude = vec![rule].into();
        harness.step();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !harness.state().index_state.preview.has_waiting_result() {
            assert!(std::time::Instant::now() < deadline, "数え終わらない");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        harness.step();
        harness.get_by_label(&tr.t_params(
            TrKey::ExcludeUnsavedTotal,
            &[("n", "201"), ("total", "204")],
        ));
    }

    // 不変条件: 数え終わっても、一覧のボタンは動かない（押す直前にずれると、隣を押す）。
    // 日本語の文は最小のウィンドウで折り返しうる。英語の文でも折り返すよう、それより狭くして測る。
    #[test]
    fn kittest_the_list_does_not_move_when_counting_ends() {
        use tabs::exclude_preview::{PreviewState, Source, tests as preview};
        let tr = Tr(Language::En);
        for readable in [true, false] {
            let (release, gate) = std::sync::mpsc::channel::<()>();
            let gate = std::sync::Mutex::new(gate);
            let mut config = preview::config(&[preview::name("other")]);
            config.general.language = Language::En;
            let mut harness = en_harness(config);
            harness.set_size(egui::vec2(400.0, 360.0));
            let app = harness.state_mut();
            app.index_state.preview = PreviewState::with_source(Source {
                load: std::sync::Arc::new(move |basis| {
                    gate.lock().unwrap().recv().ok()?;
                    readable.then(|| preview::preview(basis))
                }),
                ..preview::readable_source()
            });
            app.draft.paths.exclude.push(preview::name("cache"));
            app.active_tab = TabId::Index;
            settle(&mut harness);
            open_sub_tab(&mut harness, IndexSubTab::Exclusions);
            let edit = |h: &Harness<'static, SettingsApp>| {
                h.get_all_by_label(tr.t(TrKey::BtnEdit))
                    .next()
                    .unwrap()
                    .rect()
            };
            assert!(harness.state().index_state.preview.is_counting());
            let before = edit(&harness);
            release.send(()).unwrap();
            settle_counts(&mut harness);
            assert_eq!(edit(&harness), before, "readable: {readable}");
        }
    }

    // 不変条件: 索引を読めないときは理由を示し、除外の追加は今までどおりできる。
    #[test]
    fn kittest_an_unreadable_index_is_explained_and_does_not_block_adding() {
        let tr = Tr(Language::En);
        let mut harness = index_harness();
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);
        settle_counts(&mut harness);
        harness.get_by_label(tr.t(TrKey::ExcludeCountUnavailable));
        open_presets_menu(&mut harness);
        harness
            .get_all_by_label(tr.t(TrKey::BtnAddPreset))
            .next()
            .unwrap()
            .click();
        settle(&mut harness);
        assert!(!harness.state().draft.paths.exclude.is_empty());
    }

    // 不変条件: 件数の多いフォルダは、パスでも名前でも足せて、足したほうだけが押せなくなる。
    #[test]
    fn kittest_heavy_folders_are_added_by_path_or_by_name() {
        let tr = Tr(Language::En);
        let mut harness = counted_harness(&[], &[]);
        open_presets_menu(&mut harness);
        harness
            .get_by_label(tr.t(TrKey::BtnOpenHeavyFolders))
            .click();
        settle(&mut harness);
        harness.get_by_label("C:\\a\\cache");
        let by = |key, n| tr.t_params(key, &[("n", n)]);
        harness.get_by_label(&format!(
            "{}  {}",
            by(TrKey::HeavyFolderByPath, "200"),
            by(TrKey::HeavyFolderByName, "201")
        ));

        harness.get_by_label(tr.t(TrKey::BtnAddByPath)).click();
        settle(&mut harness);
        let path = snotra_core::config::ExcludeRule::Path("C:\\a\\cache".to_string());
        assert_eq!(
            *harness.state().draft.paths.exclude,
            std::slice::from_ref(&path)
        );
        assert!(harness.query_by_label(tr.t(TrKey::BtnAddByPath)).is_none());

        harness.get_by_label(tr.t(TrKey::BtnAddByName)).click();
        settle(&mut harness);
        let name = tabs::exclude_preview::tests::name("cache");
        assert_eq!(*harness.state().draft.paths.exclude, [path, name]);

        harness.get_by_label(tr.t(TrKey::BtnClose)).click();
        settle(&mut harness);
        assert!(harness.query_by_label(tr.t(TrKey::BtnClose)).is_none());
    }

    // 不変条件: 名前で足しても、隣の「パスで追加」は動かない（続けて押すと、足すつもりの無いほうに当たる）。
    #[test]
    fn kittest_adding_by_name_does_not_move_the_other_button() {
        let tr = Tr(Language::En);
        let mut harness = counted_harness(&[], &[]);
        open_presets_menu(&mut harness);
        harness
            .get_by_label(tr.t(TrKey::BtnOpenHeavyFolders))
            .click();
        settle(&mut harness);
        let before = harness.get_by_label(tr.t(TrKey::BtnAddByPath)).rect();
        harness.get_by_label(tr.t(TrKey::BtnAddByName)).click();
        settle(&mut harness);
        assert!(harness.query_by_label(tr.t(TrKey::BtnAddByName)).is_none());
        let after = harness.get_by_label(tr.t(TrKey::BtnAddByPath)).rect();
        assert_eq!(after, before);
    }

    // 不変条件: 読めない除外だけがあるとき、「除外が設定されていません。」と言わない。
    #[test]
    fn kittest_only_unreadable_exclusions_are_not_reported_as_none() {
        let tr = Tr(Language::En);
        let harness = exclusions_harness("['regex:.*']");
        harness.get_by_label(&unreadable_description(1));
        assert!(
            harness
                .query_by_label(tr.t(TrKey::LabelNoExclusions))
                .is_none()
        );
    }

    #[test]
    fn kittest_unreadable_section_is_absent_when_every_exclusion_is_read() {
        let harness = exclusions_harness("[]");
        harness.get_by_label(Tr(Language::En).t(TrKey::LabelNoExclusions));
        assert!(harness.query_by_label(&unreadable_description(0)).is_none());
    }

    // 不変条件: サブタブを押すと、そのサブタブの一覧だけが出る。既定は「対象」。
    #[test]
    fn kittest_index_sub_tabs_switch_lists() {
        let mut harness = en_harness(exclusion_config(&["node_modules"]));
        harness.state_mut().active_tab = TabId::Index;
        settle(&mut harness);
        assert_eq!(harness.state().index_state.sub_tab, IndexSubTab::Targets);
        harness.get_by_label("C:\\Tools");
        assert!(harness.query_by_label("node_modules").is_none());

        open_sub_tab(&mut harness, IndexSubTab::Exclusions);
        harness.get_by_label("node_modules");
        assert!(harness.query_by_label("C:\\Tools").is_none());
    }

    // 不変条件: 絞り込みは大文字小文字を区別せずに行を減らし、件数を「M of N」で示す。
    // 絞り込んだ一覧の行を操作すると、元の一覧の同じ行が変わる（表示位置で引かない）。
    #[test]
    fn kittest_filter_narrows_rows_and_acts_on_the_right_row() {
        let tr = Tr(Language::En);
        let names = ["node_modules", "Code Cache", ".git", "GPUCache"];
        let mut harness = en_harness(exclusion_config(&names));
        harness.state_mut().active_tab = TabId::Index;
        settle(&mut harness);
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);

        let filter = harness.get_by_role(egui::accesskit::Role::TextInput);
        filter.focus();
        filter.type_text("CACHE");
        settle(&mut harness);
        harness
            .get_by_label(&tr.t_params(TrKey::LabelFilterCount, &[("shown", "2"), ("total", "4")]));
        assert!(harness.query_by_label("node_modules").is_none());
        harness.get_by_label("GPUCache");

        // 2 行目（GPUCache。元の一覧では 4 件目）を編集から消す。
        harness
            .get_all_by_label(tr.t(TrKey::BtnEdit))
            .nth(1)
            .unwrap()
            .click();
        settle(&mut harness);
        harness.get_by_label(tr.t(TrKey::BtnDelete)).click();
        settle(&mut harness);

        let left: Vec<String> = harness
            .state()
            .draft
            .paths
            .exclude
            .iter()
            .map(|r| r.value().to_string())
            .collect();
        assert_eq!(left, ["node_modules", "Code Cache", ".git"]);
    }

    // 不変条件: 隠し/システム項目と PATH のチェックはインデックスタブの「オプション」にあり、検索タブには無い。
    #[test]
    fn kittest_index_options_hold_the_index_owned_search_fields() {
        let tr = Tr(Language::En);
        let mut harness = index_harness();
        open_sub_tab(&mut harness, IndexSubTab::Options);
        let before = harness.state().draft.search.show_hidden_system;
        harness
            .get_by_label(tr.t(TrKey::CbShowHiddenSystem))
            .click();
        settle(&mut harness);
        assert_ne!(harness.state().draft.search.show_hidden_system, before);
        harness.get_by_label(tr.t(TrKey::CbIncludePathEnv));

        harness.state_mut().active_tab = TabId::Search;
        settle(&mut harness);
        assert!(
            harness
                .query_by_label(tr.t(TrKey::CbShowHiddenSystem))
                .is_none()
        );
        assert!(
            harness
                .query_by_label(tr.t(TrKey::CbIncludePathEnv))
                .is_none()
        );
    }

    // 不変条件: 対象の行も、長いパスとチップが折り返し、右側のボタンに重ならない（`style::list_item`）。
    #[test]
    fn kittest_long_target_row_does_not_overlap_its_button() {
        let tr = Tr(Language::En);
        let long = format!("C:\\{}", ["averyverylongfoldername"; 30].join("\\"));
        let mut config = en_config();
        config.paths.scan = vec![ScanPath {
            path: long.clone(),
            extensions: (0..30).map(|i| format!(".ext{i}")).collect(),
            include_folders: true,
        }];
        let mut harness = en_harness(config);
        harness.state_mut().active_tab = TabId::Index;
        settle(&mut harness);

        let body = harness.get_by_label(&long).rect();
        let chip = harness.get_by_label(".ext29").rect();
        for button in harness.get_all_by_label(tr.t(TrKey::BtnEdit)) {
            for (what, rect) in [("本文", body), ("チップ", chip)] {
                assert!(
                    !rect.intersects(button.rect()),
                    "{what} {rect:?} がボタン {:?} に重なる",
                    button.rect()
                );
            }
        }
    }

    // 不変条件: 一覧の行の本文は、長くても右側のボタンに重ならない（`style::list_item`）。
    // 行の高さだけは見ていない——本文が何行に折り返されるかは確かめない。
    #[test]
    fn kittest_long_list_item_does_not_overlap_its_button() {
        use snotra_core::exclude::{ExcludeKind, ExcludeRule};
        let tr = Tr(Language::En);
        let long = format!("C:\\{}", ["averyverylongfoldername"; 30].join("\\"));
        let mut config = en_config();
        config.paths.exclude = vec![ExcludeRule::new(ExcludeKind::Path, &long).unwrap()].into();
        let mut harness = en_harness(config);
        harness.state_mut().active_tab = TabId::Index;
        settle(&mut harness);
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);

        let body = harness.get_by_label(&long).rect();
        for button in harness.get_all_by_label(tr.t(TrKey::BtnEdit)) {
            assert!(
                !body.intersects(button.rect()),
                "本文 {body:?} がボタン {:?} に重なる",
                button.rect()
            );
        }
    }

    // 不変条件: モーダルを開いている間の Escape はモーダルだけを閉じ、もう一度押すと設定画面を閉じる。
    #[test]
    fn kittest_escape_closes_the_modal_before_the_window() {
        let press_escape = |harness: &mut Harness<'static, SettingsApp>| {
            harness.key_down(egui::Key::Escape);
            harness.step();
            let close = harness.output().viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close);
            harness.key_up(egui::Key::Escape);
            settle(harness);
            close
        };
        let tr = Tr(Language::En);
        let mut harness = index_harness();
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);
        harness.get_by_label(tr.t(TrKey::BtnAdd)).click();
        settle(&mut harness);
        let input = modal_text_input(&harness);
        input.focus();
        input.type_text("abc");
        settle(&mut harness);
        assert!(
            !harness.state().has_changes(),
            "前提: モーダルの入力は未保存の変更に数えない"
        );

        assert!(
            !press_escape(&mut harness),
            "モーダルを閉じる Escape で設定画面まで閉じた"
        );
        assert!(
            harness
                .query_by_label(tr.t(TrKey::ModalAddExclusion))
                .is_none(),
            "モーダルが残った"
        );
        assert!(
            press_escape(&mut harness),
            "対照: モーダルが無ければ Escape で閉じる"
        );
    }

    // 不変条件: モーダルか入力待ちを閉じた Escape を押し続けても、設定画面は閉じない。
    #[test]
    fn kittest_holding_escape_does_not_close_the_window() {
        let mut modal = index_harness();
        open_sub_tab(&mut modal, IndexSubTab::Exclusions);
        modal
            .get_by_label(Tr(Language::En).t(TrKey::BtnAdd))
            .click();
        settle(&mut modal);

        for (what, mut harness) in [("モーダル", modal), ("入力待ち", capturing_harness())]
        {
            for frame in 0..6 {
                // 離さずに送り続けると、egui が 2 回目以降をキーリピートと数える。
                harness.key_down(egui::Key::Escape);
                harness.step();
                assert!(
                    !harness.output().viewport_output[&egui::ViewportId::ROOT]
                        .commands
                        .contains(&egui::ViewportCommand::Close),
                    "{what}: 押し続けた {frame} フレーム目で設定画面まで閉じた"
                );
            }
        }
    }

    // 不変条件: 除外のモーダルは、読めない値では保存せず閉じない。直せば保存して閉じる。
    #[test]
    fn kittest_exclude_modal_rejects_an_invalid_value() {
        let tr = Tr(Language::En);
        let mut harness = index_harness();
        open_sub_tab(&mut harness, IndexSubTab::Exclusions);

        harness.get_by_label(tr.t(TrKey::BtnAdd)).click();
        settle(&mut harness);
        harness.get_by_label(tr.t(TrKey::ModalAddExclusion));

        // 背後の絞り込み欄も TextInput で、木に残る。モーダルの欄は木の後ろに来る。
        let input = modal_text_input(&harness);
        input.focus();
        input.type_text("a/b");
        settle(&mut harness);
        modal_save(&harness).click();
        settle(&mut harness);

        assert!(harness.state().draft.paths.exclude.is_empty());
        harness.get_by_label(tr.t(TrKey::ModalAddExclusion));
        harness.get_by_label(tr.t(TrKey::ErrExcludeNameSeparator));

        // 名前から区切りを消して保存し直す。
        let input = modal_text_input(&harness);
        input.focus();
        harness.key_press(egui::Key::Backspace);
        harness.key_press(egui::Key::Backspace);
        settle(&mut harness);
        modal_save(&harness).click();
        settle(&mut harness);

        assert_eq!(
            *harness.state().draft.paths.exclude,
            vec![snotra_core::config::ExcludeRule::Name("a".to_string())]
        );
        assert!(
            harness
                .query_by_label(tr.t(TrKey::ModalAddExclusion))
                .is_none()
        );
    }

    // 不変条件: 何も操作しなければ、再描画の要求が止まる（アイドルで描き続けない）。
    // CPU で描くので、止まらないとアイドルでも毎フレーム数 ms の CPU を使い続ける。毎フレーム
    // `send_viewport_cmd` を送ると（送るたびに再描画を要求する）、ここが赤になる。
    #[test]
    fn kittest_idle_stops_requesting_repaints() {
        let mut harness = en_harness(en_config());
        let steps = harness.try_run();
        assert!(
            steps.is_ok(),
            "操作していないのに再描画の要求が止まらない: {steps:?}"
        );
    }

    // 不変条件: General タブの checkbox クリックで draft != saved（dirty）になる。
    #[test]
    fn kittest_checkbox_click_makes_draft_dirty() {
        let mut harness = en_harness(en_config());
        assert!(
            !harness.state().has_changes(),
            "initial state must be clean"
        );

        harness
            .get_by_label(Tr(Language::En).t(TrKey::CbHotkeyToggle))
            .click();
        settle(&mut harness);

        assert!(
            harness.state().has_changes(),
            "clicking the checkbox must make draft != saved (dirty)"
        );
    }

    // 不変条件: Discard ボタンで draft が saved に戻る（編集が破棄される）。
    #[test]
    fn kittest_discard_reverts_draft_to_saved() {
        let mut harness = en_harness(en_config());
        let original_toggle = harness.state().saved.general.hotkey_toggle;

        // 編集して dirty にする（Discard は has_changes() で有効化されるため先に編集）。
        harness
            .get_by_label(Tr(Language::En).t(TrKey::CbHotkeyToggle))
            .click();
        settle(&mut harness);
        assert!(harness.state().has_changes());
        assert_ne!(harness.state().draft.general.hotkey_toggle, original_toggle);

        // Discard → draft = saved.clone()。
        harness
            .get_by_label(Tr(Language::En).t(TrKey::BtnDiscard))
            .click();
        settle(&mut harness);

        assert!(
            !harness.state().has_changes(),
            "discard must clear dirty state"
        );
        assert_eq!(
            harness.state().draft.general.hotkey_toggle,
            original_toggle,
            "discard must revert the edited field"
        );
    }

    /// 既定と 1 フィールドだけ違う設定（リセットで差分が生まれる）。
    fn non_default_config() -> Config {
        let mut config = en_config();
        config.general.hotkey_toggle = !Config::normalized_default().general.hotkey_toggle;
        config
    }

    // 不変条件: Reset to default は二段階押しである（SPEC.md §7.3）。初回クリックは確認の文言に
    // 変えるだけで、再クリックで draft が normalized_default になる。保存はしないので dirty になる。
    #[test]
    fn kittest_reset_to_default_needs_a_second_click() {
        let mut harness = en_harness(non_default_config());
        let saved = harness.state().saved.clone();
        let tr = Tr(Language::En);

        harness.get_by_label(tr.t(TrKey::BtnResetDefault)).click();
        settle(&mut harness);
        assert_eq!(
            harness.state().draft,
            saved,
            "the first click must not reset"
        );
        assert!(
            harness
                .query_by_label(tr.t(TrKey::BtnResetDefault))
                .is_none(),
            "the button must ask for confirmation"
        );

        harness
            .get_by_label(tr.t(TrKey::BtnResetDefaultConfirm))
            .click();
        settle(&mut harness);
        assert_eq!(harness.state().draft, Config::normalized_default());
        assert_eq!(harness.state().saved, saved, "reset must not save");
        assert!(harness.state().has_changes());
        // 既定の言語は OS に依存するので、実行後のラベルはアプリの `tr` で引く。
        let label = harness.state().tr.t(TrKey::BtnResetDefault);
        assert!(harness.query_by_label(label).is_some());
    }

    // 不変条件: 確認は 3 秒で解け、操作が無くても表示が戻る。その間、描き続けない。
    #[test]
    fn kittest_reset_confirm_expires_without_input() {
        let mut harness = en_harness(non_default_config());
        let saved = harness.state().saved.clone();
        let tr = Tr(Language::En);

        harness.get_by_label(tr.t(TrKey::BtnResetDefault)).click();
        let steps = harness.try_run();
        assert!(steps.is_ok(), "確認中に描き続けている: {steps:?}");
        assert!(
            harness
                .query_by_label(tr.t(TrKey::BtnResetDefaultConfirm))
                .is_some()
        );
        // `step()` は予約が無くてもフレームを回すので、起こす予約があることは別に見る。
        let delay = harness.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(
            delay <= std::time::Duration::from_secs_f64(RESET_CONFIRM_SECS),
            "確認を解くフレームが予約されていない: {delay:?}"
        );

        // 3 秒後に起きた最初のフレームで戻ること。フレームを重ねると、1 つ遅れて戻る欠陥を見逃す。
        // 秒数は SPEC.md §7.3 の値を直に書く（定数を参照すると、定数の誤りが緑になる）。
        let now = harness.ctx.input(|i| i.time);
        harness.input_mut().time = Some(now + 3.0);
        harness.step();
        assert!(
            harness
                .query_by_label(tr.t(TrKey::BtnResetDefault))
                .is_some(),
            "the confirmation must expire in the first frame after 3 seconds"
        );
        harness.get_by_label(tr.t(TrKey::BtnResetDefault)).click();
        settle(&mut harness);
        assert_eq!(
            harness.state().draft,
            saved,
            "a click after the confirmation expired must count as the first one"
        );
    }

    // 不変条件: キーの押しっぱなしは再クリックに数えない。egui はフォーカス中の Enter / Space を
    // クリックとして扱い、キーリピートもそこに含める。
    #[test]
    fn kittest_holding_a_key_does_not_confirm_reset() {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let mut harness = en_harness(non_default_config());
            let saved = harness.state().saved.clone();
            let tr = Tr(Language::En);

            harness.get_by_label(tr.t(TrKey::BtnResetDefault)).focus();
            harness.step();
            for _ in 0..4 {
                harness.key_down(key);
                harness.step();
            }
            assert_eq!(
                harness.state().draft,
                saved,
                "{key:?}: holding must not reset"
            );
            assert!(
                harness
                    .query_by_label(tr.t(TrKey::BtnResetDefaultConfirm))
                    .is_some(),
                "{key:?}: the first press must ask for confirmation"
            );

            harness.key_up(key);
            harness.step();
            harness.key_down(key);
            harness.step();
            assert_eq!(
                harness.state().draft,
                Config::normalized_default(),
                "{key:?}: a second press must reset"
            );
        }
    }

    // 不変条件: Save ボタンでバリデーションエラーがあると、ステータスにエラーが出て
    // saved は更新されない（不正な draft を disk に書かない）。Save→validate 経路の UI wiring。
    #[test]
    fn kittest_save_with_validation_error_keeps_saved() {
        let mut harness = en_harness(en_config());
        let saved_before = harness.state().saved.clone();

        // draft を「dirty かつ不正」にする（UI の DragValue で不正値まで駆動するのは煩雑なため
        // 中間状態を直接構築。テストが検証するのは Save ボタン→save()→validate 分岐の wiring）。
        // window_width を最小未満にすると ConfigError::WindowWidthTooSmall になる。
        harness.state_mut().draft.appearance.window_width = 1;
        assert!(
            harness.state().has_changes(),
            "draft must be dirty so Save is enabled"
        );

        harness
            .get_by_label(Tr(Language::En).t(TrKey::BtnSave))
            .click();
        settle(&mut harness);

        assert!(
            !harness.state().status.is_empty(),
            "validation error must surface a status message"
        );
        assert_eq!(
            harness.state().saved,
            saved_before,
            "saved must not be updated when validation fails"
        );
    }

    /// 同じ矩形のウィジェットの id がフレーム間で変わったら、egui に赤枠を描かせる（#456）。
    ///
    /// egui の既定では描かれない（#1689）。`Style::debug` は `debug_assertions` のときだけある。
    #[cfg(debug_assertions)]
    fn enable_id_change_warning(ctx: &egui::Context) {
        ctx.all_styles_mut(|style| style.debug.warn_if_rect_changes_id = true);
    }

    /// 直前のフレームで egui が描いた警告の赤枠の数。
    ///
    /// `warn_if_rect_changes_id` は `Color32::RED` を直に使う。ID の重複の警告（`check_for_id_clash`）の
    /// 枠も `error_fg_color`（既定で同じ赤）なので、あわせて数える。
    #[cfg(debug_assertions)]
    fn red_error_rects<S>(harness: &Harness<'_, S>) -> usize {
        assert!(
            harness.ctx.global_style().debug.warn_if_rect_changes_id,
            "call enable_id_change_warning first: without it a shifted id is never drawn"
        );
        harness
            .output()
            .shapes
            .iter()
            .filter(|cs| {
                matches!(&cs.shape, egui::Shape::Rect(r) if r.stroke.color == egui::Color32::RED)
            })
            .count()
    }

    // `red_error_rects` が 0 件を返すことを根拠にするテストの対照。egui の判定や枠の色が変わって
    // 警告が見えなくなると、そのテストは id の変化を緑のまま見逃す（#1689）。
    #[cfg(debug_assertions)]
    #[test]
    fn kittest_shifted_widget_id_draws_red_rect() {
        let mut h = Harness::builder().build_ui_state(
            |ui, show_prefix: &mut bool| {
                ui.horizontal(|ui| {
                    if *show_prefix {
                        ui.label("prefix");
                        ui.separator();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let _ = ui.button("action");
                    });
                });
            },
            true,
        );
        enable_id_change_warning(&h.ctx);
        h.step();
        assert_eq!(red_error_rects(&h), 0, "a stable frame must not warn");

        *h.state_mut() = false;
        h.step();
        assert!(
            red_error_rects(&h) > 0,
            "egui must draw the warning when a widget id shifts in place"
        );
    }

    // 不変条件: 「破棄」クリックの遷移フレームで、ボタンの id が変わらないこと（#456）。
    //
    // 破棄で dirty が解消するとフッターの status ラベル（「未保存の変更があります」）が消え、
    // 前置ウィジェット数が変わる。アクションボタン群を RTL（右寄せ・矩形固定）で並べているため、
    // 明示 id を与えないと配下ボタンの auto-id がフレーム間で変化し「同矩形・別 id」警告が出る。
    // ボタン群コンテナの明示 id（`UiBuilder::scope_id`）がこれを防ぐことを保証する。
    //
    // `.click()` は press+release を 1 step 内で処理し過渡フレームを潰すため、
    // ポインタイベントを `_step` 単位で個別に送り、各フレームで警告矩形 0 件を確認する。
    #[cfg(debug_assertions)]
    #[test]
    fn kittest_discard_no_rect_id_instability_warning() {
        let mut h = en_harness(en_config());
        enable_id_change_warning(&h.ctx);
        h.set_size(egui::vec2(760.0, 560.0));

        // dirty 化（status ラベルが出る = フッターの前置ウィジェットが増える）
        h.get_by_label(Tr(Language::En).t(TrKey::CbHotkeyToggle))
            .click();
        settle(&mut h);
        assert!(h.state().has_changes());

        let center = h
            .get_by_label(Tr(Language::En).t(TrKey::BtnDiscard))
            .rect()
            .center();
        let button = |pressed: bool| egui::Event::PointerButton {
            pos: center,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        // hover → press → hold → release → 遷移直後（修正前はここで赤枠が出る）→ +1
        let sequence = [
            Some(egui::Event::PointerMoved(center)),
            Some(button(true)),
            None, // hold
            Some(button(false)),
            None, // 遷移フレーム
            None, // 遷移+1
        ];
        for (i, ev) in sequence.into_iter().enumerate() {
            if let Some(ev) = ev {
                h.event(ev);
            }
            h.step();
            assert_eq!(
                red_error_rects(&h),
                0,
                "discard 遷移フレーム{i}で egui の id 不安定性警告（赤枠）が出た（#456 回帰）"
            );
        }
        assert!(
            !h.state().has_changes(),
            "discard で dirty が解消しているはず"
        );
    }

    // ピン留めテスト（issue #438）: i18n テーブル駆動化のリファクタで `config_error_message` の
    // 出力文字列がバイト単位で不変であることを保証する。ConfigError 全12 variant × ja/en。
    fn tr_ja() -> Tr {
        Tr(Language::Ja)
    }

    fn tr_en() -> Tr {
        Tr(Language::En)
    }

    #[test]
    fn config_error_message_hotkey_modifier_empty() {
        assert_eq!(
            config_error_message(&ConfigError::HotkeyModifierEmpty, &tr_ja()),
            "ホットキーの修飾キーが未設定です"
        );
        assert_eq!(
            config_error_message(&ConfigError::HotkeyModifierEmpty, &tr_en()),
            "Hotkey modifier is not set"
        );
    }

    #[test]
    fn config_error_message_hotkey_unknown_modifier() {
        let error = ConfigError::HotkeyUnknownModifier {
            modifier: "Hyper".to_string(),
        };
        assert_eq!(
            config_error_message(&error, &tr_ja()),
            "ホットキーの修飾キー Hyper は使用できません"
        );
        assert_eq!(
            config_error_message(&error, &tr_en()),
            "Hotkey modifier Hyper is not supported"
        );
    }

    #[test]
    fn config_error_message_hotkey_key_empty() {
        assert_eq!(
            config_error_message(&ConfigError::HotkeyKeyEmpty, &tr_ja()),
            "ホットキーのキーが未設定です"
        );
        assert_eq!(
            config_error_message(&ConfigError::HotkeyKeyEmpty, &tr_en()),
            "Hotkey key is not set"
        );
    }

    #[test]
    fn config_error_message_hotkey_unsupported_key() {
        let error = ConfigError::HotkeyUnsupportedKey {
            key: "F13".to_string(),
        };
        assert_eq!(
            config_error_message(&error, &tr_ja()),
            "ホットキーのキー F13 は使用できません"
        );
        assert_eq!(
            config_error_message(&error, &tr_en()),
            "Hotkey key F13 is not supported"
        );
    }

    #[test]
    fn config_error_message_hotkey_system_conflict() {
        let err = ConfigError::HotkeySystemConflict {
            modifier: "Alt".to_string(),
            key: "Space".to_string(),
        };
        assert_eq!(
            config_error_message(&err, &tr_ja()),
            "Alt+Space はシステムショートカットと競合します"
        );
        assert_eq!(
            config_error_message(&err, &tr_en()),
            "Alt+Space conflicts with a system shortcut"
        );
    }

    #[test]
    fn config_error_message_visible_rows_zero() {
        assert_eq!(
            config_error_message(&ConfigError::VisibleRowsZero, &tr_ja()),
            "最大表示件数は1以上にしてください"
        );
        assert_eq!(
            config_error_message(&ConfigError::VisibleRowsZero, &tr_en()),
            "Max results must be at least 1"
        );
    }

    #[test]
    fn config_error_message_window_width_too_small() {
        let err = ConfigError::WindowWidthTooSmall(150);
        assert_eq!(
            config_error_message(&err, &tr_ja()),
            "150 は小さすぎます（200以上）"
        );
        assert_eq!(
            config_error_message(&err, &tr_en()),
            "150 is too small (min 200)"
        );
    }

    #[test]
    fn config_error_message_fuzzy_cap_ratio_out_of_range() {
        let err = ConfigError::FuzzyCapRatioOutOfRange { value: 1.5 };
        assert_eq!(
            config_error_message(&err, &tr_ja()),
            "1.5 は 0.0〜1.0 の範囲にしてください"
        );
        assert_eq!(
            config_error_message(&err, &tr_en()),
            "1.5 must be between 0.0 and 1.0"
        );
    }

    #[test]
    fn config_error_message_scan_path_empty() {
        let err = ConfigError::ScanPathEmpty { index: 0 };
        assert_eq!(config_error_message(&err, &tr_ja()), "1のパスが空です");
        assert_eq!(config_error_message(&err, &tr_en()), "1 path is empty");
    }

    #[test]
    fn config_error_message_instant_command_prefix_empty() {
        assert_eq!(
            config_error_message(&ConfigError::InstantCommandPrefixEmpty, &tr_ja()),
            "インスタントコマンドのプレフィックスが空です"
        );
        assert_eq!(
            config_error_message(&ConfigError::InstantCommandPrefixEmpty, &tr_en()),
            "Instant command prefix is empty"
        );
    }

    #[test]
    fn config_error_message_instant_command_prefix_slash() {
        assert_eq!(
            config_error_message(&ConfigError::InstantCommandPrefixSlash, &tr_ja()),
            "プレフィックスに / は使用できません（スラッシュコマンドと競合）"
        );
        assert_eq!(
            config_error_message(&ConfigError::InstantCommandPrefixSlash, &tr_en()),
            "Prefix cannot be / (conflicts with slash commands)"
        );
    }

    #[test]
    fn config_error_message_instant_command_duplicate_name() {
        let err = ConfigError::InstantCommandDuplicateName {
            name: "g".to_string(),
        };
        assert_eq!(
            config_error_message(&err, &tr_ja()),
            "g はコマンド名が重複しています"
        );
        assert_eq!(
            config_error_message(&err, &tr_en()),
            "g has a duplicate command name"
        );
    }

    #[test]
    fn config_error_message_instant_command_unknown_modifier() {
        let err = ConfigError::InstantCommandUnknownModifier {
            name: "g".to_string(),
            modifier: "xyz".to_string(),
        };
        assert_eq!(
            config_error_message(&err, &tr_ja()),
            "g: 不明な修飾子「xyz」が含まれています"
        );
        assert_eq!(
            config_error_message(&err, &tr_en()),
            "g: contains unknown modifier \"xyz\""
        );
    }

    #[test]
    fn config_error_message_migemo_min_chars_zero() {
        assert_eq!(
            config_error_message(&ConfigError::MigemoMinCharsZero, &tr_ja()),
            "migemo 最小文字数は 1 以上である必要があります"
        );
        assert_eq!(
            config_error_message(&ConfigError::MigemoMinCharsZero, &tr_en()),
            "Migemo min chars must be at least 1"
        );
    }

    /// 新しい `Context` に配色を当て、`system_themes` の順に OS のテーマを流して、各フレームの
    /// `Ui` が見る配色を返す。
    ///
    /// **`egui_kittest` の `Harness` を既定のまま使わない**——テーマを `Dark` に固定するので、OS の
    /// テーマを流しても切り替わらず、片方の style にだけ書く形でも緑になる。
    fn visuals_under(system_themes: &[Option<egui::Theme>]) -> Vec<egui::Visuals> {
        let ctx = egui::Context::default();
        apply_win11_theme(&ctx);
        system_themes
            .iter()
            .map(|&system_theme| {
                let input = egui::RawInput {
                    system_theme,
                    ..Default::default()
                };
                let mut seen = None;
                let mut output = ctx.run_ui(input, |ui| seen = Some(ui.visuals().clone()));
                output.textures_delta.clear();
                seen.expect("1 フレーム描いた")
            })
            .collect()
    }

    /// 配色は、OS のテーマがどちらでも最初のフレームから効き、途中で変わっても変わらない（#1690）。
    #[test]
    fn win11_theme_applies_under_either_system_theme() {
        use egui::Theme::{Dark, Light};
        for order in [
            [None, Some(Light), Some(Dark)],
            [Some(Light), Some(Dark), Some(Light)],
            [Some(Dark), Some(Light), Some(Dark)],
        ] {
            let frames = visuals_under(&order);
            for (visuals, theme) in frames.iter().zip(order) {
                assert_eq!(
                    visuals.panel_fill, CONTENT_BG,
                    "背景: {theme:?} / {order:?}"
                );
                assert_eq!(
                    visuals.hyperlink_color, ACCENT,
                    "リンク: {theme:?} / {order:?}"
                );
                assert_eq!(
                    visuals.widgets.inactive.bg_fill, WIDGET_BG,
                    "ウィジェットの塗り: {theme:?} / {order:?}"
                );
                assert_eq!(visuals, &frames[0], "ほかの色: {theme:?} / {order:?}");
            }
        }
    }

    /// 選択中の項目（サブタブ・一覧）の文字が、選択の塗りの上で読める（WCAG 1.4.3 の 4.5:1）。
    #[test]
    fn selected_item_text_is_readable() {
        let visuals = &visuals_under(&[None])[0];
        let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
        let under = CONTENT_BG.blend(visuals.selection.bg_fill);
        let ratio = snotra_core::config::contrast::contrast_ratio(
            rgb(visuals.selection.stroke.color),
            rgb(under),
        );
        assert!(ratio >= 4.5, "比 {ratio:.2}");
        assert_ne!(under, CONTENT_BG, "選択の塗りが背景と同じ色になっている");
    }
}
