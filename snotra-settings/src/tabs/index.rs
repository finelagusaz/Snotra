//! インデックス設定タブ（サブタブ「対象／除外／オプション」。対象と除外の絞り込み・追加/編集/削除、
//! 読めない除外の表示、よく使う除外の候補のメニュー、件数の多いフォルダのモーダル、`search` のうち索引の条件である項目の編集）。

use snotra_core::config::{Config, ExcludeKind, ExcludeRule, ScanPath, SearchConfig};
use snotra_core::exclude::{
    ExcludePreset, ExcludePresetId, ExcludeRuleError, contains_rule, exclude_presets,
    missing_preset_rules,
};
use snotra_core::indexer::HeavyFolder;

use crate::i18n::{Tr, TrKey};
use crate::style;
use crate::tabs::common::{self, ModalState, PickerState};
use crate::tabs::exclude_preview::{Count, PreviewState, countable_preset, group_digits};

pub struct IndexTabState {
    pub picker: PickerState,
    modal: ModalState<ScanPathFields>,
    /// 索引の最終構築日時（UNIX 秒）。**タブ状態の生成時（設定アプリ起動時・
    /// Reset to default 時）に 1 回だけ取得し、毎フレームは再取得しない**
    /// （`snotra-settings/CLAUDE.md`「フレームごとの重い処理を避ける」規約——
    /// `index_built_at_in` は `index.bin` を毎回開いて読む I/O を伴う）。
    ///
    /// **帰結**: 設定アプリを開いたまま裏で索引が再構築されても、この表示は
    /// 更新されない。取得し直すには設定アプリを再起動する（または
    /// Reset to default を経由する）必要がある。最終構築日時は目安表示であり、
    /// この古さは許容する（brief の要求は「いつ更新したか分かる」ことであり、
    /// リアルタイム追従ではない）。
    built_at: Option<u64>,
    exclude_modal: ModalState<ExcludeFields>,
    /// 開いているサブタブ。UI だけの状態で、`Config` に入れない（保存しない）。
    pub(crate) sub_tab: IndexSubTab,
    /// 対象の一覧の絞り込み文字列（UI だけの状態）。
    scan_filter: String,
    /// 除外の一覧の絞り込み文字列（UI だけの状態）。
    exclude_filter: String,
    /// 除外が外す件数。
    pub(crate) preview: PreviewState,
    heavy_open: bool,
}

impl IndexTabState {
    pub fn new() -> Self {
        Self {
            picker: PickerState::default(),
            modal: ModalState::default(),
            exclude_modal: ModalState::default(),
            built_at: Config::config_dir()
                .and_then(|dir| snotra_core::indexer::index_built_at_in(&dir)),
            // 初回起動はインデックスタブで開き、対象を確かめさせる（SPEC.md §3.3）。既定を「対象」に置く。
            sub_tab: IndexSubTab::Targets,
            scan_filter: String::new(),
            exclude_filter: String::new(),
            preview: PreviewState::default(),
            heavy_open: false,
        }
    }
}

/// インデックスタブの中の切り替え。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum IndexSubTab {
    Targets,
    Exclusions,
    Options,
}

/// スキャンパスモーダルのタブ固有編集フィールド。
#[derive(Default)]
struct ScanPathFields {
    path: String,
    extensions: String,
    include_folders: bool,
}

impl ScanPathFields {
    fn from_scan(scan: &ScanPath) -> Self {
        Self {
            path: scan.path.clone(),
            extensions: scan.extensions.join(", "),
            include_folders: scan.include_folders,
        }
    }
}

/// 除外モーダルのタブ固有編集フィールド。`error` は保存を試みて弾かれた理由（モーダルは閉じない）。
struct ExcludeFields {
    kind: ExcludeKind,
    value: String,
    error: Option<TrKey>,
}

impl Default for ExcludeFields {
    fn default() -> Self {
        Self {
            kind: ExcludeKind::Name,
            value: String::new(),
            error: None,
        }
    }
}

impl ExcludeFields {
    fn from_rule(rule: &ExcludeRule) -> Self {
        Self {
            kind: rule.kind(),
            value: rule.value().to_string(),
            error: None,
        }
    }
}

fn exclude_kind_label(kind: ExcludeKind) -> TrKey {
    match kind {
        ExcludeKind::Name => TrKey::ExcludeKindName,
        ExcludeKind::Path => TrKey::ExcludeKindPath,
    }
}

fn exclude_value_label(kind: ExcludeKind) -> TrKey {
    match kind {
        ExcludeKind::Name => TrKey::LabelExcludeFolderName,
        ExcludeKind::Path => TrKey::LabelExcludePath,
    }
}

/// 空の値のエラーは、入力欄のラベル（`exclude_value_label`）と同じ語で言うので、種類で分ける。
fn exclude_error_label(error: ExcludeRuleError, kind: ExcludeKind) -> TrKey {
    match error {
        ExcludeRuleError::UnknownKind => TrKey::ErrExcludeUnknownKind,
        ExcludeRuleError::Empty => match kind {
            ExcludeKind::Name => TrKey::ErrExcludeEmptyName,
            ExcludeKind::Path => TrKey::ErrExcludeEmptyPath,
        },
        ExcludeRuleError::NameHasSeparator => TrKey::ErrExcludeNameSeparator,
        ExcludeRuleError::PathVerbatim => TrKey::ErrExcludePathVerbatim,
        ExcludeRuleError::PathNotAbsolute => TrKey::ErrExcludePathNotAbsolute,
        ExcludeRuleError::PathDotSegment => TrKey::ErrExcludePathDotSegment,
        ExcludeRuleError::NameIsDot => TrKey::ErrExcludeNameIsDot,
    }
}

