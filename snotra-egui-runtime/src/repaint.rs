//! 即時／遅延 repaint を Tauri イベントループへ配送する worker（ウィンドウごと 1 スレッド）。
//! gate を迂回しない要求の配送は、容量 2 のトークンバケツで間引く（下限間隔 T＝モニターのリフレッシュレート・
//! 取得失敗時 60Hz・contract-design spec 契約②・#737・#1617）。洪水の間は T に 1 枚、間が空いた後は 2 枚まで
//! 即時に出る。gate は要求 deadline を**早めも取りこぼしもしない**。gate を迂回する要求
//! （`WindowWaker::wake_bypassing_gate`・#1612）は deadline で配送し、後続を迂回の時刻より後へは押さない。
//! 外部からウィンドウを起こす公開ハンドル `WindowWaker`（`EguiRuntime::attach` の戻り値）もここが所有する。

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use tauri_runtime::{UserEvent, window::WindowId};
use tauri_runtime_wry::{Message, WindowMessage, tao::event_loop::EventLoopProxy};

use crate::stderr_line::trace_line;

enum SchedulerMessage {
    /// `bypass_gate` が真の要求は、下限間隔（gate）を待たずに deadline で配送する
    /// （`WindowWaker::wake_bypassing_gate`・#1612）。
    Request {
        deadline: Instant,
        bypass_gate: bool,
    },
    Stop,
}

/// ウィンドウを外部（別スレッド・別ウィンドウ・Tauri イベントリスナー）から起こすハンドル。
/// `EguiRuntime::attach` がウィンドウごとに 1 つ返す（#671 PR D）。
///
/// **ウィンドウごとの `egui::Context` を clone して外へ配る代わりに、repaint worker への送信側
/// だけを渡す。** 前者は Context に括り付いた repaint callback ごと clone するため、
/// callback が握る `RepaintScheduler` の Arc がウィンドウの `Destroyed` を越えて生き残り、
/// `SchedulerInner::drop`（stop + join）を止めていた。
///
/// このハンドルは `RepaintScheduler` の Arc を持たないため、**永久保持しても停止を
/// 妨げない**——`SchedulerInner::drop` は `Stop` を明示送信してから join するので、
/// チャネルの切断（全 Sender の drop）を待たない。
///
/// **活性化前の `wake()` は queue される**（イベントループがウィンドウを活性化した直後に 1 回
/// 描画要求として現れる）。活性化自身も `request(ZERO)` を撃つため実効差は無い。
#[derive(Clone)]
pub struct WindowWaker {
    sender: Sender<SchedulerMessage>,
}

impl WindowWaker {
    /// 次フレームを要求する。ウィンドウが既に破棄されていれば無害な no-op
    /// （失敗を呼び出し側へ伝えないのが契約——呼び出し点は wake の成否を分岐しない）。
    pub fn wake(&self) {
        self.request(Duration::ZERO, false);
    }

    /// 次フレームを、配送の下限間隔（gate）を待たずに要求する（#1612）。
    ///
    /// 使ってよいのは、**呼ばれる数が打鍵の速さに比例し、ポインタ移動などの入力の洪水に
    /// 比例しない**要求だけである（契約②の上限は、洪水を刻みで間引くためにある）。
    /// 配送した後もバケツを進めるが、後続の gate を待つ要求をこの時刻より後へは押さない
    /// （迂回が続けて来ても積み重ならない・`DispatchSlot::dispatched`）。
    pub fn wake_bypassing_gate(&self) {
        self.request(Duration::ZERO, true);
    }

    fn request(&self, delay: Duration, bypass_gate: bool) {
        let _ = self.sender.send(SchedulerMessage::Request {
            deadline: Instant::now() + delay,
            bypass_gate,
        });
    }

    fn stop(&self) {
        let _ = self.sender.send(SchedulerMessage::Stop);
    }
}

