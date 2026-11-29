//! 設定画面のウィンドウを、GPU を使わずに動かす（winit のイベントループ・egui-winit の入力・
//! `snotra-egui-raster` の CPU ラスタ・softbuffer の提示）。
//!
//! eframe + glow をやめたのは、GL ドライバだけで private の working set を約 30 MiB 使っていたため
//! である（`PERFORMANCE.md`「採用: 設定画面を CPU 描画へ置き換える」）。eframe が担っていたことの
//! うち、設定画面が使うものだけをここが持つ: ウィンドウの生成（[`egui::ViewportBuilder`] から）・
//! viewport の情報（位置・最小化）の更新・viewport コマンド（タイトル・閉じる）の処理・閉じる要求と
//! `CancelClose`・再描画の段取り・終了時の通知（[`HostApp::on_exit`]）。入力（IME・DPI・
//! クリップボードを含む）は egui-winit が egui へ写す。
//!
//! **再描画の段取り**: egui の再描画要求（UI スレッドからも、ファイルダイアログのスレッドからも）は
//! `request_repaint` のコールバックで [`UserEvent`] としてイベントループへ送る。ループは最も早い
//! 期限だけを持ち（[`schedule`]）、期限が来たら 1 フレーム描く。**期限は前のフレームから
//! [`MIN_FRAME_INTERVAL`] より早めない**（予約による再描画に限る）——softbuffer の提示は vsync を待たないので、間隔を置かないと
//! 連続描画の間（状態メッセージの表示中・アニメーション中）に CPU を使い切る。

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use snotra_egui_raster::TextureStore;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// 予約による再描画の間隔の下限（約 60 fps）。OS が描き直しを求めたとき（`RedrawRequested`）と最初の
/// フレームは、この下限を通らずにすぐ描く。
const MIN_FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// CPU ラスタゆえ GPU の上限は無い。フォントアトラスの需要を下回らない値（`snotra-egui-runtime` と同じ）。
const MAX_TEXTURE_SIDE: usize = 4096;

/// 提示に続けて失敗したときの再試行の間隔は `MIN_FRAME_INTERVAL << n` で、`n` の上限がこの値（約 1 秒）。
const MAX_PRESENT_RETRY_SHIFT: u32 = 6;

/// 背景の塗り。パネルが全面を覆うので、見えるのはリサイズの瞬間だけである。
const CLEAR_COLOR: u32 = 0x00FF_FFFF;

/// ホストが動かすアプリ。
pub trait HostApp {
    /// 1 フレームの UI を組む。
    fn ui(&mut self, ui: &mut egui::Ui);
    /// ウィンドウを閉じて終わる直前に 1 回呼ぶ。
    fn on_exit(&mut self);
}

/// ホストがウィンドウを開けなかった理由。
#[derive(Debug)]
pub enum HostError {
    EventLoop(winit::error::EventLoopError),
    Window(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::EventLoop(e) => write!(f, "event loop: {e}"),
            HostError::Window(e) => write!(f, "window: {e}"),
        }
    }
}

impl std::error::Error for HostError {}

/// egui の再描画要求。`when` に 1 フレーム描く。
#[derive(Debug)]
struct UserEvent {
    when: Instant,
}

/// ウィンドウと、その描画先。
struct Gfx {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    state: egui_winit::State,
    info: egui::ViewportInfo,
    /// 最初のフレームを提示してから見せる（白い窓が一瞬出るのを避ける）。
    shown: bool,
}

struct Host<A: HostApp> {
    ctx: egui::Context,
    app: A,
    viewport: Option<egui::ViewportBuilder>,
    gfx: Option<Gfx>,
    textures: TextureStore,
    next_repaint: Option<Instant>,
    last_frame: Option<Instant>,
    /// 提示に続けて失敗した回数（再試行の間隔を空けるため。上限は [`MAX_PRESENT_RETRY_SHIFT`]）。
    present_failures: u32,
    /// 起動の失敗（`resumed` の中では `Result` を返せないので、ここへ置いてループを終える）。
    error: Option<String>,
    exiting: bool,
}

/// 期限 `when` に 1 フレーム描くよう `next` を更新する。最も早い期限だけを持ち、前のフレーム
/// （`last_frame`）から [`MIN_FRAME_INTERVAL`] より早めない。
fn schedule(next: &mut Option<Instant>, last_frame: Option<Instant>, when: Instant) {
    let when = last_frame.map_or(when, |last| when.max(last + MIN_FRAME_INTERVAL));
    *next = Some(next.map_or(when, |t| t.min(when)));
}

