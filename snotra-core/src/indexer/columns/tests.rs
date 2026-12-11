//! 派生データのテスト——導出が潰し方とマスクの順序を保つこと。

use super::*;

/// **マスクは潰す前の完全な文字列から導出する**（順序の不変条件・[`derive_entry_collapsed`]）。
///
/// 潰した後に取ると、`lower_name` が `None` へ潰れた件は `name` から、file name が
/// `SameAsLowerName` / `Absent` へ潰れた件は `file_char_mask(None) == 0` から取ることに
/// なり、**pre-filter が false negative を出してその経路のエントリだけが検索でヒット
/// しなくなる**。結果は「それらしく」出るので挙動テストでは検出されない——ここで潰れた件の
/// マスクを、潰す前の文字列から取ったマスクと直接突き合わせる。
///
/// `derive_columns` は I/O を持たないので temp dir を要さない。
#[test]
fn derived_masks_come_from_the_uncollapsed_strings() {
    let entries = vec![
        // 両方潰れない: `name` に大文字、file name は拡張子ぶん `lower_name` と別。
        AppEntry {
            name: "Tool".to_string(),
            target_path: "C:\\bin\\Tool.exe".to_string(),
            is_folder: false,
        },
        // file name が `lower_name` と同一 → `SameAsLowerName` へ潰れる。
        AppEntry {
            name: "Docs".to_string(),
            target_path: "C:\\Docs".to_string(),
            is_folder: true,
        },
        // `name` が既に小文字 → `lower_names[2]` は `None` へ潰れる。
        AppEntry {
            name: "notes".to_string(),
            target_path: "C:\\bin\\notes.txt".to_string(),
            is_folder: false,
        },
        // file name 成分が無い → `Absent`（マスクは 0 が正しい唯一の件）。
        AppEntry {
            name: "Root".to_string(),
            target_path: "C:\\".to_string(),
            is_folder: true,
        },
    ];

    let derived = derive_columns(entries);

    // 前提: 潰れることを先に固定する（潰れなくなればこのテストは自明に通ってしまう）。
    assert_eq!(
        derived.lower_names.iter().collect::<Vec<_>>(),
        vec![Some("tool"), Some("docs"), None, Some("root")]
    );
    assert_eq!(
        derived.lower_file_names.iter().collect::<Vec<_>>(),
        vec![
            LowerFileSlot::Text("tool.exe"),
            LowerFileSlot::SameAsLowerName,
            LowerFileSlot::Text("notes.txt"),
            LowerFileSlot::Absent,
        ]
    );

    // 本題: マスクは潰す前の文字列に対応する。
    assert_eq!(derived.char_masks[0], name_char_mask("tool"));
    assert_eq!(derived.char_masks[1], name_char_mask("docs"));
    assert_eq!(
        derived.char_masks[2],
        name_char_mask("notes"),
        "`None` へ潰れた件も、マスクは潰す前の \"notes\" から取る"
    );
    assert_eq!(derived.char_masks[3], name_char_mask("root"));

    assert_eq!(
        derived.file_name_char_masks[0],
        file_char_mask(Some("tool.exe"))
    );
    assert_eq!(
        derived.file_name_char_masks[1],
        file_char_mask(Some("docs")),
        "`SameAsLowerName` へ潰れた件も、マスクは潰す前の \"docs\" から取る"
    );
    assert_ne!(
        derived.file_name_char_masks[1], 0,
        "潰した後に取ると `file_char_mask(None) == 0` になる"
    );
    assert_eq!(
        derived.file_name_char_masks[2],
        file_char_mask(Some("notes.txt"))
    );
    assert_eq!(
        derived.file_name_char_masks[3], 0,
        "file name 成分が無い件だけが 0 である"
    );
}