/// 読めない除外の理由。読める文字列なら `None`。
///
/// 直せるのは `config.toml` だけなので、入力や選び直しを促すモーダルの文（[`exclude_error_label`]）は使わない。
fn unreadable_reason(raw: &str) -> Option<TrKey> {
    let key = match ExcludeRule::parse(raw).err()? {
        ExcludeRuleError::UnknownKind => TrKey::ErrExcludeUnknownKind,
        ExcludeRuleError::Empty => TrKey::UnreadableExcludeEmpty,
        ExcludeRuleError::NameHasSeparator => TrKey::UnreadableExcludeNameSeparator,
        ExcludeRuleError::NameIsDot => TrKey::UnreadableExcludeNameIsDot,
        ExcludeRuleError::PathVerbatim => TrKey::UnreadableExcludePathVerbatim,
        ExcludeRuleError::PathNotAbsolute => TrKey::UnreadableExcludePathNotAbsolute,
        ExcludeRuleError::PathDotSegment => TrKey::ErrExcludePathDotSegment,
    };
    Some(key)
}

fn exclude_preset_label(id: ExcludePresetId) -> TrKey {
    match id {
        ExcludePresetId::VersionControl => TrKey::ExcludePresetVersionControl,
        ExcludePresetId::NodeModules => TrKey::ExcludePresetNodeModules,
        ExcludePresetId::PythonCache => TrKey::ExcludePresetPythonCache,
        ExcludePresetId::ChromiumCache => TrKey::ExcludePresetChromiumCache,
        ExcludePresetId::Temp => TrKey::ExcludePresetTemp,
        ExcludePresetId::WindowsUpdateTemp => TrKey::ExcludePresetWindowsUpdateTemp,
    }
}

/// モーダルの入力を除外にする。読めない値と、編集中の行を除いて照合キーが同じ除外がある値は弾く。
fn exclude_from_fields(
    current: &[ExcludeRule],
    editing: Option<usize>,
    fields: &ExcludeFields,
) -> Result<ExcludeRule, TrKey> {
    let rule = ExcludeRule::new(fields.kind, &fields.value)
        .map_err(|error| exclude_error_label(error, fields.kind))?;
    let others: Vec<ExcludeRule> = current
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != editing)
        .map(|(_, r)| r.clone())
        .collect();
    if contains_rule(&others, &rule) {
        return Err(TrKey::ErrExcludeDuplicate);
    }
    Ok(rule)
}

/// UNIX 秒をローカル時刻の「YYYY-MM-DD HH:MM」へ整形する。
///
/// **`Local::now()` を内部で呼ばない。** 時間帯と実行時刻でテストが揺れるため、
/// 変換済みの `DateTime<Local>` を受け取る（`snotra_core::instant` の `format_date`
/// と同じ形）。秒は落とす——ユーザーが知りたいのは「いつ更新したか」であって、
/// 秒の精度は要らない。
fn format_built_at(dt: &chrono::DateTime<chrono::Local>) -> String {
    dt.format("%Y-%m-%d %H:%M").to_string()
}

/// 表示する文字列を決める。**不在・読めない・壊れているを区別しない**——
/// ユーザーにとってはどれも「まだ構築していない」と同じである。
///
/// 壊れている経路は 2 段ある。**`secs` が `i64` に収まらない**（`u64::MAX` 近辺）場合と、
/// **`i64` には収まるが chrono の表現可能範囲を超える**場合で、それぞれ別の関数
/// （`i64::try_from` と `timestamp_opt(...).single()`）が `None`/`Err` を返す。
/// `secs as i64` の `as` キャストは two's complement で wrap し
/// （`u64::MAX as i64 == -1` は有効なタイムスタンプになる）壊れたファイルへ
/// もっともらしい誤った日付を表示してしまうため使わない。
fn built_at_text(built_at: Option<u64>, tr: &Tr) -> String {
    use chrono::TimeZone;
    let Some(secs) = built_at else {
        return tr.t(TrKey::LabelIndexNotBuilt).to_string();
    };
    let Ok(secs) = i64::try_from(secs) else {
        return tr.t(TrKey::LabelIndexNotBuilt).to_string();
    };
    match chrono::Local.timestamp_opt(secs, 0).single() {
        Some(dt) => format_built_at(&dt),
        // 範囲外の値（壊れたファイル）も「未構築」にする。
        None => tr.t(TrKey::LabelIndexNotBuilt).to_string(),
    }
}

fn parse_extensions(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// `items` のうち、`key` が `query` を含むものの元の添字を、元の順で返す。
///
/// 大文字小文字を区別しない部分一致で、`query` の前後の空白は無視する。空なら全件。
/// 一覧を探す補助であって除外の照合ではないので、`snotra_core::query::lower_composed` の NFC の扱いは要らない
/// （同関数は `snotra-core` の外へ出していない）。**返すのは元の添字である**——行の編集・削除は
/// この添字で `config.paths.*` を引く。絞り込んだ一覧の位置を使うと、別の行を変える。
pub(crate) fn filtered_indices<T>(
    items: &[T],
    query: &str,
    key: impl Fn(&T) -> &str,
) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| query.is_empty() || key(item).to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect()
}

