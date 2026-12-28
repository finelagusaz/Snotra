//! opener（外部ツール起動ルール）ターゲットの解析・正規化・マッチングエンジンと、
//! Win 環境のプリセット検出（`detect_opener_presets`）。`config.rs` から分離（issue #435）。
//! `OpenerRule` / `OpenerTool` は `Config.openers` として config.toml に紐づく serde 型のため、
//! 依存方向は `config.rs` → `opener.rs`（config が opener の型・関数を re-export で使う）。

use crate::config::{normalize_extensions, normalize_scan_path_key};
use crate::query::lower_composed;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenerTool {
    pub name: String,
    pub exe: String,
    #[serde(default)]
    pub args: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenerRule {
    pub target: String,
    pub tools: Vec<OpenerTool>,
}

/// オープナーターゲットからパス条件を抽出する。
/// - `"folder"` → None
/// - `"folder:C:\\workspace"` → Some("C:\\workspace")
/// - `"ext:.md"` → None
/// - `"ext:.md:C:\\projects"` → Some("C:\\projects")
/// - `"ext:.md:\\\\server\\share"` → Some("\\\\server\\share")
pub fn extract_path_condition(target: &str) -> Option<&str> {
    if let Some(rest) = target.strip_prefix("folder:") {
        if !rest.is_empty() {
            return Some(rest);
        }
    } else if let Some(after_ext) = target.strip_prefix("ext:") {
        return split_ext_and_path(after_ext).1;
    }
    None
}

/// ターゲットから拡張子リスト部分のみ取得する（パス条件を除外）。
pub fn extract_ext_part(target: &str) -> &str {
    debug_assert!(
        target.starts_with("ext:"),
        "extract_ext_part called on non-ext target: {target}"
    );
    split_ext_and_path(&target["ext:".len()..]).0
}

/// パスとフォルダフラグに対してマッチするツール一覧を返す。
/// 最も具体的にマッチした1ルールを返す（パス条件が長い方が具体的）。
/// マッチするルールがなければ空スライスを返す（呼び出し側でフォールバック処理）。
pub fn find_matching_tools<'a>(
    path: &str,
    is_folder: bool,
    rules: &'a [OpenerRule],
) -> &'a [OpenerTool] {
    let path_lower = match_key(path);
    let path_ext = path_lower
        .rfind('.')
        .map(|i| &path_lower[i..])
        .unwrap_or("");

    let mut best: Option<(usize, usize)> = None; // (rule_index, specificity)
    // specificity: 0 = no path condition, N = path condition length

    for (idx, rule) in rules.iter().enumerate() {
        let target = &rule.target;
        let path_cond = extract_path_condition(target);

        // パス条件チェック（パス境界で一致を検証）
        let cond_key = path_cond.map(match_key);
        if let Some(cond_lower) = &cond_key {
            if !path_lower.starts_with(cond_lower.as_str()) {
                continue;
            }
            // パス条件がパス境界で終わっていることを確認
            // 例: 条件 "C:\workspace" はパス "C:\workspace123" にマッチしない
            // 条件自体がパス区切りで終わっている場合はすでに境界OK
            let cond_ends_with_sep = cond_lower.ends_with('\\') || cond_lower.ends_with('/');
            if !cond_ends_with_sep {
                let next_byte = path_lower.as_bytes().get(cond_lower.len());
                if next_byte.is_some() && next_byte != Some(&b'\\') && next_byte != Some(&b'/') {
                    continue;
                }
            }
        }

        let kind_match = if is_folder {
            target == "folder" || target.starts_with("folder:")
        } else if target.starts_with("ext:") {
            let ext_part = extract_ext_part(target);
            ext_part.split(',').any(|raw_ext| {
                let ext = match_key(raw_ext.trim());
                let ext_with_dot = if ext.starts_with('.') {
                    ext
                } else {
                    format!(".{ext}")
                };
                path_ext == ext_with_dot
            })
        } else {
            false
        };

        if !kind_match {
            continue;
        }

        let specificity = cond_key.as_ref().map_or(0, String::len);

        if let Some((_, best_spec)) = best {
            if specificity > best_spec {
                best = Some((idx, specificity));
            }
            // 同具体度は先のルール（定義順）が勝つので更新しない
        } else {
            best = Some((idx, specificity));
        }
    }

    match best {
        Some((idx, _)) => &rules[idx].tools,
        None => &[],
    }
}

/// 照合用に揃えた綴り（小文字化 → `/` を `\` に → 合成〈NFC〉）。パス・パス条件・拡張子が
/// この 1 つを通る（`SPEC.md`「18.3 起動フロー」）。具体度もこの長さで数える——生の長さで
/// 数えると、正準等価でもバイト長の違う NFD の条件が、より深い NFC の条件に勝ちうる。
///
/// 保存される `target` は読み込みの移行（[`normalize_opener_target`]）で合成済みだが、呼び出し側が
/// 渡すパスは合成されていない。`rules` も読み込みを通ったものとは限らないので、照合の直前に両辺へ
/// 当てる。
fn match_key(s: &str) -> String {
    lower_composed(&s.replace('/', "\\"))
}

