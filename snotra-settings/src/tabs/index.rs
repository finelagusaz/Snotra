//! インデックス設定タブ（スキャンパスと除外の追加/削除/管理・よく使う除外の候補）。

use snotra_core::config::{Config, ExcludeKind, ExcludeRule, ScanPath};
use snotra_core::exclude::{
    ExcludePreset, ExcludePresetId, ExcludeRuleError, contains_rule, exclude_presets,
    missing_preset_rules,
};

use crate::i18n::{Tr, TrKey};
use crate::style;
use crate::tabs::common::{self, ModalState, PickerState};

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
}

impl IndexTabState {
    pub fn new() -> Self {
        Self {
            picker: PickerState::default(),
            modal: ModalState::default(),
            exclude_modal: ModalState::default(),
            built_at: Config::config_dir()
                .and_then(|dir| snotra_core::indexer::index_built_at_in(&dir)),
        }
    }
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

pub fn ui(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    config: &mut Config,
    state: &mut IndexTabState,
    tr: &Tr,
) {
    // Poll picker result
    if let Some(Some(path)) = state.picker.poll() {
        state.modal.fields.path = path.display().to_string();
    }

    style::tab_scroll_area(ui, |ui| {
        // **索引がいつのものかを示すだけである。** 再構築のボタンは置かない——
        // 設定アプリは別プロセスで、本体との通信路は config.toml と config_watcher
        // しかない（ボタンは通信路の新設を要する・ADR-rescan-explicit-only）。
        // `built_at` は毎フレーム取得しない（`IndexTabState::new` のドキュメント参照）。
        style::hint(
            ui,
            &format!(
                "{} {}",
                tr.t(TrKey::LabelIndexLastBuilt),
                built_at_text(state.built_at, tr)
            ),
        );

        style::section_heading(ui, tr.t(TrKey::HeadingScanTargets));

        if config.paths.scan.is_empty() {
            style::hint(ui, tr.t(TrKey::LabelNoScanPaths));
        }

        // List scan paths
        let mut action: Option<ListAction> = None;
        for (i, scan) in config.paths.scan.iter().enumerate() {
            style::list_item(
                ui,
                |ui| {
                    ui.label(&scan.path);
                    let meta = if scan.include_folders {
                        tr.t_params(
                            TrKey::IndexScanExtensionsWithFolders,
                            &[("extensions", &scan.extensions.join(", "))],
                        )
                    } else {
                        scan.extensions.join(", ")
                    };
                    style::hint(ui, &meta);
                },
                |ui| {
                    if ui.button(tr.t(TrKey::BtnEdit)).clicked() {
                        action = Some(ListAction::Edit(i));
                    }
                },
            );
        }

        if ui.button(tr.t(TrKey::BtnAdd)).clicked() {
            action = Some(ListAction::OpenCreate);
        }

        // Apply action after iteration
        match action {
            Some(ListAction::OpenCreate) => state.modal.open_create(),
            Some(ListAction::Edit(i)) => {
                let fields = ScanPathFields::from_scan(&config.paths.scan[i]);
                state.modal.open_edit(i, fields);
            }
            None => {}
        }

        style::section_gap(ui);
        exclusions_section(ui, config, state, tr);
        style::section_gap(ui);
        exclude_presets_section(ui, config, tr);
    });

    // Modal
    if state.modal.open {
        show_modal(ctx, config, state, tr);
    }
    if state.exclude_modal.open {
        show_exclude_modal(ctx, config, state, tr);
    }
}

fn exclusions_section(ui: &mut egui::Ui, config: &Config, state: &mut IndexTabState, tr: &Tr) {
    style::section_heading(ui, tr.t(TrKey::HeadingExclusions));
    style::hint(ui, tr.t(TrKey::ExclusionDescription));
    ui.add_space(style::SPACE_HINT);

    if config.paths.exclude.is_empty() {
        style::hint(ui, tr.t(TrKey::LabelNoExclusions));
    }

    let mut action: Option<ListAction> = None;
    for (i, rule) in config.paths.exclude.iter().enumerate() {
        // 行ごとに id を分ける（どの行も同じラベルの「編集」ボタンを持つ）。
        ui.push_id(("exclude_row", i), |ui| {
            style::list_item(
                ui,
                |ui| {
                    ui.label(rule.value());
                    style::hint(ui, tr.t(exclude_kind_label(rule.kind())));
                },
                |ui| {
                    if ui.button(tr.t(TrKey::BtnEdit)).clicked() {
                        action = Some(ListAction::Edit(i));
                    }
                },
            );
        });
    }

    if ui
        .push_id("exclude_add", |ui| ui.button(tr.t(TrKey::BtnAdd)).clicked())
        .inner
    {
        action = Some(ListAction::OpenCreate);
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
fn exclude_presets_section(ui: &mut egui::Ui, config: &mut Config, tr: &Tr) {
    style::section_heading(ui, tr.t(TrKey::HeadingExcludePresets));
    style::hint(ui, tr.t(TrKey::ExcludePresetDescription));
    ui.add_space(style::SPACE_HINT);

    let mut to_add: Vec<ExcludeRule> = Vec::new();
    for preset in exclude_presets() {
        let missing = missing_preset_rules(preset, &config.paths.exclude);
        ui.push_id(("exclude_preset", preset.id as u8), |ui| {
            style::list_item(
                ui,
                |ui| {
                    ui.label(tr.t(exclude_preset_label(preset.id)));
                    style::hint(ui, &exclude_preset_summary(preset, tr))
                        .on_hover_text(preset.rules.join("\n"));
                },
                |ui| {
                    if missing.is_empty() {
                        ui.add_enabled(false, egui::Button::new(tr.t(TrKey::LabelAlreadyAdded)));
                    } else if ui.button(tr.t(TrKey::BtnAddPreset)).clicked() {
                        to_add = missing;
                    }
                },
            );
        });
    }
    config.paths.exclude.extend(to_add);
}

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
}