/// `search` のうち、インデックスタブの「オプション」で編集するフィールドを `src` から `dst` へ写す。
///
/// **インデックスタブが持つ `search` のフィールドの一覧の正本**である。ダーティ点の 2 関数
/// （[`index_owned_search_differs`]・[`search_differs_outside_index`]）はどちらもこれを通すので、
/// 一覧を変えるのはここだけでよい。
fn adopt_index_owned_search(dst: &mut SearchConfig, src: &SearchConfig) {
    dst.show_hidden_system = src.show_hidden_system;
    dst.include_path_env = src.include_path_env;
}

/// インデックスタブが編集する `search` のフィールドに差があるか（インデックスタブのダーティ点）。
pub(crate) fn index_owned_search_differs(draft: &Config, saved: &Config) -> bool {
    let mut only_owned = saved.search.clone();
    adopt_index_owned_search(&mut only_owned, &draft.search);
    only_owned != saved.search
}

/// インデックスタブが編集するフィールドを除いた `search` に差があるか（検索タブのダーティ点）。
///
/// 複製のそのフィールドを `saved` に揃えてから比べる。フィールドを並べて比べると、`search` に
/// 足したフィールドが黙ってどのタブの点からも落ちる。
pub(crate) fn search_differs_outside_index(draft: &Config, saved: &Config) -> bool {
    let mut without_owned = draft.search.clone();
    adopt_index_owned_search(&mut without_owned, &saved.search);
    without_owned != saved.search
}

pub fn ui(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    config: &mut Config,
    saved: &Config,
    state: &mut IndexTabState,
    tr: &Tr,
) {
    if state.sub_tab == IndexSubTab::Exclusions {
        state.preview.poll(ctx, &config.paths.exclude, saved);
    }
    // サブタブにかかわらず毎フレーム受け取る（フォルダ選択の結果はモーダルのパス欄へ入る）。
    if let Some(Some(path)) = state.picker.poll() {
        state.modal.fields.path = path.display().to_string();
    }

    ui.horizontal_wrapped(|ui| {
        let targets = config.paths.scan.len().to_string();
        let exclusions = config.paths.exclude.len().to_string();
        style::sub_tabs(
            ui,
            &mut state.sub_tab,
            &[
                (
                    IndexSubTab::Targets,
                    tr.t_params(TrKey::SubTabTargets, &[("n", &targets)]),
                ),
                (
                    IndexSubTab::Exclusions,
                    tr.t_params(TrKey::SubTabExclusions, &[("n", &exclusions)]),
                ),
                (IndexSubTab::Options, tr.t(TrKey::SubTabOptions).to_string()),
            ],
        );
        // **索引がいつのものかを示すだけである。** 再構築のボタンは置かない——
        // 設定アプリは別プロセスで、本体との通信路は config.toml と config_watcher
        // しかない（ボタンは通信路の新設を要する・ADR-rescan-explicit-only）。
        // `built_at` は毎フレーム取得しない（`IndexTabState::new` のドキュメント参照）。
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            style::hint(
                ui,
                &format!(
                    "{} {}",
                    tr.t(TrKey::LabelIndexLastBuilt),
                    built_at_text(state.built_at, tr)
                ),
            );
        });
    });
    ui.add_space(style::SPACE_GROUP);

    // サブタブごとに id を分け、スクロール位置を分け合わない。
    ui.push_id(state.sub_tab, |ui| match state.sub_tab {
        IndexSubTab::Targets => targets_view(ui, config, state, tr),
        IndexSubTab::Exclusions => exclusions_view(ui, config, saved, state, tr),
        IndexSubTab::Options => options_view(ui, config, tr),
    });

    if state.modal.open {
        show_modal(ctx, config, state, tr);
    }
    if state.exclude_modal.open {
        show_exclude_modal(ctx, config, state, tr);
    }
    if state.heavy_open {
        show_heavy_modal(ctx, config, state, tr);
    }
}

/// 一覧の上の並び: 絞り込み欄・件数・右寄せの操作。
fn list_toolbar(
    ui: &mut egui::Ui,
    filter_id: &str,
    filter: &mut String,
    shown: usize,
    total: usize,
    tr: &Tr,
    actions: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        style::filter_field(ui, filter_id, filter, tr.t(TrKey::HintFilter));
        style::hint(
            ui,
            &tr.t_params(
                TrKey::LabelFilterCount,
                &[("shown", &shown.to_string()), ("total", &total.to_string())],
            ),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), actions);
    });
    ui.add_space(style::SPACE_HINT);
}

/// 0 件のときの文言。そもそも無いのと、絞り込みで 0 件になったのとを分ける。
fn empty_hint(ui: &mut egui::Ui, total: usize, none_key: TrKey, tr: &Tr) {
    let key = if total == 0 {
        none_key
    } else {
        TrKey::LabelNoFilterMatch
    };
    style::hint(ui, tr.t(key));
}