/// "ext:" プレフィックスの後の部分から拡張子リストとパス条件を分離する。
/// 例: "md,txt" → ("md,txt", None)
/// 例: ".md:C:\\projects" → (".md", Some("C:\\projects"))
///
/// 境目は最初の `:` である。Windows のファイル名に `:` は使えず、拡張子には現れないので、パスの形
/// （ドライブ文字・ネットワークパス）を見分けなくてよい（#1696）。空白だけのパスは条件なしとする。
fn split_ext_and_path(rest: &str) -> (&str, Option<&str>) {
    match rest.split_once(':') {
        Some((exts, path)) => (exts, Some(path.trim()).filter(|p| !p.is_empty())),
        None => (rest, None),
    }
}

fn normalize_opener_target(target: &str) -> String {
    let trimmed = target.trim();

    // folder, folder:<path>, ext:<exts>, ext:<exts>:<path>
    if let Some((kind, rest)) = trimmed.split_once(':') {
        if kind.eq_ignore_ascii_case("folder") {
            let path_trimmed = rest.trim();
            if path_trimmed.is_empty() {
                return "folder".to_string();
            }
            let normalized_path = lower_composed(&normalize_scan_path_key(path_trimmed));
            if normalized_path.is_empty() {
                return "folder".to_string();
            }
            return format!("folder:{normalized_path}");
        }
        if kind.eq_ignore_ascii_case("ext") {
            // rest から拡張子部分とパス条件を分離
            let (raw_exts, path_suffix) = split_ext_and_path(rest);
            let exts =
                normalize_extensions(&raw_exts.split(',').map(lower_composed).collect::<Vec<_>>());
            let ext_str = exts.join(",");
            return if let Some(path) = path_suffix {
                let normalized_path = lower_composed(&normalize_scan_path_key(path));
                if normalized_path.is_empty() {
                    format!("ext:{ext_str}")
                } else {
                    format!("ext:{ext_str}:{normalized_path}")
                }
            } else {
                format!("ext:{ext_str}")
            };
        }
    }

    if trimmed.eq_ignore_ascii_case("folder") {
        return "folder".to_string();
    }

    trimmed.to_string()
}

/// オープナールール列のターゲットを正規化し、具体度の高い順にソートして返す。
/// 各 `target` を `normalize_opener_target`（拡張子・パス条件の正規化）に通したうえで、
/// `opener_specificity_order` をキーにソートする——`find_matching_tools` が「最も具体的な
/// 1ルール」を先頭から解決できるようにするため。重複ターゲットは畳み込む。
pub fn normalize_openers(openers: &[OpenerRule]) -> Vec<OpenerRule> {
    let mut result: Vec<OpenerRule> = Vec::new();
    let mut targets: Vec<String> = Vec::new();

    for rule in openers {
        let target = normalize_opener_target(&rule.target);

        if let Some(pos) = targets.iter().position(|existing| existing == &target) {
            result[pos].tools.extend(rule.tools.iter().cloned());
        } else {
            targets.push(target.clone());
            result.push(OpenerRule {
                target,
                tools: rule.tools.clone(),
            });
        }
    }

    result.sort_by_key(|a| opener_specificity_order(&a.target));
    result
}

/// オープナールールの具体度順ソートキーを返す。
/// (1) パス付きフォルダ（パスが長い順）
/// (2) パスなしフォルダ
/// (3) パス付き拡張子（パスが長い順）
/// (4) パスなし拡張子
pub fn opener_specificity_order(target: &str) -> (u8, i64) {
    let path_cond = extract_path_condition(target);
    let is_folder = target == "folder" || target.starts_with("folder:");
    let path_len = path_cond.map_or(0i64, |p| match_key(p).len() as i64);

    if is_folder {
        if path_cond.is_some() {
            (0, -path_len)
        } else {
            (1, 0)
        }
    } else if path_cond.is_some() {
        (2, -path_len)
    } else {
        (3, 0)
    }
}

// --- Opener presets ---

/// A detected opener preset available for one-click addition.
pub struct OpenerPreset {
    pub name: &'static str,
    pub exe: String,
    pub args: &'static str,
    pub target: &'static str,
}

