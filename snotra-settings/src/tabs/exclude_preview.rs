//! 除外が索引から外す件数の取得（索引を読むワーカーの起動・結果の受け取り・古い結果の破棄）。
//!
//! 数える規則は `snotra_core::indexer::ExcludePreview` が持ち、ここは「いつ数えるか」だけを決める。
//! 描画は `index.rs` が持つ。
//!
//! **結果はすべて、それを数えたときの保存済みの走査対象（[`Basis`]）と組で扱う。** 保存で走査対象が
//! 変わると、前の件数は別の索引の件数になる。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use snotra_core::config::{Config, ExcludeRule, ScanPath};
use snotra_core::exclude::{ExcludePreset, contains_rule, exclude_presets, missing_preset_rules};
use snotra_core::indexer::{ExcludePreview, HeavyFolder, ScanTarget, index_built_at_in};

/// 索引を読めなかったあと、作り直されたかを見る間隔。
const RETRY_INTERVAL: Duration = Duration::from_secs(2);

/// 索引を作った設定のうち、走査の結果を決めるもの。
#[derive(Clone, PartialEq)]
pub(crate) struct Basis {
    scan: Vec<ScanPath>,
    exclude: Vec<ExcludeRule>,
    show_hidden_system: bool,
}

impl Basis {
    fn of(config: &Config) -> Self {
        Self {
            scan: config.paths.scan.clone(),
            exclude: config.paths.exclude.to_vec(),
            show_hidden_system: config.search.show_hidden_system,
        }
    }

    pub(crate) fn target(&self) -> ScanTarget<'_> {
        ScanTarget {
            scan: &self.scan,
            exclude: &self.exclude,
            show_hidden_system: self.show_hidden_system,
        }
    }
}

type Load = dyn Fn(&Basis) -> Option<ExcludePreview> + Send + Sync;
type BuiltAt = dyn Fn() -> Option<u64> + Send + Sync;

/// 索引の読み方。テストは差し替える。
#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) load: Arc<Load>,
    pub(crate) built_at: Arc<BuiltAt>,
}

impl Default for Source {
    fn default() -> Self {
        // テストが開発機の実 `index.bin` を読むと、結果が機械ごとに変わる。
        if cfg!(test) {
            return Self {
                load: Arc::new(|_| None),
                built_at: Arc::new(|| None),
            };
        }
        Self {
            load: Arc::new(|basis| ExcludePreview::load(basis.target())),
            built_at: Arc::new(|| Config::config_dir().and_then(|dir| index_built_at_in(&dir))),
        }
    }
}

struct Loaded {
    preview: ExcludePreview,
    heavy: Vec<HeavyFolder>,
}

/// まとめて当てる除外と、外れる件数。
type Counted = (Vec<ExcludeRule>, usize);

struct Outcome {
    basis: Basis,
    /// 読めなかったときは、読む前の索引の構築日時。
    loaded: Result<Arc<Loaded>, Option<u64>>,
    counts: Vec<Counted>,
}

struct Failure {
    built_at: Option<u64>,
    next_check: Instant,
}

/// 件数を示せるか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Count {
    Ready(usize),
    Pending,
    /// 索引が無いか、保存済みの設定で作られていない。
    Unavailable,
}

#[derive(Default)]
pub(crate) struct PreviewState {
    source: Source,
    basis: Option<Basis>,
    /// `unsaved` と `wanted` を導いた `draft` の除外。照合キーの比較は除外の数の 2 乗で掛かるので、
    /// 変わったときだけ導き直す。
    draft: Vec<ExcludeRule>,
    unsaved: Vec<ExcludeRule>,
    wanted: Vec<Vec<ExcludeRule>>,
    loaded: Option<Arc<Loaded>>,
    counts: Vec<Counted>,
    failure: Option<Failure>,
    worker: Option<Arc<Mutex<Option<Outcome>>>>,
}