fn targets_view(ui: &mut egui::Ui, config: &Config, state: &mut IndexTabState, tr: &Tr) {
    let scan = &config.paths.scan;
    let indices = filtered_indices(scan, &state.scan_filter, |s| s.path.as_str());
    let mut action: Option<ListAction> = None;
    list_toolbar(
        ui,
        "index_scan_filter",
        &mut state.scan_filter,
        indices.len(),
        scan.len(),
        tr,
        |ui| {
            if ui.button(tr.t(TrKey::BtnAdd)).clicked() {
                action = Some(ListAction::OpenCreate);
            }
        },
    );

    style::tab_scroll_area(ui, |ui| {
        if indices.is_empty() {
            empty_hint(ui, scan.len(), TrKey::LabelNoScanPaths, tr);
        }
        for &i in &indices {
            let target = &scan[i];
            // 行ごとに元の添字で id を分ける（どの行も同じラベルの「編集」ボタンを持つ）。
            ui.push_id(("scan_row", i), |ui| {
                style::list_item(
                    ui,
                    |ui| {
                        ui.label(&target.path);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = style::SPACE_HINT;
                            for extension in &target.extensions {
                                style::chip(ui, extension);
                            }
                            if target.include_folders {
                                style::chip(ui, tr.t(TrKey::ChipIncludeFolders));
                            }
                        });
                    },
                    |ui| {
                        if ui.button(tr.t(TrKey::BtnEdit)).clicked() {
                            action = Some(ListAction::Edit(i));
                        }
                    },
                );
            });
        }
    });

    match action {
        Some(ListAction::OpenCreate) => state.modal.open_create(),
        Some(ListAction::Edit(i)) => {
            let fields = ScanPathFields::from_scan(&scan[i]);
            state.modal.open_edit(i, fields);
        }
        None => {}
    }
}

fn exclusions_view(
    ui: &mut egui::Ui,
    config: &mut Config,
    saved: &Config,
    state: &mut IndexTabState,
    tr: &Tr,
) {
    let indices = filtered_indices(
        config.paths.exclude.as_slice(),
        &state.exclude_filter,
        |r| r.value(),
    );
    let total = config.paths.exclude.len();
    let mut action: Option<ListAction> = None;
    let mut to_add: Vec<ExcludeRule> = Vec::new();
    list_toolbar(
        ui,
        "index_exclude_filter",
        &mut state.exclude_filter,
        indices.len(),
        total,
        tr,
        |ui| {
            // right_to_left なので、先に置いたものが右端に来る。
            if ui.button(tr.t(TrKey::BtnAdd)).clicked() {
                action = Some(ListAction::OpenCreate);
            }
            if exclude_presets_menu(
                ui,
                &config.paths.exclude,
                saved,
                &state.preview,
                &mut to_add,
                tr,
            ) {
                state.heavy_open = true;
            }
        },
    );
    style::hint(ui, tr.t(TrKey::ExclusionDescription));
    preview_summary(ui, &state.preview, tr);
    ui.add_space(style::SPACE_HINT);

    style::tab_scroll_area(ui, |ui| {
        let unreadable = config.paths.exclude.unreadable();
        // 末尾に置くと、除外が多いときに気づけない。
        unreadable_exclusions(ui, unreadable, tr);
        // 読めない除外だけがあるときに「除外が設定されていません。」と並べない。
        if indices.is_empty() && (total > 0 || unreadable.is_empty()) {
            empty_hint(ui, total, TrKey::LabelNoExclusions, tr);
        }
        for &i in &indices {
            let rule = &config.paths.exclude[i];
            // 行ごとに元の添字で id を分ける（どの行も同じラベルの「編集」ボタンを持つ）。
            ui.push_id(("exclude_row", i), |ui| {
                style::list_item(
                    ui,
                    |ui| {
                        ui.label(rule.value());
                        let kind = tr.t(exclude_kind_label(rule.kind()));
                        // 保存済みの除外は索引に反映されていて、外れた件数を数えられない。
                        let count = state
                            .preview
                            .unsaved()
                            .contains(rule)
                            .then(|| {
                                count_text(state.preview.count(std::slice::from_ref(rule)), tr)
                            })
                            .flatten();
                        match count {
                            Some(count) => style::hint(ui, &format!("{kind}  {count}")),
                            None => style::hint(ui, kind),
                        };
                    },
                    |ui| {
                        if ui.button(tr.t(TrKey::BtnEdit)).clicked() {
                            action = Some(ListAction::Edit(i));
                        }
                    },
                );
            });
        }
    });

    if !to_add.is_empty() {
        config.paths.exclude.extend(to_add);
        // 足した除外が絞り込みで隠れて「足せていない」と見えないように。
        state.exclude_filter.clear();
    }
    match action {
        Some(ListAction::OpenCreate) => state.exclude_modal.open_create(),
        Some(ListAction::Edit(i)) => {
            let fields = ExcludeFields::from_rule(&config.paths.exclude[i]);
            state.exclude_modal.open_edit(i, fields);
        }
        None => {}
    }
}

/// 読めない除外を読み取り専用で並べる。絞り込みの対象にしない。
///
/// 新しい版が書いた除外かもしれないので、エラーの色を使わず、消す操作も置かない。
fn unreadable_exclusions(ui: &mut egui::Ui, unreadable: &[String], tr: &Tr) {
    if unreadable.is_empty() {
        return;
    }
    style::hint(
        ui,
        &tr.t_params(
            TrKey::UnreadableExclusionsDescription,
            &[("n", &unreadable.len().to_string())],
        ),
    );
    ui.add_space(style::SPACE_HINT);
    for raw in unreadable {
        style::list_item(
            ui,
            |ui| {
                // 空の要素や前後の空白も見えるように囲む。
                ui.label(format!("\"{raw}\""));
                if let Some(reason) = unreadable_reason(raw) {
                    style::hint(ui, tr.t(reason));
                }
            },
            |_| {},
        );
    }
    ui.add_space(style::SPACE_GROUP);
}

