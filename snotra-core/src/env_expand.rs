//! 環境変数 `%VAR%` の展開と、8.3 短縮名を長い形へ直す処理。
//!
//! 走査の除外の `path:` が、起動の実行ファイル・引数と同じ展開を通すために core に置く。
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

/// 8.3 短縮名を含むパスを長い形へ直す（Win32 `GetLongPathNameW`）。読めないなど、直せなければ入力を
/// そのまま返す。
///
/// **末尾の成分が存在しなくても、存在する先頭までは直す。** 除外の `path:` は、ディスク上と綴りの違う
/// 成分（Unicode の合成・分解の違い）や、まだ無いフォルダを指しうる。丸ごと諦めると、短縮名の祖先が
/// 長い形の根と食い違い、除外が黙って効かなくなる。
///
/// **`~` を含まないパスでは呼ばない。** 到達できない UNC では呼び出しが止まりうるので、短縮名でありえない
/// パスでは払わない。先頭へ遡るのも「見つからない」で失敗したときだけにする。
pub fn long_path(input: &str) -> String {
    if !input.contains('~') {
        return input.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
        let mut head_end = input.len();
        loop {
            match get_long_path(&input[..head_end]) {
                Ok(long) => return format!("{long}{}", &input[head_end..]),
                Err(e) if e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND => {}
                Err(_) => return input.to_string(),
            }
            // 末尾の成分を 1 つ外す。外した残りに `~` が無ければ、直すものは無い。
            match input[..head_end].rfind(['\\', '/']) {
                Some(i) if input[..i].contains('~') => head_end = i,
                _ => return input.to_string(),
            }
        }
    }
    #[cfg(not(windows))]
    {
        input.to_string()
    }
}

/// `GetLongPathNameW` の 1 回分。失敗したら `GetLastError` を返す。
#[cfg(windows)]
fn get_long_path(input: &str) -> Result<String, windows::Win32::Foundation::WIN32_ERROR> {
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};
    use windows::Win32::Storage::FileSystem::GetLongPathNameW;
    use windows::core::HSTRING;
    let src = HSTRING::from(input);
    unsafe {
        let needed = GetLongPathNameW(&src, None);
        if needed == 0 {
            return Err(GetLastError());
        }
        let mut buf = vec![0u16; needed as usize];
        let written = GetLongPathNameW(&src, Some(&mut buf));
        if written == 0 {
            return Err(GetLastError());
        }
        // 成功時の戻り値は NUL を含まない長さ。2 呼び出しの間に伸びたら（written >= buf.len()）諦める。
        if written as usize >= buf.len() {
            return Err(ERROR_INSUFFICIENT_BUFFER);
        }
        Ok(String::from_utf16_lossy(&buf[..written as usize]))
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
        // 期待値は `temp_dir()` から作らない（一時フォルダ自体が短縮名で返る機がある）。
        let expected = std::fs::canonicalize(&long).unwrap();
        let expected = expected.to_string_lossy();
        let expected = expected
            .strip_prefix(r"\\?\")
            .unwrap_or(&expected)
            .to_lowercase();
        assert_eq!(long_path(&short).to_lowercase(), expected, "short={short}");

        // 末尾の成分が無くても、在る先頭までは直し、無い成分はそのまま後ろに付ける。
        assert_eq!(
            long_path(&format!(r"{short}\missing\Cafe")).to_lowercase(),
            format!(r"{expected}\missing\cafe"),
            "short={short}"
        );
    }
}