/// wake 経路の受信側。`attach`（任意スレッド）が作り、活性化時にイベントループで
/// `RepaintScheduler::new` が消費する。worker 用の送信側を同梱するのは、活性化側が
/// 送信側を別経路で受け取らずに済むため（`attach` は送信側を呼び出し元へ返す）。
pub(crate) struct WakeReceiver {
    sender: Sender<SchedulerMessage>,
    receiver: Receiver<SchedulerMessage>,
}

/// wake 経路の 1 対を作る（`EguiRuntime::attach` がウィンドウごとに呼ぶ）。
pub(crate) fn wake_channel() -> (WindowWaker, WakeReceiver) {
    let (sender, receiver) = mpsc::channel();
    (
        WindowWaker {
            sender: sender.clone(),
        },
        WakeReceiver { sender, receiver },
    )
}

/// repaint 原因列を 1 行の trace 文字列へ（`file:line reason` を `; ` 区切り）。
///
/// 空列は `-` を返す——「原因が無い（入力イベント起因のフレーム）」と「トレースが
/// 壊れた」を出力で区別するため。`RepaintCause` の `Display` は `{file}:{line} {reason}`。
pub(crate) fn format_repaint_causes(causes: &[egui::RepaintCause]) -> String {
    if causes.is_empty() {
        return "-".to_owned();
    }
    causes
        .iter()
        .map(|cause| cause.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// 60Hz の配送間隔（ナノ秒）。取得失敗時のフォールバック（#737・ユーザー合意 2026-07-26）。
const FALLBACK_INTERVAL_NANOS: u64 = 1_000_000_000 / 60;

/// リフレッシュレート(Hz)から配送の下限間隔へ（契約②・#737）。
/// 0/1 は DEVMODE の慣習で「取得できていない」を意味する番兵値なので None
/// （呼び出し側 `set_min_interval` が 60Hz へフォールバックする）。
fn interval_from_hz(hz: u32) -> Option<Duration> {
    // 上限 1000Hz: 異常値（間隔 0ns で gate が無効化する類）を防ぐ現実的な天井（レビュー L4）。
    (2..=1_000)
        .contains(&hz)
        .then(|| Duration::from_nanos(1_000_000_000u64 / u64::from(hz)))
}

/// 次の dispatch 予定時刻（契約②・#737）: 要求 deadline と gate（`DispatchSlot::gate`。
/// トークンバケツが次の 1 枚を出せる最初の時刻）の遅い方。gate は「要求より早く配送しすぎない」制御であって、
/// **要求 deadline を早めも取りこぼしもしない**——契約②が契約③の「armed の間は毎フレーム
/// 再要求する」規範と両立する根拠がこれである（gate より遅い予約を早める機構でもない）。
///
/// **契約③を「予約はフレーム 1 枚以上を約束する」と要約してはならない**——その表現は
/// #711 で偽と判明して撤回された（予約は単一スロット（`DispatchSlot`）で、より早い要求が
/// 割り込むと後の deadline は消える）。gate の性質と予約の消失は別の話である。
fn pace(deadline: Instant, gate: Instant) -> Instant {
    deadline.max(gate)
}

/// 間が空いた後に、gate を待たずに続けて出せる dispatch の枚数（トークンバケツの容量・#1617）。
///
/// 2 にしてあるのは、打鍵のフレームとその直後の 1 枚（egui の後続パスや結果の wake）を、1 刻み
/// 待たせずに出すためである。洪水の間の率は容量に依らず 1 刻みに 1 枚で、容量が決めるのは洪水の
/// 始まりに続けて出る枚数だけである（窓 W の中の dispatch は W/T + 容量 枚以下）。
const BURST: u32 = 2;

/// worker ループの予約と gate（proxy を持たない純粋な状態機械・#1612）。
///
/// 予約は単一スロット（#711）で、deadline と「gate を迂回するか」のフラグを 1 値で持つ。
/// フラグは dispatch までに届いた gate を待つ要求と畳まれても保ち（OR）、dispatch で予約ごと落ちる。
///
/// gate は容量 `BURST` のトークンバケツを GCRA（理論上の到着時刻 `tat` だけで表す形）で持つ（#1617）。
/// 迂回しない dispatch は `tat − (BURST−1)·T` を過ぎていれば出せて、出すたび `tat` を 1 刻み進める。
struct DispatchSlot {
    pending: Option<(Instant, bool)>,
    /// GCRA の理論上の到着時刻。下限間隔 T で出し続けたときの、次の 1 枚の予定時刻にあたる。
    tat: Instant,
}

impl DispatchSlot {
    /// 初期の `tat` は起動時刻——活性化直後のフレーム（ウォームアップ）は遅らせない。
    fn new(now: Instant) -> Self {
        Self {
            pending: None,
            tat: now,
        }
    }

    /// 迂回しない要求を出せる最初の時刻（契約②の gate）。
    fn gate(&self, min_interval: Duration) -> Instant {
        // 引けないのは `tat` が時計の起点に近い場合だけで、そのときは遅い側（`tat`）を取る。
        self.tat
            .checked_sub(min_interval * (BURST - 1))
            .unwrap_or(self.tat)
    }

    /// 要求を予約へ畳む。deadline は早い方（後の deadline は消える・#711）、フラグは OR。
    fn request(&mut self, deadline: Instant, bypass_gate: bool) {
        self.pending = Some(match self.pending {
            Some((current, current_bypass)) => {
                (current.min(deadline), current_bypass || bypass_gate)
            }
            None => (deadline, bypass_gate),
        });
    }

    /// 次の dispatch 予定時刻。迂回の予約なら deadline、そうでなければ `pace`。予約が無ければ None。
    fn target(&self, min_interval: Duration) -> Option<Instant> {
        self.pending.map(|(deadline, bypass_gate)| {
            if bypass_gate {
                deadline
            } else {
                pace(deadline, self.gate(min_interval))
            }
        })
    }

    /// 予約のフラグ（予約が無ければ None）。
    fn pending_bypass_gate(&self) -> Option<bool> {
        self.pending.map(|(_, bypass_gate)| bypass_gate)
    }

    /// dispatch した: 予約をフラグごと空にし、バケツを進める。
    ///
    /// 迂回しない dispatch はトークンを 1 つ使う（`tat` を 1 刻み進める）。迂回の dispatch は `tat` を
    /// `now + T` より先へは進めないので、gate（`tat − T`）は迂回の時刻を超えず、後続の迂回しない要求を
    /// 迂回の時刻より後へは押さない——迂回の要求は打鍵の速さに比例して続けて来るので、1 枚ずつ積むと
    /// gate を待つ要求が後ろへ押され続ける（#1617）。
    fn dispatched(&mut self, now: Instant, min_interval: Duration, bypass_gate: bool) {
        self.pending = None;
        self.tat = if bypass_gate {
            self.tat.max(now + min_interval)
        } else {
            self.tat.max(now) + min_interval
        };
    }
}

#[derive(Clone)]
pub(crate) struct RepaintScheduler {
    inner: Arc<SchedulerInner>,
}

struct SchedulerInner {
    waker: WindowWaker,
    worker: Mutex<Option<JoinHandle<()>>>,
    /// 配送の下限間隔（ナノ秒・契約②・#737）。worker が gate を判定するたび読む level-triggered 値。
    /// 書き手は plugin（活性化時 + モニター変化時 + `Focused(true)`・`runtime.rs`）。
    /// clone は worker スレッド生成**前**に作って closure へ渡してある（`wake_channel` と同じ順序制約
    /// ——`SchedulerInner` は spawn 後に構築されるため、ここ経由では worker から読めない）。
    min_interval_nanos: Arc<AtomicU64>,
}

impl RepaintScheduler {
    /// worker を起動する。`wake` は `attach` が作った受信側（`wake_channel`）。
    pub(crate) fn new<T: UserEvent>(
        proxy: EventLoopProxy<Message<T>>,
        window_id: WindowId,
        wake: WakeReceiver,
    ) -> Self {
        let WakeReceiver { sender, receiver } = wake;
        let min_interval_nanos = Arc::new(AtomicU64::new(FALLBACK_INTERVAL_NANOS));
        let min_interval_for_worker = Arc::clone(&min_interval_nanos);

        let worker = thread::Builder::new()
            .name("snotra-egui-repaint".to_owned())
            .spawn(move || {
                let mut slot = DispatchSlot::new(Instant::now());

                loop {
                    // 下限間隔は level-triggered 値（`set_min_interval`）。判定のたびに読む。
                    let min_interval =
                        Duration::from_nanos(min_interval_for_worker.load(Ordering::Relaxed));
                    let message = match slot.target(min_interval) {
                        Some(target) => {
                            // 待ち先は DispatchSlot::target。予約の意味論（最も早い要求
                            // deadline）は変えない——gate へ書き戻すと、後着の早い Request が
                            // 予約を引き戻すたび早発 wake が生じる。Timeout 到達 = 待ち先の通過
                            // （gate を迂回しない予約では gate の通過）。
                            //
                            // Request 洪水（マウス移動 ≤~1kHz）でも満期 arm は飢餓しない:
                            // メッセージ処理は ns 級で queue は生産より速く枯れ、空 queue の
                            // recv_timeout が Timeout を返してここへ戻る（/race-check #737）。
                            let timeout = target.saturating_duration_since(Instant::now());
                            match receiver.recv_timeout(timeout) {
                                Ok(message) => Some(message),
                                Err(RecvTimeoutError::Timeout) => None,
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        }
                        None => match receiver.recv() {
                            Ok(message) => Some(message),
                            Err(_) => break,
                        },
                    };

                    match message {
                        Some(SchedulerMessage::Stop) => break,
                        Some(SchedulerMessage::Request {
                            deadline,
                            bypass_gate,
                        }) => slot.request(deadline, bypass_gate),
                        None => {
                            let Some(bypass_gate) = slot.pending_bypass_gate() else {
                                continue;
                            };
                            // hidden 中の抑止点の切り分け計測コード（#697）。受信側は runtime.rs の
                            // RedrawRequested arm。ここが出て受信側が出なければ、落としたのは
                            // proxy 以降である（wry の user-message 処理はウィンドウの特定に成功
                            // すれば request_redraw() へ渡すだけで、hidden でも非破棄なら
                            // 特定は成功する——ゆえに実体は tao/OS 層）。
                            if crate::env::trace_hatch_enabled("SNOTRA_EGUI_WAKE_TRACE") {
                                trace_line!(
                                    "SNOTRA_EGUI_WAKE_SEND window_id={window_id:?} bypass_gate={bypass_gate}"
                                );
                            }
                            if proxy
                                .send_event(Message::Window(
                                    window_id,
                                    WindowMessage::RequestRedraw,
                                ))
                                .is_err()
                            {
                                break;
                            }
                            // 契約②: バケツを進める（迂回の dispatch でも進める・#1612・#1617）。
                            slot.dispatched(Instant::now(), min_interval, bypass_gate);
                        }
                    }
                }
            })
            .expect("repaint worker thread creation should succeed");

        Self {
            inner: Arc::new(SchedulerInner {
                waker: WindowWaker { sender },
                worker: Mutex::new(Some(worker)),
                min_interval_nanos,
            }),
        }
    }

    pub(crate) fn request(&self, delay: Duration) {
        self.inner.waker.request(delay, false);
    }

    /// 配送の下限間隔をリフレッシュレートで設定する（契約②・#737）。
    /// `None` と番兵値（0/1）は 60Hz へフォールバックする。反映は次の gate の判定から
    /// （バケツに積んだ分は旧値のまま残るので、変わった直後の 1〜2 枚は旧値と新値の間の間隔で出うる）。
    pub(crate) fn set_min_interval(&self, hz: Option<u32>) {
        let interval = hz
            .and_then(interval_from_hz)
            .map_or(FALLBACK_INTERVAL_NANOS, |d| d.as_nanos() as u64);
        self.inner
            .min_interval_nanos
            .store(interval, Ordering::Relaxed);
    }
}

impl Drop for SchedulerInner {
    fn drop(&mut self) {
        // Stop を**明示送信**してから join する。外部が持つ `WindowWaker`（= 同じチャネルの
        // 送信側）が生きていてもチャネルは切断されないため、この明示送信が停止の根拠である。
        self.waker.stop();
        if let Some(worker) = self.worker.lock().expect("repaint worker lock").take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DispatchSlot, interval_from_hz, pace};
    use super::{SchedulerMessage, format_repaint_causes, wake_channel};
    use std::time::{Duration, Instant};

    const MS: Duration = Duration::from_millis(1);
    const T: Duration = Duration::from_millis(10);

    /// バケツが空で予約も空のスロット（`base` に続けて 2 枚出した後・下限 10ms。gate は `base + 10ms`）。
    fn slot_with_empty_bucket(base: Instant) -> DispatchSlot {
        let mut slot = DispatchSlot::new(base);
        for _ in 0..2 {
            slot.request(base, false);
            slot.dispatched(base, T, false);
        }
        slot
    }

    /// 1ms ごとに gate を待つ要求を出し、開いたら dispatch する（ポインタの洪水の形）。dispatch の時刻を返す。
    fn flood(
        slot: &mut DispatchSlot,
        from: Instant,
        ms: u32,
        min_interval: Duration,
    ) -> Vec<Instant> {
        let mut sent = Vec::new();
        for i in 0..ms {
            let now = from + i * MS;
            slot.request(now, false);
            if slot
                .target(min_interval)
                .is_some_and(|target| target <= now)
            {
                slot.dispatched(now, min_interval, false);
                sent.push(now);
            }
        }
        sent
    }

    #[test]
    fn idle_lets_two_through_immediately_then_waits_a_tick() {
        let base = Instant::now();
        let mut slot = DispatchSlot::new(base);
        slot.request(base, false);
        assert_eq!(slot.target(T), Some(base), "1 枚目は即時");
        slot.dispatched(base, T, false);
        slot.request(base, false);
        assert_eq!(slot.target(T), Some(base), "間が空いた後は 2 枚目も即時");
        slot.dispatched(base, T, false);
        slot.request(base, false);
        assert_eq!(slot.target(T), Some(base + T), "3 枚目は 1 刻み待つ");
    }

    #[test]
    fn flood_stays_within_one_per_tick_over_any_window() {
        let base = Instant::now();
        let mut slot = DispatchSlot::new(base);
        let sent = flood(&mut slot, base, 200, T);
        assert!(
            sent[1] - sent[0] < T,
            "洪水の始まりは 2 枚目を 1 刻み待たずに出す"
        );
        // 窓 W の中の dispatch は W/T + 2 枚以下（容量 2 の GCRA の上限）。
        let window = 50 * MS;
        for start in &sent {
            let n = sent
                .iter()
                .filter(|t| **t >= *start && **t < *start + window)
                .count();
            assert!(n <= 50 / 10 + 2, "窓 50ms に {n} 枚");
        }
        // 長い目の率は 1 刻みに 1 枚（200ms で 20 枚 + 容量の 1 枚）。
        assert!(
            (20..=22).contains(&sent.len()),
            "200ms で {} 枚",
            sent.len()
        );
    }

    #[test]
    fn flood_follows_a_changed_min_interval() {
        let base = Instant::now();
        let mut slot = DispatchSlot::new(base);
        flood(&mut slot, base, 50, T);
        let sent = flood(&mut slot, base + 50 * MS, 150, 5 * MS);
        let tail: Vec<_> = sent.iter().filter(|t| **t >= base + 150 * MS).collect();
        assert!(
            (9..=12).contains(&tail.len()),
            "下限を 5ms へ変えた後の 50ms に {} 枚",
            tail.len()
        );
    }

    #[test]
    fn gated_request_waits_for_the_later_of_deadline_and_gate() {
        let base = Instant::now();
        let mut slot = slot_with_empty_bucket(base);
        assert_eq!(slot.target(T), None, "予約が無ければ待ち先も無い");
        slot.request(base + MS, false);
        assert_eq!(slot.target(T), Some(base + 10 * MS), "gate まで待つ");
        slot.request(base + 20 * MS, false);
        assert_eq!(
            slot.target(T),
            Some(base + 10 * MS),
            "後の deadline は早い予約に畳まれる"
        );
    }

    #[test]
    fn bypassing_request_ignores_the_gate() {
        let base = Instant::now();
        let mut slot = slot_with_empty_bucket(base);
        slot.request(base + MS, true);
        assert_eq!(
            slot.target(T),
            Some(base + MS),
            "gate より前の deadline で配送する"
        );
    }

    #[test]
    fn bypass_flag_survives_merging_in_either_order() {
        let base = Instant::now();
        // 迂回の後に gate を待つ要求（drive_results_window の毎フレームの wake の形）。
        let mut slot = slot_with_empty_bucket(base);
        slot.request(base + MS, true);
        slot.request(base + 2 * MS, false);
        assert_eq!(slot.target(T), Some(base + MS));
        assert_eq!(slot.pending_bypass_gate(), Some(true));
        // gate を待つ要求の後に迂回。
        let mut slot = slot_with_empty_bucket(base);
        slot.request(base + MS, false);
        slot.request(base + 2 * MS, true);
        assert_eq!(slot.target(T), Some(base + MS));
        assert_eq!(slot.pending_bypass_gate(), Some(true));
    }

    #[test]
    fn dispatch_clears_the_reservation_and_the_flag() {
        let base = Instant::now();
        let mut slot = slot_with_empty_bucket(base);
        slot.request(base + MS, true);
        slot.dispatched(base + MS, T, true);
        assert_eq!(slot.pending_bypass_gate(), None, "予約ごと空になる");
        assert_eq!(slot.target(T), None);
        slot.request(base + 2 * MS, false);
        assert_eq!(slot.pending_bypass_gate(), Some(false), "フラグは残らない");
        assert_eq!(
            slot.target(T),
            Some(base + 10 * MS),
            "次の要求は gate を待つ（空のバケツを迂回がさらに押してはいない）"
        );
    }

    #[test]
    fn bypasses_do_not_push_gated_requests_past_the_bypass() {
        let base = Instant::now();
        // 空のバケツでも、空でないバケツでも、迂回は gate を迂回の時刻より後へ押さない。
        for mut slot in [DispatchSlot::new(base), slot_with_empty_bucket(base)] {
            let gate_before = slot.gate(T);
            // 1 刻みの内に迂回が 4 回（検索の完了が続く形）。
            for i in 0..4 {
                slot.request(base + i * MS, true);
                slot.dispatched(base + i * MS, T, true);
            }
            slot.request(base + 4 * MS, false);
            let target = slot.target(T).expect("予約がある");
            assert_eq!(
                target,
                (base + 4 * MS).max(gate_before),
                "迂回が gate を押している（迂回の前の gate: {:?}）",
                gate_before - base
            );
        }
    }

    #[test]
    fn wake_flavours_send_their_bypass_flag() {
        let (waker, wake_rx) = wake_channel();
        waker.wake();
        waker.wake_bypassing_gate();
        assert!(matches!(
            wake_rx.receiver.try_recv(),
            Ok(SchedulerMessage::Request {
                bypass_gate: false,
                ..
            })
        ));
        assert!(matches!(
            wake_rx.receiver.try_recv(),
            Ok(SchedulerMessage::Request {
                bypass_gate: true,
                ..
            })
        ));
    }

    #[test]
    fn interval_from_hz_rejects_sentinel_and_converts() {
        // 0/1 は DEVMODE の「取得できていない」番兵値——間隔にせず None（60Hz へフォールバックするのは呼び出し側）。
        assert_eq!(interval_from_hz(0), None);
        assert_eq!(interval_from_hz(1), None);
        // 60Hz ≈ 16.67ms / 144Hz ≈ 6.94ms（µs 精度で確認）。
        assert_eq!(interval_from_hz(60).unwrap().as_micros(), 16_666);
        assert_eq!(interval_from_hz(144).unwrap().as_micros(), 6_944);
        // 異常な巨大値も弾く（間隔 0ns で gate が無効化する類・現実的な天井 1000Hz）。
        assert_eq!(interval_from_hz(1_001), None);
        assert_eq!(interval_from_hz(u32::MAX), None);
    }

    #[test]
    fn pace_takes_the_later_of_deadline_and_gate() {
        let base = Instant::now();
        let later = base + Duration::from_millis(10);
        // gate が未来なら gate まで遅らせる（上限が効く）。
        assert_eq!(pace(base, later), later);
        // deadline が gate より遅ければ deadline のまま（遅い予約を早めない）。
        assert_eq!(pace(later, base), later);
        assert_eq!(pace(base, base), base);
    }

    #[test]
    fn empty_repaint_causes_render_as_dash() {
        // 「原因が無い（入力イベント起因のフレーム）」を空文字にしない——ログの読み手が
        // 「トレースが壊れた」と区別できなくなるため。
        assert_eq!(format_repaint_causes(&[]), "-");
    }

    #[test]
    fn repaint_causes_join_with_file_and_line() {
        // 1 パスで複数の原因が積まれることがある（点滅 + 状態変化等）。先頭だけ出すと
        // 源を取り違えるため全件を `; ` で連結する。各要素は `file:line reason`。
        let causes = [
            egui::RepaintCause {
                file: "text_selection/visuals.rs",
                line: 313,
                reason: "".into(),
            },
            egui::RepaintCause {
                file: "view.rs",
                line: 439,
                reason: "state changed".into(),
            },
        ];
        let rendered = format_repaint_causes(&causes);
        assert_eq!(
            rendered,
            "text_selection/visuals.rs:313 ; view.rs:439 state changed"
        );
        assert_eq!(rendered.split("; ").count(), 2, "件数ぶん連結される");
    }

    #[test]
    fn wake_before_activation_is_queued() {
        // 活性化前（worker 未起動）の wake は落ちずに queue される。活性化後の最初の
        // 1 回として現れるため、setup〜初フレームのウィンドウで要求が消えない。
        let (waker, wake_rx) = wake_channel();
        waker.wake();
        waker.wake();
        assert!(matches!(
            wake_rx.receiver.try_recv(),
            Ok(SchedulerMessage::Request { .. })
        ));
        assert!(matches!(
            wake_rx.receiver.try_recv(),
            Ok(SchedulerMessage::Request { .. })
        ));
        assert!(wake_rx.receiver.try_recv().is_err(), "3 通目は無い");
    }

    #[test]
    fn wake_after_receiver_drop_is_silent() {
        // ウィンドウが Destroyed になり worker（受信側）が落ちた後の wake は無害な no-op。
        // panic せず、呼び出し側に失敗を伝えないこと自体が契約である。
        let (waker, wake_rx) = wake_channel();
        drop(wake_rx);
        waker.wake();
    }
}