/// よく使う除外の候補のメニュー。押すと未登録の分だけを `to_add` へ入れる。全部が登録済みなら押せない。
/// 押しても閉じない（続けて足せる）。外を押すと閉じる。件数の多いフォルダから選ぶ項目が押されたら真を返す。
fn exclude_presets_menu(
    ui: &mut egui::Ui,
    current: &[ExcludeRule],
    saved: &Config,
    preview: &PreviewState,
    to_add: &mut Vec<ExcludeRule>,
    tr: &Tr,
) -> bool {
    let mut open_heavy = false;
    use egui::containers::menu::{MenuButton, MenuConfig};
    // 「▾」は同梱フォントのプロポーショナルにも游ゴシックにも無く、豆腐になる。`style::reorder_controls` と同じ字を使う。
    MenuButton::new(format!("{} ▼", tr.t(TrKey::BtnAddFromPresets)))
        .config(MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside))
        .ui(ui, |ui| {
            if ui.button(tr.t(TrKey::BtnOpenHeavyFolders)).clicked() {
                open_heavy = true;
                ui.close();
            }
            ui.separator();
            for preset in exclude_presets() {
                let missing = missing_preset_rules(preset, current);
                ui.push_id(("exclude_preset", preset.id as u8), |ui| {
                    style::list_item(
                        ui,
                        |ui| {
                            ui.label(tr.t(exclude_preset_label(preset.id)));
                            let mut summary = exclude_preset_summary(preset, tr);
                            if let Some(rules) =
                                countable_preset(preset, current, &saved.paths.exclude)
                                && let Some(count) = count_text(preview.count(&rules), tr)
                            {
                                summary = format!("{summary}  {count}");
                            }
                            style::hint(ui, &summary).on_hover_text(preset.rules.join("\n"));
                        },
                        |ui| {
                            if missing.is_empty() {
                                ui.add_enabled(
                                    false,
                                    egui::Button::new(tr.t(TrKey::LabelAlreadyAdded)),
                                );
                            } else if ui.button(tr.t(TrKey::BtnAddPreset)).clicked() {
                                *to_add = missing;
                            }
                        },
                    );
                });
            }
        });
    open_heavy
}

/// 件数の文言。数えられないときは `None`（理由は [`preview_summary`] が 1 度だけ言う）。
fn count_text(count: Count, tr: &Tr) -> Option<String> {
    match count {
        Count::Ready(n) => Some(tr.t_params(TrKey::ExcludeCountDrops, &[("n", &group_digits(n))])),
        Count::Pending => Some(tr.t(TrKey::ExcludeCountPending).to_string()),
        Count::Unavailable => None,
    }
}

/// 索引の総件数と、未保存の除外をまとめて当てたときの件数。数えられないときは理由を出す。
///
/// 結果が届く前から、いつも 1 行を占める。行が後から現れたり折り返したりすると、下の一覧のボタンが
/// 押す直前にずれる。
fn preview_summary(ui: &mut egui::Ui, preview: &PreviewState, tr: &Tr) {
    let unsaved = preview.unsaved();
    let text = if preview.unavailable() {
        tr.t(TrKey::ExcludeCountUnavailable).to_string()
    } else if let Some(total) = preview.total() {
        let total = group_digits(total);
        match preview.count(unsaved) {
            _ if unsaved.is_empty() => tr.t_params(TrKey::ExcludeIndexTotal, &[("total", &total)]),
            Count::Ready(n) => tr.t_params(
                TrKey::ExcludeUnsavedTotal,
                &[("n", &group_digits(n)), ("total", &total)],
            ),
            _ => tr.t(TrKey::ExcludeCountPending).to_string(),
        }
    } else {
        tr.t(TrKey::ExcludeCountPending).to_string()
    };
    ui.scope(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        style::hint(ui, &text);
    });
}

/// 件数の多いフォルダを、パスか名前で除外に足すモーダル。足しても閉じない（続けて足せる）。
fn show_heavy_modal(ctx: &egui::Context, config: &mut Config, state: &mut IndexTabState, tr: &Tr) {
    let mut to_add: Option<ExcludeRule> = None;
    let mut close = false;
    let resp = egui::Modal::new(egui::Id::unique("index_heavy_modal")).show(ctx, |ui| {
        let window = ctx.content_rect().size();
        ui.set_width(
            style::MODAL_LIST_SIZE
                .x
                .min(window.x - style::MODAL_LIST_MARGIN),
        );
        style::modal_header(ui, tr.t(TrKey::ModalHeavyFolders));
        match state.preview.heavy_folders() {
            None if state.preview.unavailable() => {
                style::hint(ui, tr.t(TrKey::ExcludeCountUnavailable));
            }
            None => {
                style::hint(ui, tr.t(TrKey::ExcludeCountPending));
            }
            Some([]) => {
                style::hint(ui, tr.t(TrKey::LabelNoHeavyFolders));
            }
            Some(heavy) => {
                style::hint(ui, tr.t(TrKey::HeavyFoldersDescription));
                ui.add_space(style::SPACE_GROUP);
                let height = style::MODAL_LIST_SIZE
                    .y
                    .min(window.y - style::MODAL_LIST_MARGIN * 2.0);
                ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                    style::tab_scroll_area(ui, |ui| {
                        // スクロールバーは中身に重なるので、右端のボタンを避ける。
                        ui.set_max_width(ui.available_width() - style::SPACE_SECTION);
                        for (i, folder) in heavy.iter().enumerate() {
                            ui.push_id(i, |ui| {
                                heavy_row(ui, folder, &config.paths.exclude, &mut to_add, tr);
                            });
                        }
                    });
                });
            }
        }
        ui.add_space(style::SPACE_GROUP);
        // `horizontal` で高さを 1 行分に絞る。縦の親で直に `right_to_left` を開くと、前に開いたときの高さを
        // 取り続け、ウィンドウを縮めてもモーダルが縮まない。
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button(tr.t(TrKey::BtnClose)).clicked();
            });
        });
    });
    if let Some(rule) = to_add {
        config.paths.exclude.push(rule);
        // 足した行が絞り込みで隠れて「足せていない」と見えないように。
        state.exclude_filter.clear();
    }
    if close || resp.should_close() {
        state.heavy_open = false;
    }
}

