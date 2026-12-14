//! #1670 の計測用の足場（試作・製品化しない）: 続けて打つとき、走っている検索が次の要求に追い越される頻度と、
//! その待ちの額を測る。
//!
//! 製品の形を写して、ヘッドレスで再生する。
//! - 打鍵: 単語を 1 文字ずつ、決まった乱数列の間隔で打つ（対数正規。中央値を振る）
//! - debounce: `src-tauri/src/egui_shell/layout.rs` の `Debouncer` の `on_input` / `poll` の写し（15 ms・leading）。
//!   フレームは毎回まわる（trailing は期限ちょうどに撃つ）
//! - worker: `src-tauri/src/egui_shell/search_worker.rs` の写し（`recv` → 溜まった分を畳む → lock → `search`）
//!
//! 測るもの: 要求ごとの「送ってから worker が始めるまで」（前の検索に塞がれた待ち）と、各単語の最後の打鍵から
//! その結果が出るまで。`PROBE_FIXED_US` を立てると、検索の代わりにその時間だけ回る（遅い機体の模型）。
//!
//! **撤去条件**: #1670 を閉じる PR で消す（製品化するなら、そこで計測を残すかを決め直す）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use snotra_core::config::{Config, SearchModeConfig};
use snotra_core::engine::Engine;
use snotra_core::history::HistoryStore;
use snotra_core::indexer;

const INTERVAL: Duration = Duration::from_millis(15);

/// `Debouncer`（leading 有効）の写し。armed の窓はここでは読まないので持たない。
#[derive(Clone, Copy, PartialEq, Eq)]
enum St {
    Idle,
    LeadingOnly,
    TrailingPending,
    Quiet,
}

struct Deb {
    st: St,
}

impl Deb {
    fn on_input(&mut self, since_prev: Duration) -> bool {
        if matches!(self.st, St::LeadingOnly | St::TrailingPending) && since_prev >= INTERVAL {
            self.st = St::Quiet;
        }
        let lead = matches!(self.st, St::Idle | St::Quiet);
        self.st = if lead { St::LeadingOnly } else { St::TrailingPending };
        lead
    }
    fn poll(&mut self, since_input: Duration) -> bool {
        if matches!(self.st, St::LeadingOnly | St::TrailingPending) && since_input >= INTERVAL {
            let fired = self.st == St::TrailingPending;
            self.st = St::Quiet;
            return fired;
        }
        false
    }
}

struct Req {
    seq: u64,
    query: String,
}

struct Done {
    seq: u64,
    started: Instant,
    ended: Instant,
    coalesced: usize,
}

/// xorshift64*。間隔の乱数列を毎回同じにする。
struct Rng(u64);
impl Rng {
    fn next_f64(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64) / ((1u64 << 53) as f64)
    }
    /// 中央値 `median_ms`・σ = `sigma` の対数正規。
    fn lognormal_ms(&mut self, median_ms: f64, sigma: f64) -> f64 {
        let u1 = self.next_f64().max(1e-12);
        let u2 = self.next_f64();
        let z = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
        median_ms * (sigma * z).exp()
    }
}

fn spin_until(t: Instant) {
    while Instant::now() < t {
        std::hint::spin_loop();
    }
}

const WORDS: [&str; 10] = [
    "code",
    "chrome",
    "notepad",
    "explorer",
    "settings",
    "visual studio",
    "terminal",
    "powershell",
    "c:\\users\\",
    "\\windows\\system32\\",
];

fn load_engine(config: &Config) -> Engine {
    let loaded = indexer::load_or_scan_with_stats(
        indexer::ScanTarget::from_config(config),
        config.search.migemo_enabled,
    );
    assert!(loaded.stats.cache_hit, "index.bin が cache-miss した——中止する");
    let mut material = loaded.material;
    if config.search.include_path_env {
        let entries = material.scan_path_env(config.search.show_hidden_system);
        material.extend_with_path_entries(entries);
    }
    Engine::from_material(material, HistoryStore::load(), config.clone())
}

#[derive(Default)]
struct Tally {
    dispatches: usize,
    blocked: usize,
    /// 塞がれた要求のうち、塞いだ直前の発行が trailing だったもの。
    blocked_after_trailing: usize,
    wait_us: Vec<u64>,
    run_us: Vec<u64>,
    coalesced: usize,
    final_latency_us: Vec<u64>,
}

fn pct(v: &mut [u64], p: usize) -> u64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    v[((v.len() * p).div_ceil(100)).max(1) - 1]
}

