use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, PostThreadMessageW, WM_CONTEXTMENU, WM_ENDSESSION, WM_QUERYENDSESSION,
};

use super::WM_TRAY_ICON;

std::thread_local! {
    /// OS の終了の知らせで保存するための `AppHandle`（#1666）。**platform スレッドだけが持つ**——
    /// このウィンドウプロシージャはそのスレッドで呼ばれる。`platform_thread_loop` がウィンドウを
    /// 作る前に入れる。
    static SHUTDOWN_APP: std::cell::RefCell<Option<tauri::AppHandle>> =
        const { std::cell::RefCell::new(None) };
}

/// `platform_thread_loop` が、ウィンドウを作る前に 1 度だけ呼ぶ。
pub(super) fn set_shutdown_app(app: tauri::AppHandle) {
    SHUTDOWN_APP.with(|a| *a.borrow_mut() = Some(app));
}

/// OS のシャットダウン・サインアウト・Restart Manager の終了の知らせで、履歴と `icons.bin` を
/// 保存する（#1666）。これまで保存はトレイの終了・`/q`・アップデートの前にしか無く、OS に巻き込まれて
/// 終わると何も書かれなかった。
///
/// **受けるのはこの platform スレッドのウィンドウである**（親を持たない最上位ウィンドウなので、
/// 終了の知らせのブロードキャストが届く）。tao のイベントループのスレッドで受けない理由は 2 つある:
/// tao は `WM_ENDSESSION` で `std::process::exit(0)` するので、その前に走る `RunEvent::Exit` は
/// イベントハンドラの再入として届きうる（release は `panic = "abort"` で、保存の前に落ちる）。そして
/// UI のスレッドで engine のロックを待たない（#1123）。
///
/// **主は `WM_QUERYENDSESSION` である。** OS はすべての最上位ウィンドウへ問い合わせ、返答を待って
/// から `WM_ENDSESSION` を送るので、ここで返答の前に保存し終えれば、tao の `exit(0)` より先に終わる。
/// 終了が後で取り消されても、早めに保存しただけで害は無い。`WM_ENDSESSION`（終了する側）でも
/// もう一度呼ぶ——問い合わせを経ずに終わる経路のための保険で、アイコンは `save_if_dirty` ゆえ
/// 2 回目は書かない。**この保険は効くとは限らない**——同じ `WM_ENDSESSION` で tao のスレッドが
/// `exit(0)` するので、保存の途中で終わりうる（保存は一時ファイルからの置き換えなので、本体は壊れない）。
fn flush_on_session_end() {
    SHUTDOWN_APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            crate::flush_persistent_state(app);
        }
    });
}

/// **メッセージの処理を削る・変える前に、そのメッセージが届く全経路を列挙する**——同じメッセージでも
/// 発火源が複数ある（`WM_CONTEXTMENU` はマウス右クリックとキーボード操作の両経路で届く）。
/// 問題の経路だけを消すつもりで、別の経路も一緒に消える。
pub(super) unsafe extern "system" fn platform_default_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        // Shell may deliver WM_TRAY_ICON via SendMessage (bypassing GetMessageW queue).
        // Re-post it as a thread message so the message loop can handle it.
        if msg == WM_TRAY_ICON {
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_TRAY_ICON, wparam, lparam);
            return LRESULT(0);
        }
        if msg == WM_QUERYENDSESSION {
            flush_on_session_end();
            // 終了を妨げない（真を返す）。
            return LRESULT(1);
        }
        if msg == WM_ENDSESSION && wparam.0 != 0 {
            flush_on_session_end();
            return LRESULT(0);
        }
        // Keyboard-triggered context menu (Shift+F10 / Application key on tray icon focus)
        // is delivered as direct WM_CONTEXTMENU to this window proc, NOT through uCallbackMessage.
        // Re-post as WM_TRAY_ICON with NOTIFYICON_VERSION_4 lParam format so the message loop
        // can route it through handle_tray_message.
        // lParam format: LOWORD = event (WM_CONTEXTMENU), HIWORD = icon ID (1)
        if msg == WM_CONTEXTMENU {
            let synthesized = LPARAM(((1_isize) << 16) | (WM_CONTEXTMENU as isize));
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_TRAY_ICON, wparam, synthesized);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