fn heavy_row(
    ui: &mut egui::Ui,
    folder: &HeavyFolder,
    current: &[ExcludeRule],
    to_add: &mut Option<ExcludeRule>,
    tr: &Tr,
) {
    style::list_item(
        ui,
        |ui| {
            ui.label(folder.path.value());
            let count = |key, n| tr.t_params(key, &[("n", &group_digits(n))]);
            style::hint(
                ui,
                &format!(
                    "{}  {}",
                    count(TrKey::HeavyFolderByPath, folder.by_path),
                    count(TrKey::HeavyFolderByName, folder.by_name)
                ),
            );
        },
        |ui| {
            // right_to_left なので、先に置いたものが右端に来る。
            for (rule, key) in [
                (&folder.name, TrKey::BtnAddByName),
                (&folder.path, TrKey::BtnAddByPath),
            ] {
                // 幅をそろえる。「追加済み」に変わって縮むと、左のボタンがずれて押し間違える。
                let button = |text| {
                    egui::Button::new(text)
                        .min_size(egui::vec2(style::MODAL_LIST_BUTTON_WIDTH, 0.0))
                };
                if contains_rule(current, rule) {
                    ui.add_enabled(false, button(tr.t(TrKey::LabelAlreadyAdded)));
                } else if ui.add(button(tr.t(key))).clicked() {
                    *to_add = Some(rule.clone());
                }
            }
        },
    );
}

/// 隠し/システム項目と PATH の実行ファイル。どちらも索引の条件（SPEC.md §7.5）なので、
/// `search` に属するがインデックスタブで編集する（一覧の正本は [`adopt_index_owned_search`]）。
fn options_view(ui: &mut egui::Ui, config: &mut Config, tr: &Tr) {
    style::tab_scroll_area(ui, |ui| {
        style::section_heading(ui, tr.t(TrKey::HeadingVisibility));
        ui.checkbox(
            &mut config.search.show_hidden_system,
            tr.t(TrKey::CbShowHiddenSystem),
        );
        style::section_gap(ui);
        style::section_heading(ui, tr.t(TrKey::HeadingPathEnv));
        ui.checkbox(
            &mut config.search.include_path_env,
            tr.t(TrKey::CbIncludePathEnv),
        );
    });
}

/// 候補が足す除外の件数を、種類ごとに言う（例「フォルダ名 3 件」）。中身はツールチップで見せる。
fn exclude_preset_summary(preset: &ExcludePreset, tr: &Tr) -> String {
    let rules = preset.rules();
    [
        (ExcludeKind::Name, TrKey::ExcludePresetCountName),
        (ExcludeKind::Path, TrKey::ExcludePresetCountPath),
    ]
    .into_iter()
    .filter_map(|(kind, key)| {
        let n = rules.iter().filter(|rule| rule.kind() == kind).count();
        (n > 0).then(|| tr.t_params(key, &[("n", &n.to_string())]))
    })
    .collect::<Vec<_>>()
    .join("  ")
}

/// よく使う除外の候補。押すと未登録の分だけを足す。全部が登録済みなら押せない。
fn show_exclude_modal(
    ctx: &egui::Context,
    config: &mut Config,
    state: &mut IndexTabState,
    tr: &Tr,
) {
    let title = if state.exclude_modal.is_edit() {
        tr.t(TrKey::ModalEditExclusion)
    } else {
        tr.t(TrKey::ModalAddExclusion)
    };

    let modal = egui::Modal::new(egui::Id::unique("index_exclude_modal"));

    let resp = modal.show(ctx, |ui| {
        style::modal_header(ui, title);
        let fields = &mut state.exclude_modal.fields;

        ui.label(tr.t(TrKey::LabelExcludeKind));
        ui.horizontal(|ui| {
            for kind in [ExcludeKind::Name, ExcludeKind::Path] {
                if ui
                    .radio_value(&mut fields.kind, kind, tr.t(exclude_kind_label(kind)))
                    .changed()
                {
                    fields.error = None;
                }
            }
        });

        ui.add_space(style::SPACE_HINT);
        ui.label(tr.t(exclude_value_label(fields.kind)));
        if ui.text_edit_singleline(&mut fields.value).changed() {
            fields.error = None;
        }
        style::hint(
            ui,
            tr.t(match fields.kind {
                ExcludeKind::Name => TrKey::HintExcludeName,
                ExcludeKind::Path => TrKey::HintExcludePath,
            }),
        );
        if let Some(error) = fields.error {
            ui.label(egui::RichText::new(tr.t(error)).color(style::STATUS_ERROR));
        }

        ui.add_space(style::SPACE_GROUP);
        ui.separator();

        ui.horizontal(|ui| {
            if state.exclude_modal.is_edit()
                && style::danger_button(ui, tr.t(TrKey::BtnDelete)).clicked()
            {
                common::delete_entry(&mut config.paths.exclude, state.exclude_modal.editing);
                state.exclude_modal.close();
            }

            let buttons = style::modal_buttons(ui, tr);
            if buttons.cancel {
                state.exclude_modal.close();
            }
            if buttons.save {
                let modal = &mut state.exclude_modal;
                match exclude_from_fields(&config.paths.exclude, modal.editing, &modal.fields) {
                    Ok(rule) => {
                        // 足した行が絞り込みで隠れて「足せていない」と見えないように（編集では保つ）。
                        if modal.editing.is_none() {
                            state.exclude_filter.clear();
                        }
                        common::save_entry(&mut config.paths.exclude, modal.editing, rule);
                        modal.close();
                    }
                    // 読めない値では閉じない（理由を示し、直させる）。
                    Err(error) => modal.fields.error = Some(error),
                }
            }
        });
    });

    if resp.should_close() {
        state.exclude_modal.close();
    }
}

