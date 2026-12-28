//! ホットキーをキャプチャする egui ウィジェット。
//!
//! 押下されたキーの組み合わせを `HotkeyConfig` として取得し、core の意味 parser で
//! 受理可否とシステム予約ショートカットを判定する。

use snotra_core::config::HotkeyConfig;

use crate::i18n::{Tr, TrKey};

/// Hotkey capture widget state
#[derive(Default)]
pub struct HotkeyInputState {
    capturing: bool,
}

impl HotkeyInputState {
    pub fn is_capturing(&self) -> bool {
        self.capturing
    }
}

/// Render a hotkey input widget. Returns true if the hotkey was changed.
pub fn hotkey_input(
    ui: &mut egui::Ui,
    config: &mut HotkeyConfig,
    state: &mut HotkeyInputState,
    tr: &Tr,
) -> bool {
    let mut changed = false;

    let display = if state.capturing {
        tr.t(TrKey::HotkeyPressKey).to_string()
    } else if config.modifier.is_empty() && config.key.is_empty() {
        tr.t(TrKey::HotkeyNotSet).to_string()
    } else if config.modifier.is_empty() {
        config.key.clone()
    } else {
        format!("{} + {}", config.modifier, config.key)
    };

    let button = egui::Button::new(&display).min_size(egui::vec2(160.0, 24.0));
    let response = ui.add(button);

    if response.clicked() {
        state.capturing = !state.capturing;
    } else if moved_away(ui, &response) {
        // キーを読む前に解く。後にすると、離れたのと同じフレームのキーを取り込む。
        state.capturing = false;
    }

    if state.capturing {
        ui.ctx().request_repaint();

        let result = ui.input(capture_hotkey);

        match result {
            CaptureResult::None => {
                // キーを読んだ後に見る。Shift+Tab は、押したフレームで egui がフォーカスも動かすので、
                // 先に見ると取り込めない。ボタンを押したフレームでは、別の部品がまだフォーカスを持つ。
                let other_widget_focused = ui
                    .memory(|m| m.focused())
                    .is_some_and(|id| id != response.id);
                if other_widget_focused && !response.clicked() {
                    state.capturing = false;
                }
            }
            CaptureResult::Cancel => {
                state.capturing = false;
            }
            CaptureResult::Clear => {
                config.modifier.clear();
                config.key.clear();
                state.capturing = false;
                changed = true;
            }
            CaptureResult::Captured { modifier, key } => {
                config.modifier = modifier;
                config.key = key;
                state.capturing = false;
                changed = true;
            }
        }
    }

    changed
}

/// ボタンの外がクリックされたか、ウィンドウが前面から外れたか。
///
/// 別のタブへ移ったときは、この部品が描かれないので判定できない（`SettingsApp::ui_impl` が解く）。
fn moved_away(ui: &egui::Ui, response: &egui::Response) -> bool {
    // 最小化の間は `host.rs` が入力を取り出さないので、元に戻すと、フォーカスの喪失と回復が
    // 同じフレームに届く。`focused` だけでは、この喪失が見えない。
    let window_lost_focus =
        ui.input(|i| !i.focused || i.events.contains(&egui::Event::WindowFocused(false)));
    response.clicked_elsewhere() || window_lost_focus
}

enum CaptureResult {
    None,
    Cancel,
    Clear,
    Captured { modifier: String, key: String },
}

fn capture_hotkey(input: &egui::InputState) -> CaptureResult {
    let has_modifier = input.modifiers.ctrl || input.modifiers.alt || input.modifiers.shift;

    // Escape cancels capture (only without modifiers; Ctrl+Shift+Escape is a system shortcut)
    if input.key_pressed(egui::Key::Escape) && !has_modifier {
        return CaptureResult::Cancel;
    }

    // Backspace/Delete clears the hotkey (only without modifiers; Ctrl+Alt+Delete is a system shortcut)
    if (input.key_pressed(egui::Key::Backspace) || input.key_pressed(egui::Key::Delete))
        && !has_modifier
    {
        return CaptureResult::Clear;
    }

    // Find any non-modifier key that was pressed this frame
    for &key in egui::Key::ALL {
        if is_modifier_key(key) {
            continue;
        }
        if input.key_pressed(key) {
            let key_name = egui_key_to_config_name(key);
            if let Some(name) = key_name {
                let modifier = build_modifier_string(&input.modifiers);
                // Require at least one modifier for safety
                if modifier.is_empty() {
                    continue;
                }
                let candidate = HotkeyConfig {
                    modifier: modifier.clone(),
                    key: name.clone(),
                };
                // UI が生成した値も core parser を通し、保存・platform と同じ意味で判定する。
                let Ok(parsed) = candidate.parse() else {
                    continue;
                };
                if parsed.is_system_shortcut() {
                    continue;
                }
                return CaptureResult::Captured {
                    modifier,
                    key: name,
                };
            }
        }
    }

    CaptureResult::None
}

fn is_modifier_key(_key: egui::Key) -> bool {
    // egui doesn't have separate Ctrl/Alt/Shift key variants;
    // modifiers are tracked in InputState::modifiers, not as Key presses.
    false
}

