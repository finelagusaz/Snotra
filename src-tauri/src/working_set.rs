//! 非表示アイドル時に自プロセスの working set を回収する。
//!
//! hide 経路（`egui_shell::hide_egui_main` 合流点）で Win32 `EmptyWorkingSet` を自プロセスへ
//! 能動適用し、hide 直後の物理 RSS を即時に削減する。
//! 削るのは working set であって commit ではない。
//!
//! - **子孫は辿らない**（#1444）。Snotra から起動したアプリと、設定サイドカーが開いたブラウザ等も
//!   子孫に入る。辿ると、それらが起動の最中と、以後の hide のたびに working set を失う。
//! - **設定サイドカーは trim しない**（`PERFORMANCE.md`「採用: 設定サイドカーへの hide の trim をやめる」）。
//!   CPU 描画化（#1557）後は回収量が小さく、操作開始直前の退避による再 fault やロック・生ハンドル管理に
//!   見合わないため。
//! - show 時は OS がページを透過的に re-fault するため、逆操作（untrim）は不要かつ存在しない。
//! - イベントループから直に呼んでよい。`EmptyWorkingSet` はスレッドを問わず、自プロセスの擬似ハンドルだけで
//!   完結する。
//! - best-effort: `EmptyWorkingSet` の失敗は黙って見送る（失敗しても「メモリが減らない」だけで
//!   機能影響はない）。release は `panic = "abort"` のため、ここでは panic させない
//!   （`unwrap`/`expect`/添字を使わない）。

/// 自プロセスの working set をトリミングする（Windows）。
#[cfg(windows)]
pub(crate) fn trim_idle_working_set() {
    use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;

    // 擬似ハンドルは閉じなくてよい。
    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}

/// 非 Windows: no-op（working set 制御 API が存在しない）。
#[cfg(not(windows))]
pub(crate) fn trim_idle_working_set() {}