enum ListAction {
    OpenCreate,
    Edit(usize),
}

fn show_modal(ctx: &egui::Context, config: &mut Config, state: &mut IndexTabState, tr: &Tr) {
    let title = if state.modal.is_edit() {
        tr.t(TrKey::ModalEditScanPath)
    } else {
        tr.t(TrKey::ModalAddScanPath)
    };

    let modal = egui::Modal::new(egui::Id::unique("index_modal"));

    let resp = modal.show(ctx, |ui| {
        style::modal_header(ui, title);

        // Path input + browse button
        ui.label(tr.t(TrKey::LabelPath));
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut state.modal.fields.path);
            if ui
                .add_enabled(
                    !state.picker.active,
                    egui::Button::new(tr.t(TrKey::BtnBrowse)),
                )
                .clicked()
            {
                let dialog_title = tr.t(TrKey::DialogSelectFolder).to_string();
                state.picker.launch(ctx, move || {
                    rfd::FileDialog::new()
                        .set_title(&dialog_title)
                        .pick_folder()
                });
            }
        });

        ui.add_space(style::SPACE_HINT);
        ui.label(tr.t(TrKey::LabelExtensions));
        ui.text_edit_singleline(&mut state.modal.fields.extensions);

        ui.add_space(style::SPACE_HINT);
        ui.checkbox(
            &mut state.modal.fields.include_folders,
            tr.t(TrKey::CbIncludeFolders),
        );

        ui.add_space(style::SPACE_GROUP);
        ui.separator();

        ui.horizontal(|ui| {
            // Delete button (edit mode only)
            if state.modal.is_edit() && style::danger_button(ui, tr.t(TrKey::BtnDelete)).clicked() {
                common::delete_entry(&mut config.paths.scan, state.modal.editing);
                state.modal.close();
            }

            let buttons = style::modal_buttons(ui, tr);
            if buttons.cancel {
                state.modal.close();
            }
            if buttons.save {
                save_scan_path(config, &state.modal);
                // 足した行が絞り込みで隠れて「足せていない」と見えないように（編集では保つ）。
                if !state.modal.is_edit() {
                    state.scan_filter.clear();
                }
                state.modal.close();
            }
        });
    });

    if resp.should_close() {
        state.modal.close();
    }
}