fn build_modifier_string(mods: &egui::Modifiers) -> String {
    let mut parts = Vec::new();
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    parts.join("+")
}

fn egui_key_to_config_name(key: egui::Key) -> Option<String> {
    use egui::Key;
    match key {
        // Letters
        Key::A => Some("A".into()),
        Key::B => Some("B".into()),
        Key::C => Some("C".into()),
        Key::D => Some("D".into()),
        Key::E => Some("E".into()),
        Key::F => Some("F".into()),
        Key::G => Some("G".into()),
        Key::H => Some("H".into()),
        Key::I => Some("I".into()),
        Key::J => Some("J".into()),
        Key::K => Some("K".into()),
        Key::L => Some("L".into()),
        Key::M => Some("M".into()),
        Key::N => Some("N".into()),
        Key::O => Some("O".into()),
        Key::P => Some("P".into()),
        Key::Q => Some("Q".into()),
        Key::R => Some("R".into()),
        Key::S => Some("S".into()),
        Key::T => Some("T".into()),
        Key::U => Some("U".into()),
        Key::V => Some("V".into()),
        Key::W => Some("W".into()),
        Key::X => Some("X".into()),
        Key::Y => Some("Y".into()),
        Key::Z => Some("Z".into()),
        // Digits
        Key::Num0 => Some("0".into()),
        Key::Num1 => Some("1".into()),
        Key::Num2 => Some("2".into()),
        Key::Num3 => Some("3".into()),
        Key::Num4 => Some("4".into()),
        Key::Num5 => Some("5".into()),
        Key::Num6 => Some("6".into()),
        Key::Num7 => Some("7".into()),
        Key::Num8 => Some("8".into()),
        Key::Num9 => Some("9".into()),
        // Function keys
        Key::F1 => Some("F1".into()),
        Key::F2 => Some("F2".into()),
        Key::F3 => Some("F3".into()),
        Key::F4 => Some("F4".into()),
        Key::F5 => Some("F5".into()),
        Key::F6 => Some("F6".into()),
        Key::F7 => Some("F7".into()),
        Key::F8 => Some("F8".into()),
        Key::F9 => Some("F9".into()),
        Key::F10 => Some("F10".into()),
        Key::F11 => Some("F11".into()),
        Key::F12 => Some("F12".into()),
        // Special keys
        Key::Space => Some("Space".into()),
        Key::Enter => Some("Enter".into()),
        Key::Tab => Some("Tab".into()),
        Key::Home => Some("Home".into()),
        Key::End => Some("End".into()),
        Key::PageUp => Some("PageUp".into()),
        Key::PageDown => Some("PageDown".into()),
        Key::Insert => Some("Insert".into()),
        // Not usable as hotkey
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **保証は狭い**: 見るのは `egui_key_to_config_name` が現に返す集合が下の `expected` と一致し、
    /// その全要素を core が受理することだけである。`egui::Key` に上流が variant を足しても同関数の
    /// match は `_ => None` を持つのでこの検査は検出されない——**現に `Key::ALL` に居てマッピングを
    /// 持たない variant（`Key::Backspace`）が在るまま緑である**（2026-08-09 実測・#1008）。
    /// 「UI が拾えるキーの網羅」ではなく、**マッピングと手書き `expected` の食い違い**を弾くだけ
    /// である。逆向きに `Key::Backspace => Some("Backspace")` を足すと、落ちるのは集合一致の assert
    /// （`UI key mapping set changed`）である——**末尾の parse ループ（core が受理するか）も同じ
    /// テストが見ているが、その変異では働いていない**（2026-08-09 実測・#1008）。
    #[test]
    fn every_ui_generated_key_is_in_the_core_accepted_set() {
        let mut actual: Vec<String> = egui::Key::ALL
            .iter()
            .filter_map(|&key| egui_key_to_config_name(key))
            .collect();
        actual.sort();

        let mut expected: Vec<String> = ('A'..='Z')
            .map(|ch| ch.to_string())
            .chain(('0'..='9').map(|ch| ch.to_string()))
            .chain((1..=12).map(|n| format!("F{n}")))
            .chain(
                [
                    "Space", "Enter", "Tab", "Home", "End", "PageUp", "PageDown", "Insert",
                ]
                .into_iter()
                .map(str::to_string),
            )
            .collect();
        expected.sort();
        assert_eq!(actual, expected, "UI key mapping set changed");
        assert_eq!(actual.len(), 56, "mapped key count changed");

        for key in actual {
            HotkeyConfig {
                modifier: "Ctrl".into(),
                key: key.clone(),
            }
            .parse()
            .unwrap_or_else(|error| panic!("UI generated unsupported key {key}: {error}"));
        }
    }

    #[test]
    fn manually_accepted_named_keys_are_not_capture_outputs() {
        for (egui_key, name) in [
            (egui::Key::Backspace, "Backspace"),
            (egui::Key::Escape, "Escape"),
            (egui::Key::Delete, "Delete"),
        ] {
            assert_eq!(egui_key_to_config_name(egui_key), None, "name={name}");
            HotkeyConfig {
                modifier: "Alt".into(),
                key: name.into(),
            }
            .parse()
            .unwrap_or_else(|error| panic!("manual key {name} must remain accepted: {error}"));
        }
    }
}