impl<A: HostApp> Host<A> {
    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<Gfx, String> {
        let builder = self.viewport.take().unwrap_or_default().with_visible(false);
        #[allow(unused_mut)]
        let mut attrs = egui_winit::create_winit_window_attributes(&self.ctx, builder.clone());
        // egui-winit が設定するのは小さいアイコン（タイトルバー）だけである。タスクバーと Alt+Tab に出る
        // 大きいアイコン（`ICON_BIG`）も同じ画像で設定する。
        #[cfg(windows)]
        if let Some(icon) = &builder.icon
            && let Ok(big) =
                winit::window::Icon::from_rgba(icon.rgba.clone(), icon.width, icon.height)
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs.with_taskbar_icon(Some(big));
        }
        let window = Rc::new(event_loop.create_window(attrs).map_err(|e| e.to_string())?);
        egui_winit::apply_viewport_builder_to_window(&self.ctx, &window, &builder);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface =
            softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        let state = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(MAX_TEXTURE_SIDE),
        );
        let mut info = egui::ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
        Ok(Gfx {
            window,
            surface,
            state,
            info,
            shown: false,
        })
    }

    /// 1 フレームを組んで描く。閉じることになったら、アプリへ知らせてループを終える。
    ///
    /// 最小化中（大きさ 0）は描かない。ただし閉じる要求が届いていれば、egui のパスだけを回して
    /// 閉じるかを決める（描かずに返すと、元に戻すまで閉じない）。
    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        if self.exiting {
            return;
        }
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        let size = gfx.window.inner_size();
        let extent = NonZeroU32::new(size.width).zip(NonZeroU32::new(size.height));
        if extent.is_none() && gfx.info.events.is_empty() {
            // 予約は捨てる。残すと過ぎた期限で起き続け、最小化の間 CPU を回し続ける。
            // 元に戻したときの `Resized` が次のフレームを起こす。
            self.next_repaint = None;
            return;
        }
        let now = Instant::now();
        self.last_frame = Some(now);
        self.next_repaint = None;

        egui_winit::update_viewport_info(&mut gfx.info, &self.ctx, &gfx.window, false);
        let mut raw_input = gfx.state.take_egui_input(&gfx.window);
        raw_input.viewports = std::iter::once((egui::ViewportId::ROOT, gfx.info.clone())).collect();
        gfx.info.events.clear();
        let close_requested = raw_input.viewport().close_requested();

        let app = &mut self.app;
        let mut output = self.ctx.run_ui(raw_input, |ui| app.ui(ui));

        gfx.state
            .handle_platform_output(&gfx.window, std::mem::take(&mut output.platform_output));
        let (commands, repaint_delay) = match output.viewport_output.remove(&egui::ViewportId::ROOT)
        {
            Some(v) => (v.commands, v.repaint_delay),
            None => (Vec::new(), Duration::MAX),
        };
        // 閉じる要求のあったフレームで、アプリが `CancelClose` を出さなければ閉じる。
        let canceled = commands.contains(&egui::ViewportCommand::CancelClose);
        let mut actions = Vec::new();
        egui_winit::process_viewport_commands(
            &self.ctx,
            &mut gfx.info,
            commands,
            &gfx.window,
            &mut actions,
        );

        let to_free = snotra_egui_raster::apply_textures_delta(
            &mut self.textures,
            &mut output.textures_delta,
        );
        if let Some((width, height)) = extent {
            let ppp = output.pixels_per_point;
            let clipped = self.ctx.tessellate(std::mem::take(&mut output.shapes), ppp);
            let presented = (|| -> Result<(), softbuffer::SoftBufferError> {
                gfx.surface.resize(width, height)?;
                let mut buffer = gfx.surface.buffer_mut()?;
                buffer.fill(CLEAR_COLOR);
                snotra_egui_raster::rasterize(
                    &mut buffer,
                    width.get() as usize,
                    height.get() as usize,
                    &clipped,
                    &self.textures,
                    ppp,
                );
                buffer.present()
            })();
            match presented {
                Ok(()) => {
                    self.present_failures = 0;
                    if !gfx.shown {
                        gfx.window.set_visible(true);
                        gfx.shown = true;
                    }
                }
                // 提示に失敗したフレームは捨てて描き直す。続けて失敗するなら間隔を倍々に空ける
                // （上限は [`MAX_PRESENT_RETRY_SHIFT`]）。失敗し続けても CPU を回し続けないため。
                Err(_) => {
                    let backoff = MIN_FRAME_INTERVAL * (1 << self.present_failures);
                    self.present_failures =
                        (self.present_failures + 1).min(MAX_PRESENT_RETRY_SHIFT);
                    schedule(&mut self.next_repaint, self.last_frame, now + backoff);
                }
            }
        }
        for id in &to_free {
            self.textures.remove(id);
        }

        if close_requested && !canceled {
            self.exiting = true;
            self.app.on_exit();
            event_loop.exit();
            return;
        }
        // `ViewportCommand::Close`（Escape）は `info.events` に積まれ、次のフレームで閉じる要求として判定する。
        if !gfx.info.events.is_empty() {
            schedule(&mut self.next_repaint, self.last_frame, now);
        }
        // 最小化中は、egui が求める再描画（アニメーションなど）を予約しない（描く先が無い）。
        // 期限の無い待ち（`Duration::MAX`）は足すと桁あふれするので、足せないものは予約しない。
        if extent.is_some()
            && let Some(when) = now.checked_add(repaint_delay)
        {
            schedule(&mut self.next_repaint, self.last_frame, when);
        }
    }
}