fn save_scan_path(config: &mut Config, modal: &ModalState<ScanPathFields>) {
    let new_entry = ScanPath {
        path: modal.fields.path.clone(),
        extensions: parse_extensions(&modal.fields.extensions),
        include_folders: modal.fields.include_folders,
    };
    common::save_entry(&mut config.paths.scan, modal.editing, new_entry);
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use snotra_core::config::Language;

    // 不変条件: 絞り込みは空なら全件、大文字小文字と前後の空白を無視した部分一致で、元の添字を返す。
    #[test]
    fn an_empty_filter_keeps_every_index() {
        assert_eq!(filtered_indices(&["a", "b", "c"], "", |s| s), vec![0, 1, 2]);
    }

    #[test]
    fn filtering_ignores_case_and_returns_original_indices() {
        let items = ["node_modules", "Code Cache", ".git", "GPUCache"];
        assert_eq!(filtered_indices(&items, "cache", |s| s), vec![1, 3]);
        assert_eq!(filtered_indices(&items, "CACHE", |s| s), vec![1, 3]);
    }

    #[test]
    fn a_filter_without_matches_is_empty() {
        assert!(filtered_indices(&["a"], "zz", |s| s).is_empty());
    }

    #[test]
    fn spaces_around_the_filter_are_ignored() {
        assert_eq!(
            filtered_indices(&["Code Cache", "x"], "  cache ", |s| s),
            vec![0]
        );
    }

    // 不変条件: ダーティ点の 2 関数は、インデックスタブが持つ `search` のフィールドで互いに補い合う。
    #[test]
    fn index_owned_search_fields_split_the_dirty_check() {
        let saved = Config::normalized_default();
        let mut draft = saved.clone();
        draft.search.include_path_env = !draft.search.include_path_env;
        assert!(index_owned_search_differs(&draft, &saved));
        assert!(!search_differs_outside_index(&draft, &saved));

        let mut draft = saved.clone();
        draft.search.migemo_enabled = !draft.search.migemo_enabled;
        assert!(!index_owned_search_differs(&draft, &saved));
        assert!(search_differs_outside_index(&draft, &saved));

        assert!(!index_owned_search_differs(&saved, &saved));
        assert!(!search_differs_outside_index(&saved, &saved));
    }

    // 不変条件: 候補の要約は、種類ごとの件数を言い、件数の無い種類は言わない。
    #[test]
    fn exclude_preset_summary_counts_rules_by_kind() {
        let tr = Tr(Language::En);
        let summary = |id| {
            let preset = exclude_presets().iter().find(|p| p.id == id).unwrap();
            exclude_preset_summary(preset, &tr)
        };
        assert_eq!(summary(ExcludePresetId::VersionControl), "Folder names: 3");
        assert_eq!(summary(ExcludePresetId::Temp), "Paths: 1");
    }

    #[test]
    fn built_at_is_rendered_as_a_local_datetime() {
        let dt = chrono::Local
            .with_ymd_and_hms(2026, 8, 4, 9, 12, 0)
            .unwrap();
        assert_eq!(format_built_at(&dt), "2026-08-04 09:12");
    }

    /// **不在は「未構築」にする。** `index.bin` が無い・読めない・壊れているを
    /// 区別しない——ユーザーにとってはどれも「まだ構築していない」と同じである。
    #[test]
    fn an_absent_index_renders_as_not_built() {
        let tr = Tr(Language::Ja);
        assert_eq!(built_at_text(None, &tr), tr.t(TrKey::LabelIndexNotBuilt));
    }

    /// **`i64` に収まらない値は「未構築」にする。** `i64::try_from` が `Err` を返す経路。
    /// `secs as i64` の `as` キャストだと two's complement で wrap し
    /// （`u64::MAX as i64 == -1` は有効なタイムスタンプ）壊れたファイルへもっともらしい
    /// 誤った日付を表示してしまう——この回帰を防ぐ。
    #[test]
    fn a_timestamp_that_does_not_fit_in_i64_renders_as_not_built() {
        let tr = Tr(Language::Ja);
        assert_eq!(
            built_at_text(Some(u64::MAX), &tr),
            tr.t(TrKey::LabelIndexNotBuilt)
        );
    }

    /// **`i64` には収まるが chrono の表現可能範囲を超える値も「未構築」にする。**
    /// 上のテストとは別の防壁（`timestamp_opt(...).single()` が `None` を返す経路）を測る。
    #[test]
    fn a_timestamp_beyond_chronos_range_renders_as_not_built() {
        let tr = Tr(Language::Ja);
        assert_eq!(
            built_at_text(Some(i64::MAX as u64), &tr),
            tr.t(TrKey::LabelIndexNotBuilt)
        );
    }

    fn fields(kind: ExcludeKind, value: &str) -> ExcludeFields {
        ExcludeFields {
            kind,
            value: value.to_string(),
            error: None,
        }
    }

    /// モーダルからの追加も、照合キーが同じ除外は足さない。編集中の行そのものとは比べない
    /// （値を変えずに保存し直せる）。
    #[test]
    fn exclude_modal_rejects_a_duplicate_but_not_the_edited_row() {
        let current = vec![
            ExcludeRule::Name(".git".to_string()),
            ExcludeRule::Path("C:\\Temp".to_string()),
        ];
        assert_eq!(
            exclude_from_fields(&current, None, &fields(ExcludeKind::Name, ".GIT")),
            Err(TrKey::ErrExcludeDuplicate)
        );
        assert_eq!(
            exclude_from_fields(&current, None, &fields(ExcludeKind::Path, "c:/temp/")),
            Err(TrKey::ErrExcludeDuplicate)
        );
        assert_eq!(
            exclude_from_fields(&current, Some(0), &fields(ExcludeKind::Name, ".Git")),
            Ok(ExcludeRule::Name(".Git".to_string()))
        );
        // 別の行と同じ値へ編集するのは重複である。
        assert_eq!(
            exclude_from_fields(&current, Some(0), &fields(ExcludeKind::Path, "C:\\Temp")),
            Err(TrKey::ErrExcludeDuplicate)
        );
        assert_eq!(
            exclude_from_fields(&current, None, &fields(ExcludeKind::Name, "")),
            Err(TrKey::ErrExcludeEmptyName)
        );
        assert_eq!(
            exclude_from_fields(&current, None, &fields(ExcludeKind::Path, "")),
            Err(TrKey::ErrExcludeEmptyPath)
        );
    }

    #[test]
    fn unreadable_reason_names_why_each_element_was_not_read() {
        for (raw, reason) in [
            ("regex:.*", TrKey::ErrExcludeUnknownKind),
            ("", TrKey::ErrExcludeUnknownKind),
            ("name: ", TrKey::UnreadableExcludeEmpty),
            ("path:", TrKey::UnreadableExcludeEmpty),
            ("name:a/b", TrKey::UnreadableExcludeNameSeparator),
            ("name:..", TrKey::UnreadableExcludeNameIsDot),
            ("path:\\\\?\\C:\\a", TrKey::UnreadableExcludePathVerbatim),
            ("path:a", TrKey::UnreadableExcludePathNotAbsolute),
            ("path:C:\\a\\..\\b", TrKey::ErrExcludePathDotSegment),
        ] {
            assert_eq!(unreadable_reason(raw), Some(reason), "{raw:?}");
        }
        assert_eq!(unreadable_reason("name:.git"), None);
    }
}
