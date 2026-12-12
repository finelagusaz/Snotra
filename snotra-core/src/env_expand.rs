//! 環境変数 `%VAR%` の展開と、8.3 短縮名を長い形へ直す処理。
//!
//! 起動（`src-tauri` の `launch_exec_core`）と、走査の除外（`indexer/scan.rs`）の `path:` が使う。
//! どちらも失敗したら入力をそのまま返し、呼び出し側は失敗を区別しない。

/// 環境変数 `%VAR%` を展開する（Win32 `ExpandEnvironmentStringsW`）。未定義の変数は `%VAR%` のまま残る。
/// 非 Windows は素通し。
pub fn expand_env(input: &str) -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
        use windows::core::HSTRING;
        let src = HSTRING::from(input);
        unsafe {
            let needed = ExpandEnvironmentStringsW(&src, None);
            if needed == 0 {
                return input.to_string();
            }
            let mut buf = vec![0u16; needed as usize];
            let written = ExpandEnvironmentStringsW(&src, Some(&mut buf));
            if written == 0 {
                return input.to_string();
            }
            // 末尾 NUL を除いて UTF-16 → String。**書込長はバッファ長で clamp してからスライスする**
            // ——環境変数の値が 2 呼び出しの間に伸びると written > buf.len() になり、境界外 panic が
            // release（`panic = "abort"`）ではプロセス abort になる（#394）。
            let len = (written as usize).saturating_sub(1).min(buf.len());
            String::from_utf16_lossy(&buf[..len])
        }
    }
    #[cfg(not(windows))]
    {
        input.to_string()
    }
}

/// 8.3 短縮名を含むパスを長い形へ直す（Win32 `GetLongPathNameW`）。パスが存在しない・読めないなど、
/// 直せなければ入力をそのまま返す。
///
/// **`~` を含まないパスでは呼ばない。** 到達できない UNC では呼び出しが止まりうるので、短縮名でありえない
/// パスでは払わない。
pub fn long_path(input: &str) -> String {
    if !input.contains('~') {
        return input.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetLongPathNameW;
        use windows::core::HSTRING;
        let src = HSTRING::from(input);
        unsafe {
            let needed = GetLongPathNameW(&src, None);
            if needed == 0 {
                return input.to_string();
            }
            let mut buf = vec![0u16; needed as usize];
            let written = GetLongPathNameW(&src, Some(&mut buf));
            // 成功時の戻り値は NUL を含まない長さ。2 呼び出しの間に伸びたら（written >= buf.len()）諦める。
            if written == 0 || written as usize >= buf.len() {
                return input.to_string();
            }
            String::from_utf16_lossy(&buf[..written as usize])
        }
    }
    #[cfg(not(windows))]
    {
        input.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_env_leaves_an_undefined_variable_as_written() {
        let s = "%SNOTRA_SURELY_UNDEFINED_VARIABLE_1632%\\x";
        assert_eq!(expand_env(s), s);
    }

    #[test]
    fn long_path_returns_the_input_for_a_missing_path() {
        let s = "C:\\snotra-surely-missing-1632\\ABCDEF~1\\x";
        assert_eq!(long_path(s), s);
    }

    #[test]
    fn long_path_does_not_touch_a_path_without_a_tilde() {
        assert_eq!(long_path("C:\\Windows"), "C:\\Windows");
    }

    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 短縮名が取れる機でだけ確かめる（8.3 名の生成はボリュームの設定に依る）。
    #[cfg(windows)]
    #[test]
    fn long_path_expands_a_short_name_when_the_volume_has_one() {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        use windows::core::HSTRING;
        let dir = std::env::temp_dir().join(format!("snotra_env_expand_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let long = dir.join("long directory name for 1632");
        std::fs::create_dir_all(&long).unwrap();
        let _cleanup = Cleanup(dir);
        let long_s = long.to_string_lossy().into_owned();
        let src = HSTRING::from(long_s.as_str());
        let mut buf = vec![0u16; 1024];
        let n = unsafe { GetShortPathNameW(&src, Some(&mut buf)) } as usize;
        if n == 0 || n >= buf.len() {
            return;
        }
        let short = String::from_utf16_lossy(&buf[..n]);
        if !short.contains('~') {
            return; // このボリュームは 8.3 名を作らない
        }
        assert_eq!(
            long_path(&short).to_lowercase(),
            long_s.to_lowercase(),
            "short={short}"
        );
    }
}