impl<A: HostApp> ApplicationHandler<UserEvent> for Host<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        match self.create_window(event_loop) {
            Ok(gfx) => {
                self.gfx = Some(gfx);
                // 見えないウィンドウには `RedrawRequested` が来ないことがあるので、最初のフレームはここで描く。
                self.frame(event_loop);
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        schedule(&mut self.next_repaint, self.last_frame, event.when);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::RedrawRequested) {
            // egui の入力へは渡さない（渡すと再描画の応答が次の再描画を呼び、描画が止まらなくなる・
            // `snotra-egui-runtime/CLAUDE.md` の同じ規則）。OS が描き直しを求めたので、すぐ描く。
            self.frame(event_loop);
            return;
        }
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        let response = gfx.state.on_window_event(&gfx.window, &event);
        if matches!(event, WindowEvent::CloseRequested) {
            // 次のフレームで、アプリが `CancelClose` を出すかを見る。
            gfx.info.events.push(egui::ViewportEvent::Close);
            schedule(&mut self.next_repaint, self.last_frame, Instant::now());
        } else if response.repaint {
            schedule(&mut self.next_repaint, self.last_frame, Instant::now());
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(when) = self.next_repaint
            && when <= Instant::now()
        {
            self.frame(event_loop);
        }
        // **`exit` の後は眠らない。** `exit` を呼んだ後に `Wait` で眠ると、次のメッセージが来るまで
        // ループが終わらず、閉じてからプロセスが消えるまで 0.7〜3.9 秒かかった（実測）。閉じる判定は
        // この関数の中の `frame` で起きるので、判定の後でここを見る。
        let flow = if self.exiting {
            ControlFlow::Poll
        } else {
            match self.next_repaint {
                Some(when) => ControlFlow::WaitUntil(when),
                None => ControlFlow::Wait,
            }
        };
        event_loop.set_control_flow(flow);
    }
}

/// `viewport` のウィンドウを開き、閉じるまでアプリを動かす。`setup` はウィンドウを開く前に
/// 1 回呼ばれ、フォントや見た目を `Context` へ設定してアプリを返す。
pub fn run<A: HostApp>(
    viewport: egui::ViewportBuilder,
    setup: impl FnOnce(&egui::Context) -> A,
) -> Result<(), HostError> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(HostError::EventLoop)?;
    let ctx = egui::Context::default();
    let proxy = event_loop.create_proxy();
    ctx.set_request_repaint_callback(move |info| {
        // ループが既に終わっていれば送れない。そのときは描く先も無いので捨てる。
        if let Some(when) = Instant::now().checked_add(info.delay) {
            let _ = proxy.send_event(UserEvent { when });
        }
    });
    let app = setup(&ctx);
    let mut host = Host {
        ctx,
        app,
        viewport: Some(viewport),
        gfx: None,
        textures: TextureStore::default(),
        next_repaint: None,
        last_frame: None,
        present_failures: 0,
        error: None,
        exiting: false,
    };
    event_loop
        .run_app(&mut host)
        .map_err(HostError::EventLoop)?;
    match host.error {
        Some(e) => Err(HostError::Window(e)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{MIN_FRAME_INTERVAL, schedule};
    use std::time::{Duration, Instant};

    #[test]
    fn schedule_keeps_the_earliest_deadline() {
        let now = Instant::now();
        let mut next = None;
        schedule(&mut next, None, now + Duration::from_millis(50));
        schedule(&mut next, None, now + Duration::from_millis(20));
        schedule(&mut next, None, now + Duration::from_millis(80));
        assert_eq!(next, Some(now + Duration::from_millis(20)));
    }

    #[test]
    fn schedule_does_not_come_sooner_than_the_frame_interval() {
        // vsync の無い提示で連続描画が CPU を使い切らないよう、前のフレームから間隔を置く。
        let last = Instant::now();
        let mut next = None;
        schedule(&mut next, Some(last), last);
        assert_eq!(next, Some(last + MIN_FRAME_INTERVAL));
        // 間隔より遅い期限はそのまま。
        let later = last + MIN_FRAME_INTERVAL * 3;
        let mut next = None;
        schedule(&mut next, Some(last), later);
        assert_eq!(next, Some(later));
    }
}