impl PreviewState {
    #[cfg(test)]
    pub(crate) fn with_source(source: Source) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// 結果が届いていて、まだ受け取っていない。
    #[cfg(test)]
    pub(crate) fn has_waiting_result(&self) -> bool {
        let worker = self.worker.as_ref();
        worker.is_some_and(|slot| slot.lock().unwrap().is_some())
    }

    #[cfg(test)]
    pub(crate) fn is_counting(&self) -> bool {
        self.worker.is_some()
    }

    /// 「除外」を表示しているフレームごとに、描画より前に呼ぶ（後に呼ぶと、受け取った結果を描かないまま
    /// ホストが待機に入る）。
    pub(crate) fn poll(&mut self, ctx: &egui::Context, draft: &[ExcludeRule], saved: &Config) {
        let basis = Basis::of(saved);
        let basis_changed = self.basis.as_ref() != Some(&basis);
        if basis_changed || self.draft != draft {
            self.draft = draft.to_vec();
            self.unsaved = unsaved_rules(draft, &basis.exclude);
            self.wanted = wanted_sets(&self.unsaved, draft, &basis.exclude);
        }
        if basis_changed {
            self.basis = Some(basis.clone());
            self.loaded = None;
            self.counts.clear();
            self.failure = None;
        }
        self.receive();
        if self.worker.is_some() || !self.may_load(ctx) {
            return;
        }
        let wanted: Vec<Vec<ExcludeRule>> = self
            .wanted
            .iter()
            .filter(|set| self.find(set).is_none())
            .cloned()
            .collect();
        if self.loaded.is_none() || !wanted.is_empty() {
            self.spawn(ctx, basis, wanted);
        }
    }

    fn receive(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        let Some(outcome) = worker.try_lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        self.worker = None;
        if self.basis.as_ref() != Some(&outcome.basis) {
            return;
        }
        match outcome.loaded {
            Ok(loaded) => {
                self.loaded = Some(loaded);
                self.counts.extend(outcome.counts);
            }
            Err(built_at) => {
                self.failure = Some(Failure {
                    built_at,
                    next_check: Instant::now() + RETRY_INTERVAL,
                });
            }
        }
    }

    /// 読めなかったあとは、索引が作り直されるまで読み直さない。
    fn may_load(&mut self, ctx: &egui::Context) -> bool {
        let Some(failure) = &mut self.failure else {
            return true;
        };
        let now = Instant::now();
        if now >= failure.next_check {
            if (self.source.built_at)() != failure.built_at {
                self.failure = None;
                return true;
            }
            failure.next_check = now + RETRY_INTERVAL;
        }
        ctx.request_repaint_after(failure.next_check - now);
        false
    }

    fn spawn(&mut self, ctx: &egui::Context, basis: Basis, wanted: Vec<Vec<ExcludeRule>>) {
        let slot = Arc::new(Mutex::new(None));
        self.worker = Some(Arc::clone(&slot));
        let source = self.source.clone();
        let loaded = self.loaded.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // 読む前の値を覚える。後で見ると、読んでいる間に作り直された索引を取りこぼす。
            let built_at = (source.built_at)();
            let loaded = loaded.or_else(|| {
                let preview = (source.load)(&basis)?;
                let heavy = preview.heavy_folders();
                Some(Arc::new(Loaded { preview, heavy }))
            });
            let counts = match &loaded {
                Some(loaded) => wanted
                    .into_iter()
                    .map(|set| {
                        let n = loaded.preview.count(&set);
                        (set, n)
                    })
                    .collect(),
                None => Vec::new(),
            };
            let outcome = Outcome {
                counts,
                loaded: loaded.ok_or(built_at),
                basis,
            };
            *slot.lock().unwrap() = Some(outcome);
            ctx.request_repaint();
        });
    }

    fn find(&self, rules: &[ExcludeRule]) -> Option<usize> {
        self.counts
            .iter()
            .find(|(set, _)| set == rules)
            .map(|(_, n)| *n)
    }

    /// `rules` をまとめて足したときに外れる件数。
    pub(crate) fn count(&self, rules: &[ExcludeRule]) -> Count {
        match self.find(rules) {
            Some(n) => Count::Ready(n),
            None if self.failure.is_some() => Count::Unavailable,
            None => Count::Pending,
        }
    }

    /// まだ保存していない除外。
    pub(crate) fn unsaved(&self) -> &[ExcludeRule] {
        &self.unsaved
    }

    pub(crate) fn unavailable(&self) -> bool {
        self.failure.is_some()
    }

    /// 索引の総件数。
    pub(crate) fn total(&self) -> Option<usize> {
        self.loaded.as_ref().map(|l| l.preview.total())
    }

    /// 件数の多いフォルダ。まだ読めていなければ `None`。
    pub(crate) fn heavy_folders(&self) -> Option<&[HeavyFolder]> {
        self.loaded.as_ref().map(|l| l.heavy.as_slice())
    }
}

