
#[cfg(test)]
#[cfg(windows)]
mod probe_eval {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("probe-eval-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn is_folder(dir: &Path, name: &str) -> bool {
        read_dir_entries(dir, "", SearchMode::Substring, true)
            .unwrap()
            .into_iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("{name} not listed"))
            .is_folder
    }

    fn mklink_j(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn probe_junction_to_dir_is_folder() {
        let d = tmp("j");
        fs::create_dir_all(d.join("t")).unwrap();
        assert!(mklink_j(&d.join("linked"), &d.join("t")), "probe setup: mklink /J");
        assert!(is_folder(&d, "linked"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn probe_broken_junction_is_not_folder() {
        let d = tmp("jb");
        assert!(mklink_j(&d.join("broken"), &d.join("missing")), "probe setup: mklink /J");
        assert!(!is_folder(&d, "broken"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn probe_symlink_to_dir_is_folder_and_file_link_is_not() {
        let d = tmp("s");
        fs::create_dir_all(d.join("t")).unwrap();
        fs::write(d.join("real.txt"), "").unwrap();
        std::os::windows::fs::symlink_dir(d.join("t"), d.join("linked")).expect("probe setup: symlink_dir");
        std::os::windows::fs::symlink_file(d.join("real.txt"), d.join("fl.txt")).expect("probe setup: symlink_file");
        std::os::windows::fs::symlink_dir(d.join("missing"), d.join("broken")).expect("probe setup: broken");
        assert!(is_folder(&d, "linked"), "dir symlink");
        assert!(!is_folder(&d, "fl.txt"), "file symlink");
        assert!(!is_folder(&d, "broken"), "broken symlink");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn probe_plain_dir_and_file_unchanged() {
        let d = tmp("p");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.txt"), "").unwrap();
        assert!(is_folder(&d, "sub"));
        assert!(!is_folder(&d, "a.txt"));
        let _ = fs::remove_dir_all(&d);
    }
}