fn run_schedule(
    engine: &Arc<Mutex<Engine>>,
    fixed_us: Option<u64>,
    median_ms: f64,
    rounds: usize,
    seed: u64,
) -> Tally {
    let (req_tx, req_rx) = channel::<Req>();
    let (done_tx, done_rx) = channel::<Done>();
    let worker_engine = Arc::clone(engine);
    let worker = std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            let mut coalesced = 0;
            let mut picked = first;
            for next in req_rx.try_iter() {
                picked = next;
                coalesced += 1;
            }
            let started = Instant::now();
            {
                let mut e = worker_engine.lock().unwrap();
                match fixed_us {
                    Some(us) => spin_until(started + Duration::from_micros(us)),
                    None => {
                        std::hint::black_box(e.search(&picked.query));
                    }
                }
            }
            let ended = Instant::now();
            if done_tx
                .send(Done {
                    seq: picked.seq,
                    started,
                    ended,
                    coalesced,
                })
                .is_err()
            {
                return;
            }
        }
    });

    let mut rng = Rng(seed);
    let seq = AtomicU64::new(0);
    let mut sent: Vec<(u64, Instant, bool)> = Vec::new(); // (seq, 送った時刻, trailing か)
    let mut finals: Vec<(u64, Instant)> = Vec::new(); // (その単語の最後の要求の seq, 最後の打鍵の時刻)
    for _ in 0..rounds {
        for word in WORDS {
            let mut deb = Deb { st: St::Idle };
            let chars: Vec<char> = word.chars().collect();
            let mut t = Instant::now() + Duration::from_millis(5);
            let mut last_key = t;
            let mut last_seq = 0;
            for i in 0..chars.len() {
                if i > 0 {
                    let gap = rng.lognormal_ms(median_ms, 0.5).clamp(5.0, 1000.0);
                    t = last_key + Duration::from_micros((gap * 1000.0) as u64);
                }
                // 打鍵までの間に trailing の期限が来たら、そこで撃つ。
                let deadline = last_key + INTERVAL;
                if i > 0 && deadline < t {
                    spin_until(deadline);
                    if deb.poll(deadline - last_key) {
                        let s = seq.fetch_add(1, Ordering::Relaxed) + 1;
                        let q: String = chars[..i].iter().collect();
                        sent.push((s, Instant::now(), true));
                        req_tx.send(Req { seq: s, query: q }).unwrap();
                        last_seq = s;
                    }
                }
                spin_until(t);
                let since_prev = if i == 0 { Duration::from_secs(1) } else { t - last_key };
                last_key = t;
                if deb.on_input(since_prev) {
                    let s = seq.fetch_add(1, Ordering::Relaxed) + 1;
                    let q: String = chars[..=i].iter().collect();
                    sent.push((s, Instant::now(), false));
                    req_tx.send(Req { seq: s, query: q }).unwrap();
                    last_seq = s;
                }
            }
            // 最後の打鍵の trailing。
            let deadline = last_key + INTERVAL;
            spin_until(deadline);
            if deb.poll(deadline - last_key) {
                let s = seq.fetch_add(1, Ordering::Relaxed) + 1;
                sent.push((s, Instant::now(), true));
                req_tx
                    .send(Req {
                        seq: s,
                        query: word.to_string(),
                    })
                    .unwrap();
                last_seq = s;
            }
            finals.push((last_seq, last_key));
            // 単語の間は空ける（次の単語の頭は全件の走査になる）。
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    drop(req_tx);
    worker.join().unwrap();
    let done: Vec<Done> = done_rx.try_iter().collect();

    let mut tally = Tally {
        dispatches: sent.len(),
        ..Default::default()
    };
    let sent_at = |s: u64| sent.iter().find(|(x, _, _)| *x == s).map(|(_, t, _)| *t).unwrap();
    let was_trailing = |s: u64| sent.iter().any(|(x, _, tr)| *x == s && *tr);
    for d in &done {
        let w = d.started.saturating_duration_since(sent_at(d.seq)).as_micros() as u64;
        tally.wait_us.push(w);
        if w > 100 {
            tally.blocked += 1;
            // 塞いだのは直前の発行（seq - 1）である。
            if was_trailing(d.seq - 1) {
                tally.blocked_after_trailing += 1;
            }
        }
        tally.run_us.push((d.ended - d.started).as_micros() as u64);
        tally.coalesced += d.coalesced;
    }
    for (s, key_at) in finals {
        if let Some(d) = done.iter().find(|d| d.seq == s) {
            tally
                .final_latency_us
                .push(d.ended.saturating_duration_since(key_at).as_micros() as u64);
        }
    }
    tally
}

#[test]
#[ignore = "計測専用（#1670）。release + --nocapture で手動実行する"]
fn measure_overtake_while_typing() {
    let base = Config::load();
    assert!(!base.paths.scan.is_empty(), "scan パスが無い");
    let fixed_us: Option<u64> = std::env::var("PROBE_FIXED_US").ok().and_then(|v| v.parse().ok());
    let rounds: usize = std::env::var("PROBE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let engine = Arc::new(Mutex::new(load_engine(&base)));
    let n = engine.lock().unwrap().entry_count();
    println!(
        "\n=== 追い越しの計測（{n} 件・migemo = {}・fixed_us = {fixed_us:?}・{rounds} 巡）===",
        base.search.migemo_enabled
    );
    println!(
        "mode       median  disp  blocked  b_tr  coal  wait_sum  wait_p95  wait_max  run_p50  run_max  final_p50  final_p95"
    );
    let modes: &[SearchModeConfig] = if fixed_us.is_some() {
        &[SearchModeConfig::Substring]
    } else {
        &[SearchModeConfig::Substring, SearchModeConfig::Fuzzy]
    };
    for &mode in modes {
        let mut config = base.clone();
        config.search.normal_mode = mode;
        engine.lock().unwrap().update_config(config);
        for median in [20.0, 40.0, 70.0, 120.0] {
            let mut t = run_schedule(&engine, fixed_us, median, rounds, 0x1670_u64 ^ median as u64);
            let wait_sum: u64 = t.wait_us.iter().sum();
            println!(
                "{:<10}{:>7}{:>6}{:>9}{:>6}{:>6}{:>10}{:>10}{:>10}{:>9}{:>9}{:>11}{:>11}",
                format!("{mode:?}"),
                median,
                t.dispatches,
                t.blocked,
                t.blocked_after_trailing,
                t.coalesced,
                wait_sum,
                pct(&mut t.wait_us, 95),
                pct(&mut t.wait_us, 100),
                pct(&mut t.run_us, 50),
                pct(&mut t.run_us, 100),
                pct(&mut t.final_latency_us, 50),
                pct(&mut t.final_latency_us, 95),
            );
        }
    }
    println!("（µs。blocked = 送ってから始まるまで 100 µs を超えた要求。b_tr = そのうち塞いだ直前の発行が trailing のもの。coal = 畳まれて走らなかった要求）");
}