/// まだ保存していない除外。保存済みの除外は索引に反映されていて、外れる件数を数えられない。
fn unsaved_rules(draft: &[ExcludeRule], saved: &[ExcludeRule]) -> Vec<ExcludeRule> {
    draft
        .iter()
        .filter(|rule| !contains_rule(saved, rule))
        .cloned()
        .collect()
}

/// よく使う除外の候補を足したときに外れる件数を引く組（未登録の分）。数えられなければ `None`。
///
/// 保存済みの除外を一覧から消すと、候補はまた足せるようになるが、中は索引に無いままである。
/// 数えると 0 件になり、効かない候補に見える。
pub(crate) fn countable_preset(
    preset: &ExcludePreset,
    draft: &[ExcludeRule],
    saved: &[ExcludeRule],
) -> Option<Vec<ExcludeRule>> {
    let missing = missing_preset_rules(preset, draft);
    let countable = !missing.is_empty() && !missing.iter().any(|rule| contains_rule(saved, rule));
    countable.then_some(missing)
}

/// 画面に件数を出す組: 未保存の除外の 1 件ずつと全部、よく使う除外の候補。
fn wanted_sets(
    unsaved: &[ExcludeRule],
    draft: &[ExcludeRule],
    saved: &[ExcludeRule],
) -> Vec<Vec<ExcludeRule>> {
    let mut sets: Vec<Vec<ExcludeRule>> = unsaved.iter().map(|r| vec![r.clone()]).collect();
    if !unsaved.is_empty() {
        sets.push(unsaved.to_vec());
    }
    sets.extend(
        exclude_presets()
            .iter()
            .filter_map(|preset| countable_preset(preset, draft, saved)),
    );
    sets
}