/// Search for `filename` in PATH directories. Returns the full path if found.
fn find_in_path(filename: &str) -> Option<String> {
    let path_var = std::env::var("PATH").ok()?;
    for dir in path_var.split(';') {
        let candidate = Path::new(dir).join(filename);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

/// Detect opener presets available on this system.
/// Checks PATH and known install locations. Explorer is always included.
pub fn detect_opener_presets() -> Vec<OpenerPreset> {
    let mut presets = Vec::new();

    // VSCode: PATH 上の code.cmd から Code.exe を解決、または既知のインストールパス
    // code.cmd はバッチファイルなので直接実行するとコマンドプロンプトが残る。
    // code.cmd は通常 ...\Microsoft VS Code\bin\code.cmd にあるので、
    // 親(bin/)の親に Code.exe があるかを確認する。
    let vscode_exe = find_in_path("code.cmd")
        .and_then(|cmd_path| {
            let bin_dir = Path::new(&cmd_path).parent()?;
            let vscode_dir = bin_dir.parent()?;
            let exe = vscode_dir.join("Code.exe");
            if exe.is_file() {
                Some(exe.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .or_else(|| {
            let local_app_data = std::env::var("LOCALAPPDATA").ok()?;
            let known = Path::new(&local_app_data)
                .join("Programs")
                .join("Microsoft VS Code")
                .join("Code.exe");
            if known.is_file() {
                Some(known.to_string_lossy().into_owned())
            } else {
                None
            }
        });
    if let Some(exe) = vscode_exe {
        presets.push(OpenerPreset {
            name: "Visual Studio Code",
            exe,
            args: "",
            target: "folder",
        });
    }

    // Windows Terminal: PATH 上の wt.exe
    if let Some(exe) = find_in_path("wt.exe") {
        presets.push(OpenerPreset {
            name: "Windows Terminal",
            exe,
            args: "-d {path}",
            target: "folder",
        });
    }

    // Explorer: 常に利用可能。find_in_path でフルパスを解決し、アイコン取得を確実にする
    let explorer_exe =
        find_in_path("explorer.exe").unwrap_or_else(|| r"C:\Windows\explorer.exe".to_string());
    presets.push(OpenerPreset {
        name: "Explorer",
        exe: explorer_exe,
        args: "",
        target: "folder",
    });

    presets
}

/// Check if a preset's exe is already present in the opener rules (case-insensitive).
/// Compares by file name only so that bare names ("explorer.exe") and full paths
/// ("C:\Windows\explorer.exe") are treated as the same executable.
pub fn is_preset_already_added(openers: &[OpenerRule], preset_exe: &str) -> bool {
    let preset_name = Path::new(preset_exe)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    openers.iter().any(|rule| {
        rule.tools.iter().any(|tool| {
            let tool_name = Path::new(&tool.exe)
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            tool_name == preset_name
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_rule(target: &str, tools: &[(&str, &str, &str)]) -> OpenerRule {
        OpenerRule {
            target: target.to_string(),
            tools: tools
                .iter()
                .map(|(name, exe, args)| OpenerTool {
                    name: name.to_string(),
                    exe: exe.to_string(),
                    args: args.to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn normalize_opener_target_adds_dot_and_sorts_extensions() {
        assert_eq!(
            normalize_opener_target("ext: png, .JPG, gif , png"),
            "ext:.gif,.jpg,.png"
        );
    }

    #[test]
    fn normalize_openers_merges_equivalent_targets() {
        let openers = vec![
            make_rule("ext:png,jpg", &[("Viewer 1", "viewer.exe", "")]),
            make_rule("ext:.jpg,.png", &[("Viewer 2", "viewer2.exe", "")]),
        ];

        let normalized = normalize_openers(&openers);

        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].target, "ext:.jpg,.png");
        assert_eq!(normalized[0].tools.len(), 2);
        assert_eq!(normalized[0].tools[0].name, "Viewer 1");
        assert_eq!(normalized[0].tools[1].name, "Viewer 2");
    }

    #[test]
    fn normalize_openers_sorts_by_specificity() {
        let openers = vec![
            make_rule("ext:txt", &[("Notepad", "notepad.exe", "")]),
            make_rule(
                "folder:c:\\workspace\\snotra",
                &[("Terminal", "wt.exe", "-d {path}")],
            ),
            make_rule("ext:md:c:\\projects", &[("VSCode", "Code.exe", "")]),
            make_rule("folder", &[("Explorer", "explorer.exe", "")]),
            make_rule("folder:c:\\workspace", &[("VSCode", "Code.exe", "")]),
            make_rule("ext:md", &[("Typora", "typora.exe", "")]),
        ];

        let normalized = normalize_openers(&openers);
        let targets: Vec<&str> = normalized.iter().map(|r| r.target.as_str()).collect();

        // (1) パス付きフォルダ（パスが長い順）→ (2) パスなしフォルダ → (3) パス付き拡張子 → (4) パスなし拡張子
        assert_eq!(
            targets,
            vec![
                "folder:c:\\workspace\\snotra",
                "folder:c:\\workspace",
                "folder",
                "ext:.md:c:\\projects",
                "ext:.txt",
                "ext:.md",
            ]
        );
    }

    #[test]
    fn opener_specificity_order_groups_correctly() {
        // パス付きフォルダ < パスなしフォルダ < パス付き拡張子 < パスなし拡張子
        assert!(opener_specificity_order("folder:c:\\a") < opener_specificity_order("folder"));
        assert!(opener_specificity_order("folder") < opener_specificity_order("ext:.txt:c:\\a"));
        assert!(opener_specificity_order("ext:.txt:c:\\a") < opener_specificity_order("ext:.txt"));

        // パスが長い方が先
        assert!(
            opener_specificity_order("folder:c:\\workspace\\snotra")
                < opener_specificity_order("folder:c:\\workspace")
        );
    }

    // ---- find_matching_tools tests ----

    #[test]
    fn find_matching_tools_folder_target() {
        let rules = vec![
            make_rule("folder", &[("TC", "TOTALCMD64.EXE", "/O /T")]),
            make_rule("ext:png,jpg", &[("IrfanView", "i_view64.exe", "")]),
        ];
        let tools = find_matching_tools("C:\\Projects", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "TC");
    }

    #[test]
    fn find_matching_tools_ext_target_with_dot() {
        let rules = vec![make_rule(
            "ext:.png,jpg",
            &[("IrfanView", "i_view64.exe", "")],
        )];
        let tools = find_matching_tools("C:\\image.PNG", false, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "IrfanView");
    }

    #[test]
    fn find_matching_tools_ext_target_without_dot() {
        let rules = vec![make_rule(
            "ext:png,jpg,gif",
            &[("IrfanView", "i_view64.exe", "")],
        )];
        let tools = find_matching_tools("C:\\photo.jpg", false, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "IrfanView");
    }

    #[test]
    fn find_matching_tools_no_match_returns_empty() {
        let rules = vec![
            make_rule("folder", &[("TC", "TOTALCMD64.EXE", "")]),
            make_rule("ext:png,jpg", &[("IrfanView", "i_view64.exe", "")]),
        ];
        let tools = find_matching_tools("C:\\doc.pdf", false, &rules);
        assert!(tools.is_empty());
    }

    #[test]
    fn find_matching_tools_file_does_not_match_folder_rule() {
        let rules = vec![make_rule("folder", &[("TC", "TOTALCMD64.EXE", "")])];
        let tools = find_matching_tools("C:\\file.exe", false, &rules);
        assert!(tools.is_empty());
    }

    #[test]
    fn find_matching_tools_folder_does_not_match_ext_rule() {
        let rules = vec![make_rule("ext:png", &[("IrfanView", "i_view64.exe", "")])];
        let tools = find_matching_tools("C:\\MyFolder", true, &rules);
        assert!(tools.is_empty());
    }

    #[test]
    fn find_matching_tools_multiple_rules_first_wins() {
        let rules = vec![
            make_rule("ext:png", &[("Tool1", "tool1.exe", "")]),
            make_rule("ext:png,jpg", &[("Tool2", "tool2.exe", "")]),
        ];
        let tools = find_matching_tools("C:\\image.png", false, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "Tool1");
    }

    #[test]
    fn find_matching_tools_multiple_tools_in_rule() {
        let rules = vec![make_rule(
            "folder",
            &[
                ("TC", "TOTALCMD64.EXE", ""),
                ("Explorer", "explorer.exe", ""),
            ],
        )];
        let tools = find_matching_tools("C:\\Projects", true, &rules);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "TC");
        assert_eq!(tools[1].name, "Explorer");
    }

    #[test]
    fn find_matching_tools_case_insensitive_ext() {
        let rules = vec![make_rule(
            "ext:PNG,JPG",
            &[("IrfanView", "i_view64.exe", "")],
        )];
        let tools = find_matching_tools("C:\\Photo.png", false, &rules);
        assert_eq!(tools.len(), 1);
    }

    // ---- path condition tests ----

    #[test]
    fn find_matching_tools_folder_with_path_condition() {
        let rules = vec![
            make_rule("folder:C:\\workspace", &[("VSCode", "Code.exe", "")]),
            make_rule("folder", &[("Explorer", "explorer.exe", "")]),
        ];
        let tools = find_matching_tools("C:\\workspace\\Snotra", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "VSCode");
    }

    #[test]
    fn find_matching_tools_folder_path_no_match_falls_back() {
        let rules = vec![
            make_rule("folder:C:\\workspace", &[("VSCode", "Code.exe", "")]),
            make_rule("folder", &[("Explorer", "explorer.exe", "")]),
        ];
        let tools = find_matching_tools("D:\\other\\dir", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "Explorer");
    }

    #[test]
    fn find_matching_tools_most_specific_path_wins() {
        let rules = vec![
            make_rule("folder:C:\\workspace", &[("VSCode", "Code.exe", "")]),
            make_rule(
                "folder:C:\\workspace\\Snotra",
                &[("Terminal", "wt.exe", "-d {path}")],
            ),
            make_rule("folder", &[("Explorer", "explorer.exe", "")]),
        ];
        let tools = find_matching_tools("C:\\workspace\\Snotra\\src", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "Terminal");
    }

    #[test]
    fn find_matching_tools_path_condition_case_insensitive() {
        let rules = vec![make_rule(
            "folder:C:\\Workspace",
            &[("VSCode", "Code.exe", "")],
        )];
        let tools = find_matching_tools("c:\\workspace\\project", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "VSCode");
    }

    #[test]
    fn find_matching_tools_ext_with_path_condition() {
        let rules = vec![
            make_rule("ext:md:C:\\projects", &[("VSCode", "Code.exe", "")]),
            make_rule("ext:md", &[("Typora", "typora.exe", "")]),
        ];
        let tools = find_matching_tools("C:\\projects\\readme.md", false, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "VSCode");
    }

    #[test]
    fn find_matching_tools_ext_path_no_match_falls_back() {
        let rules = vec![
            make_rule("ext:md:C:\\projects", &[("VSCode", "Code.exe", "")]),
            make_rule("ext:md", &[("Typora", "typora.exe", "")]),
        ];
        let tools = find_matching_tools("D:\\docs\\readme.md", false, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "Typora");
    }

    #[test]
    fn find_matching_tools_same_specificity_first_wins() {
        let rules = vec![
            make_rule("folder:C:\\a", &[("Tool1", "tool1.exe", "")]),
            make_rule("folder:C:\\b", &[("Tool2", "tool2.exe", "")]),
        ];
        // C:\a のパス → Tool1
        let tools = find_matching_tools("C:\\a\\sub", true, &rules);
        assert_eq!(tools[0].name, "Tool1");
    }

    #[test]
    fn find_matching_tools_path_condition_slash_normalized() {
        let rules = vec![make_rule(
            "folder:C:\\workspace",
            &[("VSCode", "Code.exe", "")],
        )];
        // パスにスラッシュが混在
        let tools = find_matching_tools("C:/workspace/project", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "VSCode");
    }

    #[test]
    fn find_matching_tools_path_condition_boundary_check() {
        let rules = vec![
            make_rule("folder:C:\\workspace", &[("VSCode", "Code.exe", "")]),
            make_rule("folder", &[("Explorer", "explorer.exe", "")]),
        ];
        // "C:\workspaces" はパス境界で一致しないのでフォールバック
        let tools = find_matching_tools("C:\\workspaces\\project", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "Explorer");
    }

    #[test]
    fn find_matching_tools_path_condition_exact_match() {
        let rules = vec![make_rule(
            "folder:C:\\workspace",
            &[("VSCode", "Code.exe", "")],
        )];
        // 完全一致もマッチする
        let tools = find_matching_tools("C:\\workspace", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "VSCode");
    }

    #[test]
    fn normalize_opener_target_folder_with_path() {
        assert_eq!(
            normalize_opener_target("folder:C:\\workspace"),
            "folder:c:\\workspace"
        );
    }

    #[test]
    fn normalize_opener_target_folder_with_empty_path() {
        assert_eq!(normalize_opener_target("folder:"), "folder");
        assert_eq!(normalize_opener_target("folder:  "), "folder");
    }

    #[test]
    fn normalize_opener_target_ext_with_path() {
        assert_eq!(
            normalize_opener_target("ext:md:C:\\projects"),
            "ext:.md:c:\\projects"
        );
    }

    #[test]
    fn normalize_opener_target_ext_with_path_normalizes_exts() {
        assert_eq!(
            normalize_opener_target("ext: PNG, .jpg :C:\\projects"),
            "ext:.jpg,.png:c:\\projects"
        );
    }

    #[test]
    fn split_ext_and_path_no_path() {
        assert_eq!(split_ext_and_path("md,txt"), ("md,txt", None));
    }

    #[test]
    fn split_ext_and_path_with_drive_path() {
        assert_eq!(
            split_ext_and_path(".md:C:\\projects"),
            (".md", Some("C:\\projects"))
        );
    }

    #[test]
    fn split_ext_and_path_forward_slash() {
        assert_eq!(
            split_ext_and_path(".md:D:/repos"),
            (".md", Some("D:/repos"))
        );
    }

    /// 条件つきの拡張子ルールは、書き方によらず同じ綴りへ揃い、2 度目で変わらない（#1696）。
    #[test]
    fn normalize_opener_target_ext_accepts_any_path_form() {
        for (raw, expected) in [
            (r"ext:md:\\srv\share", r"ext:.md:\\srv\share"),
            (r"ext:txt,md:\\Srv\Share\", r"ext:.md,.txt:\\srv\share"),
            ("ext:md://srv/share", r"ext:.md:\\srv\share"),
            // パスの中のカンマは拡張子の区切りではない
            (r"ext:md:\\srv\a,b", r"ext:.md:\\srv\a,b"),
            (r"ext:md: C:\a", r"ext:.md:c:\a"),
            // 空のパスと区切りだけのパスは、`folder:` と同じく条件なしになる
            ("ext:md:", "ext:.md"),
            ("ext:md:  ", "ext:.md"),
            (r"ext:md:\", "ext:.md"),
        ] {
            let once = normalize_opener_target(raw);
            assert_eq!(once, expected, "{raw}");
            assert_eq!(normalize_opener_target(&once), once, "2 度目: {raw}");
        }
    }

    /// ネットワークパスの条件は、その共有の下の、並べた拡張子のすべてに効き、ほかには効かない（#1696）。
    /// 正規化を通す前の綴りでも同じである。
    #[test]
    fn find_matching_tools_ext_with_network_path_condition() {
        let raw = [make_rule(r"ext:txt,md:\\srv\share", &[("T", "t.exe", "")])];
        for rules in [normalize_openers(&raw), raw.to_vec()] {
            let hit = |path: &str| !find_matching_tools(path, false, &rules).is_empty();
            assert!(hit(r"\\srv\share\a.md"), "{rules:?}");
            assert!(hit(r"\\SRV\share\dir\a.txt"), "{rules:?}");
            assert!(!hit(r"\\srv\share\a.png"), "対象外の拡張子: {rules:?}");
            assert!(!hit(r"\\srv\share2\a.md"), "別の共有: {rules:?}");
            assert!(!hit(r"C:\a.md"), "共有の外: {rules:?}");
            assert!(!hit(r"C:\a.txt"), "共有の外: {rules:?}");
        }
    }

    /// 設定画面は、分けた 2 つを欄へ入れ、`ext:<拡張子>:<パス>` に組み直して保存する。
    #[test]
    fn ext_part_and_path_condition_rebuild_the_target() {
        for target in [
            r"ext:.md,.txt:\\srv\share",
            r"ext:.md:c:\a",
            r"ext:.md:\\srv\a,b",
        ] {
            let ext = extract_ext_part(target);
            let path = extract_path_condition(target).unwrap();
            assert!(!ext.contains(':'), "{target} → {ext}");
            assert_eq!(format!("ext:{ext}:{path}"), target);
        }
        // パスの前後の空白は、拡張子の側の切り出しに影響しない
        let spaced = r"ext:md: \\srv\share ";
        assert_eq!(extract_ext_part(spaced), "md");
        assert_eq!(extract_path_condition(spaced), Some(r"\\srv\share"));
        assert_eq!(extract_ext_part("ext:md:"), "md");
        assert_eq!(extract_path_condition("ext:md:"), None);
    }

    #[test]
    fn detect_opener_presets_returns_at_least_explorer() {
        let presets = detect_opener_presets();
        assert!(
            presets.iter().any(|p| p.name == "Explorer"),
            "Explorer should always be present"
        );
    }

    #[test]
    fn detect_opener_presets_explorer_fields() {
        let presets = detect_opener_presets();
        let explorer = presets.iter().find(|p| p.name == "Explorer").unwrap();
        // exe はフルパスまたは bare name になるが、ファイル名部分は常に "explorer.exe"
        let file_name = Path::new(&explorer.exe)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        assert_eq!(file_name, "explorer.exe");
        assert_eq!(explorer.args, "");
        assert_eq!(explorer.target, "folder");
    }

    #[test]
    fn find_in_path_returns_none_for_nonexistent() {
        assert!(find_in_path("__snotra_nonexistent_binary_xyz__").is_none());
    }

    // ---- 正準等価（NFC / NFD）の照合（#1399） ----

    /// 「ゲーム」の合成形（NFC）と分解形（NFD・ケ + U+3099）。
    const NFC_GAME: &str = "\u{30B2}\u{30FC}\u{30E0}";
    const NFD_GAME: &str = "\u{30B1}\u{3099}\u{30FC}\u{30E0}";

    fn matched_name(path: &str, is_folder: bool, rules: &[OpenerRule]) -> Option<String> {
        find_matching_tools(path, is_folder, rules)
            .first()
            .map(|t| t.name.clone())
    }

    #[test]
    fn find_matching_tools_path_condition_matches_canonically_equivalent_path() {
        for (cond, path) in [(NFC_GAME, NFD_GAME), (NFD_GAME, NFC_GAME)] {
            let rules = vec![
                make_rule(&format!("folder:c:\\{cond}"), &[("Hit", "hit.exe", "")]),
                make_rule(&format!("ext:.txt:c:\\{cond}"), &[("ExtHit", "e.exe", "")]),
            ];
            assert_eq!(
                matched_name(&format!("C:\\{path}\\sub"), true, &rules).as_deref(),
                Some("Hit"),
                "folder: 条件 {cond:?} / パス {path:?}"
            );
            assert_eq!(
                matched_name(&format!("C:\\{path}\\a.txt"), false, &rules).as_deref(),
                Some("ExtHit"),
                "ext: 条件 {cond:?} / パス {path:?}"
            );
        }
    }

    #[test]
    fn find_matching_tools_boundary_holds_after_composition() {
        // NFC の条件は、NFD で綴った「ゲーム123」に境界の途中で当たってはならない。
        let rules = vec![make_rule(
            &format!("folder:c:\\{NFC_GAME}"),
            &[("Hit", "hit.exe", "")],
        )];
        assert_eq!(
            matched_name(&format!("C:\\{NFD_GAME}123\\x"), true, &rules),
            None
        );
        // NFD の条件で、パスが条件ちょうどで終わる場合は当たる。
        let rules = vec![make_rule(
            &format!("folder:c:\\{NFD_GAME}"),
            &[("Hit", "hit.exe", "")],
        )];
        assert_eq!(
            matched_name(&format!("C:\\{NFC_GAME}"), true, &rules).as_deref(),
            Some("Hit")
        );
    }

    #[test]
    fn find_matching_tools_specificity_counts_composed_length() {
        // 浅い条件を NFD で書くと、生のバイト長は深い NFC の条件より長い（濁点の 3 バイト）。
        // 具体度を合成後の長さで数えるなら、深い方が勝つ。
        let shallow_nfd = "folder:c:\\\u{30B1}\u{3099}";
        let deep_nfc = "folder:c:\\\u{30B2}\\a";
        assert!(
            extract_path_condition(shallow_nfd).unwrap().len()
                > extract_path_condition(deep_nfc).unwrap().len(),
            "前提: 浅い NFD の条件の方が生のバイト長が長い"
        );
        let rules = vec![
            make_rule(shallow_nfd, &[("Shallow", "s.exe", "")]),
            make_rule(deep_nfc, &[("Deep", "d.exe", "")]),
        ];
        assert_eq!(
            matched_name("C:\\\u{30B2}\\a\\b", true, &rules).as_deref(),
            Some("Deep")
        );
    }

    #[test]
    fn find_matching_tools_ext_matches_canonically_equivalent_extension() {
        // 拡張子だけが非 ASCII のルール。NFD で書いた拡張子は、NFD のパスにも NFC のパスにも当たる。
        let ext_nfc = "\u{30B2}";
        let ext_nfd = "\u{30B1}\u{3099}";
        for (rule_ext, path_ext) in [(ext_nfd, ext_nfd), (ext_nfd, ext_nfc), (ext_nfc, ext_nfd)] {
            let rules = vec![make_rule(
                &format!("ext:{rule_ext}"),
                &[("Hit", "hit.exe", "")],
            )];
            assert_eq!(
                matched_name(&format!("C:\\a\\file.{path_ext}"), false, &rules).as_deref(),
                Some("Hit"),
                "ルール {rule_ext:?} / パス {path_ext:?}"
            );
        }
    }

    #[test]
    fn find_matching_tools_composes_the_path_even_for_an_ascii_condition() {
        // U+037E（ギリシャ語の疑問符）は NFC で `;` へ写る。条件が ASCII でもパス側は合成する。
        let rules = vec![make_rule("folder:c:\\a;b", &[("Hit", "hit.exe", "")])];
        assert_eq!(
            matched_name("C:\\a\u{037E}b\\x", true, &rules).as_deref(),
            Some("Hit")
        );
    }

    #[test]
    fn find_matching_tools_does_not_apply_compatibility_decomposition() {
        // 全角の英字は NFKC でしか半角へ写らない。互換分解はしない。
        let rules = vec![make_rule(
            "folder:c:\\\u{FF41}\u{FF42}",
            &[("Hit", "hit.exe", "")],
        )];
        assert_eq!(matched_name("C:\\ab\\x", true, &rules), None);
    }

    #[test]
    fn find_matching_tools_lowercases_before_composing() {
        // `J` + U+030C の合成済みの大文字は無く、小文字の `ǰ`（U+01F0）だけがある。
        // 合成を小文字化より先にすると、両辺が別の綴りに落ちて当たらない。
        for (cond, path) in [("J\u{30C}", "\u{1F0}"), ("\u{1F0}", "J\u{30C}")] {
            let rules = vec![make_rule(
                &format!("folder:c:\\{cond}"),
                &[("Hit", "hit.exe", "")],
            )];
            assert_eq!(
                matched_name(&format!("C:\\{path}\\x"), true, &rules).as_deref(),
                Some("Hit"),
                "条件 {cond:?} / パス {path:?}"
            );
        }
    }

    #[test]
    fn opener_specificity_order_equal_for_canonically_equivalent_conditions() {
        assert_eq!(
            opener_specificity_order(&format!("folder:c:\\{NFC_GAME}")),
            opener_specificity_order(&format!("folder:c:\\{NFD_GAME}"))
        );
        assert_eq!(
            opener_specificity_order(&format!("ext:.txt:c:\\{NFC_GAME}")),
            opener_specificity_order(&format!("ext:.txt:c:\\{NFD_GAME}"))
        );
    }

    #[test]
    fn find_matching_tools_path_condition_trailing_separator() {
        let rules = vec![
            make_rule("folder:C:\\workspace\\", &[("VSCode", "Code.exe", "")]),
            make_rule("folder", &[("Explorer", "explorer.exe", "")]),
        ];
        // 末尾 \ 付き条件は子孫パスにマッチする
        let tools = find_matching_tools("C:\\workspace\\Snotra\\src", true, &rules);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "VSCode");

        // 末尾 / 付き条件でも同様
        let rules2 = vec![make_rule(
            "folder:C:\\workspace/",
            &[("VSCode", "Code.exe", "")],
        )];
        let tools2 = find_matching_tools("C:\\workspace\\project", true, &rules2);
        assert_eq!(tools2.len(), 1);
        assert_eq!(tools2[0].name, "VSCode");
    }

    #[test]
    fn normalize_opener_target_composes_path_condition_and_extensions() {
        // 保存される綴りも合成する（大文字小文字を小文字へ揃えるのと同じ扱い・#1399）。
        assert_eq!(
            normalize_opener_target(&format!("folder:C:\\{NFD_GAME}")),
            format!("folder:c:\\{NFC_GAME}")
        );
        assert_eq!(
            normalize_opener_target(&format!("ext:{NFD_GAME},md:C:\\{NFD_GAME}")),
            format!("ext:.md,.{NFC_GAME}:c:\\{NFC_GAME}")
        );
        // 小文字化を合成より先に置く（`J` + U+030C は `ǰ` に揃う。逆の順では揃わない）。
        assert_eq!(
            normalize_opener_target("folder:C:\\J\u{30C}"),
            "folder:c:\\\u{1F0}"
        );
        assert_eq!(
            normalize_opener_target("ext:J\u{30C}:C:\\J\u{30C}"),
            "ext:.\u{1F0}:c:\\\u{1F0}"
        );
        // 互換分解はしない（パス条件でも拡張子でも）。
        assert_eq!(
            normalize_opener_target("folder:c:\\\u{FF41}"),
            "folder:c:\\\u{FF41}"
        );
        assert_eq!(normalize_opener_target("ext:\u{FF4D}d"), "ext:.\u{FF4D}d");
    }

    #[test]
    fn normalize_openers_merges_canonically_equivalent_rules() {
        // NFC と NFD で書いた同じ条件は 1 つのルールに束ねる。束ねないと照合では同じ具体度になり、
        // 後ろのルールのツールがどのパスでも選ばれなくなる（#1399）。
        let rules = vec![
            make_rule(&format!("folder:c:\\{NFC_GAME}"), &[("A", "a.exe", "")]),
            make_rule(&format!("folder:c:\\{NFD_GAME}"), &[("B", "b.exe", "")]),
        ];
        let normalized = normalize_openers(&rules);
        assert_eq!(normalized.len(), 1, "{normalized:?}");
        let names: Vec<&str> = normalized[0]
            .tools
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(names, ["A", "B"]);
        // 冪等である（読み込みのたびに書き戻さない）。
        assert_eq!(normalize_openers(&normalized), normalized);
    }

    #[test]
    fn normalize_opener_target_folder_path_case_and_slash_normalized() {
        // 大文字小文字が正規化される
        assert_eq!(
            normalize_opener_target("folder:C:\\Workspace"),
            "folder:c:\\workspace"
        );
        // / → \ に正規化される
        assert_eq!(
            normalize_opener_target("folder:c:/workspace"),
            "folder:c:\\workspace"
        );
        // 末尾 \ が除去される
        assert_eq!(
            normalize_opener_target("folder:C:\\workspace\\"),
            "folder:c:\\workspace"
        );
        // ext のパス部分も正規化される
        assert_eq!(
            normalize_opener_target("ext:md:C:/Projects"),
            "ext:.md:c:\\projects"
        );
        // 区切り文字だけのパス条件は汎用ルールに畳み込まれる
        assert_eq!(normalize_opener_target("folder:\\"), "folder");
        assert_eq!(normalize_opener_target("folder:/"), "folder");
    }

    #[test]
    fn is_preset_already_added_case_insensitive() {
        let rules = vec![OpenerRule {
            target: "folder".to_string(),
            tools: vec![OpenerTool {
                name: "Explorer".to_string(),
                exe: "Explorer.EXE".to_string(),
                args: String::new(),
            }],
        }];
        assert!(is_preset_already_added(&rules, "explorer.exe"));
        assert!(!is_preset_already_added(&rules, "Code.exe"));
    }

    #[test]
    fn is_preset_already_added_fullpath_matches_bare_name() {
        // 設定に bare name で保存済みのユーザーが、フルパスのプリセットと照合できる
        let rules = vec![OpenerRule {
            target: "folder".to_string(),
            tools: vec![OpenerTool {
                name: "Explorer".to_string(),
                exe: "explorer.exe".to_string(),
                args: String::new(),
            }],
        }];
        assert!(is_preset_already_added(&rules, r"C:\Windows\explorer.exe"));
        // 逆方向: 設定にフルパス、プリセットが bare name
        let rules_full = vec![OpenerRule {
            target: "folder".to_string(),
            tools: vec![OpenerTool {
                name: "Explorer".to_string(),
                exe: r"C:\Windows\explorer.exe".to_string(),
                args: String::new(),
            }],
        }];
        assert!(is_preset_already_added(&rules_full, "explorer.exe"));
    }
}