/// 3 桁ごとに区切る（例 `312,180`）。
pub(crate) fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use snotra_core::indexer::AppEntry;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    pub(crate) fn name(value: &str) -> ExcludeRule {
        ExcludeRule::Name(value.to_string())
    }

    pub(crate) fn config(saved: &[ExcludeRule]) -> Config {
        let mut config = Config::normalized_default();
        config.paths.scan = vec![ScanPath {
            path: "C:\\".to_string(),
            extensions: vec![".exe".to_string()],
            include_folders: false,
        }];
        config.paths.exclude = saved.to_vec().into();
        config
    }

    /// `a\cache` に 200 件・`a\other` に 2 件・`a\other\cache` に 1 件・直下に 1 件ある索引。
    pub(crate) fn preview(basis: &Basis) -> ExcludePreview {
        let entry = |target_path: String| AppEntry {
            name: "x".to_string(),
            target_path,
            is_folder: false,
        };
        let mut entries: Vec<AppEntry> = (0..200)
            .map(|i| entry(format!("C:\\a\\cache\\{i}.exe")))
            .collect();
        entries.extend((0..2).map(|i| entry(format!("C:\\a\\other\\{i}.exe"))));
        entries.push(entry("C:\\a\\other\\cache\\x.exe".to_string()));
        entries.push(entry("C:\\top.exe".to_string()));
        ExcludePreview::from_entries(basis.target(), &entries)
    }

    pub(crate) fn readable_source() -> Source {
        Source {
            load: Arc::new(|basis| Some(preview(basis))),
            built_at: Arc::new(|| Some(1)),
        }
    }

    /// ワーカーが結果を置くまで待つ（受け取りはしない）。
    fn wait_for_worker(state: &PreviewState) {
        let worker = state.worker.as_ref().expect("ワーカーが動いている");
        let deadline = Instant::now() + Duration::from_secs(10);
        while worker.lock().unwrap().is_none() {
            assert!(Instant::now() < deadline, "ワーカーが終わらない");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// 起こすワーカーが無くなるまで進める。
    fn run(state: &mut PreviewState, draft: &[ExcludeRule], saved: &Config) {
        let ctx = egui::Context::default();
        state.poll(&ctx, draft, saved);
        while state.worker.is_some() {
            wait_for_worker(state);
            state.poll(&ctx, draft, saved);
        }
    }

    #[test]
    fn unsaved_exclusions_are_counted_one_by_one_and_together() {
        let saved = config(&[name("done")]);
        let draft = [name("done"), name("cache"), name("a")];
        let mut state = PreviewState::with_source(readable_source());
        run(&mut state, &draft, &saved);
        assert_eq!(state.count(&[name("cache")]), Count::Ready(201));
        assert_eq!(state.count(&[name("a")]), Count::Ready(203));
        // 重なりは二重に数えない。
        assert_eq!(state.count(&draft[1..]), Count::Ready(203));
        assert_eq!(state.total(), Some(204));
        assert_eq!(state.heavy_folders().unwrap()[0].by_path, 200);
    }

    #[test]
    fn a_rule_added_while_counting_is_counted_next_without_reading_again() {
        let loads = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&loads);
        let mut state = PreviewState::with_source(Source {
            load: Arc::new(move |basis| {
                counter.fetch_add(1, Ordering::Relaxed);
                Some(preview(basis))
            }),
            ..readable_source()
        });
        let saved = config(&[]);
        let ctx = egui::Context::default();
        state.poll(&ctx, &[], &saved);
        wait_for_worker(&state);
        let draft = [name("cache")];
        state.poll(&ctx, &draft, &saved);
        assert_eq!(state.count(&draft), Count::Pending);
        run(&mut state, &draft, &saved);
        assert_eq!(state.count(&draft), Count::Ready(201));
        assert_eq!(loads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn saving_discards_counts_of_the_previous_index_even_from_a_running_worker() {
        let before = config(&[]);
        let after = config(&[name("other")]);
        // 保存の後の索引は、まだ作られていない。
        let mut state = PreviewState::with_source(Source {
            load: Arc::new(|basis| basis.exclude.is_empty().then(|| preview(basis))),
            ..readable_source()
        });
        let ctx = egui::Context::default();
        let draft = [name("cache")];

        run(&mut state, &draft, &before);
        assert_eq!(state.count(&draft), Count::Ready(201));
        run(&mut state, &draft, &after);
        assert_eq!(state.count(&draft), Count::Unavailable);
        assert!(state.heavy_folders().is_none());

        state.poll(&ctx, &draft, &before);
        wait_for_worker(&state);
        run(&mut state, &draft, &after);
        assert_eq!(state.count(&draft), Count::Unavailable);
        assert!(state.heavy_folders().is_none());
    }

    #[test]
    fn an_unreadable_index_is_read_again_only_after_it_is_rebuilt() {
        let built_at = Arc::new(AtomicU64::new(1));
        let loads = Arc::new(AtomicUsize::new(0));
        let mut state = PreviewState::with_source(Source {
            load: {
                let (built_at, loads) = (Arc::clone(&built_at), Arc::clone(&loads));
                Arc::new(move |basis| {
                    loads.fetch_add(1, Ordering::Relaxed);
                    (built_at.load(Ordering::Relaxed) > 1).then(|| preview(basis))
                })
            },
            built_at: {
                let built_at = Arc::clone(&built_at);
                Arc::new(move || Some(built_at.load(Ordering::Relaxed)))
            },
        });
        let saved = config(&[]);
        let draft = [name("cache")];
        run(&mut state, &draft, &saved);
        assert!(state.unavailable());
        // 確かめる時刻が来ても、作り直されていなければ読まない。
        state.failure.as_mut().unwrap().next_check = Instant::now();
        run(&mut state, &draft, &saved);
        assert_eq!(loads.load(Ordering::Relaxed), 1);

        built_at.store(2, Ordering::Relaxed);
        // 時刻が来るまでは確かめない。
        run(&mut state, &draft, &saved);
        assert_eq!(loads.load(Ordering::Relaxed), 1);
        state.failure.as_mut().unwrap().next_check = Instant::now();
        run(&mut state, &draft, &saved);
        assert_eq!(state.count(&draft), Count::Ready(201));
    }

    #[test]
    fn a_preset_whose_saved_rule_was_removed_from_the_draft_is_not_counted() {
        let preset = exclude_presets()
            .iter()
            .find(|p| p.rules() == [name("node_modules")])
            .unwrap();
        let rule = name("node_modules");
        assert_eq!(
            countable_preset(preset, &[], std::slice::from_ref(&rule)),
            None
        );
        assert_eq!(
            countable_preset(preset, std::slice::from_ref(&rule), &[]),
            None
        );
        assert_eq!(countable_preset(preset, &[], &[]), Some(vec![rule]));
    }

    /// `ctx` への再描画の要求の、待ち時間を集める。
    fn repaint_delays(ctx: &egui::Context) -> Arc<Mutex<Vec<Duration>>> {
        let delays = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&delays);
        ctx.set_request_repaint_callback(move |info| sink.lock().unwrap().push(info.delay));
        delays
    }

    #[test]
    fn a_finished_worker_and_a_pending_recheck_both_ask_for_a_frame() {
        let mut state = PreviewState::with_source(Source {
            load: Arc::new(|_| None),
            built_at: Arc::new(|| Some(1)),
        });
        let saved = config(&[]);
        let ctx = egui::Context::default();
        let delays = repaint_delays(&ctx);
        state.poll(&ctx, &[], &saved);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !delays.lock().unwrap().contains(&Duration::ZERO) {
            assert!(Instant::now() < deadline, "結果が届いても描き直さない");
            std::thread::sleep(Duration::from_millis(1));
        }

        let ctx = egui::Context::default();
        let delays = repaint_delays(&ctx);
        state.poll(&ctx, &[], &saved);
        assert!(state.unavailable());
        let delays = delays.lock().unwrap();
        assert!(!delays.is_empty() && delays.iter().all(|d| *d <= RETRY_INTERVAL));
    }

    #[test]
    fn an_index_rebuilt_while_being_read_is_read_again() {
        let built_at = Arc::new(AtomicU64::new(1));
        let mut state = PreviewState::with_source(Source {
            load: {
                let built_at = Arc::clone(&built_at);
                // 1 回目は、古い索引を読んでいる間に作り直される。
                Arc::new(move |basis| {
                    (built_at.swap(2, Ordering::Relaxed) == 2).then(|| preview(basis))
                })
            },
            built_at: {
                let built_at = Arc::clone(&built_at);
                Arc::new(move || Some(built_at.load(Ordering::Relaxed)))
            },
        });
        let saved = config(&[]);
        run(&mut state, &[], &saved);
        assert!(state.unavailable());
        state.failure.as_mut().unwrap().next_check = Instant::now();
        run(&mut state, &[], &saved);
        assert_eq!(state.total(), Some(204));
    }

    #[test]
    fn digits_are_grouped_by_three() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(1000), "1,000");
        assert_eq!(group_digits(1234567), "1,234,567");
    }
}
