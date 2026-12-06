//! 検索 dispatch の同一性を測る純粋核（#1004）。
//!
//! **`SearchState::rows_generation` とは別の量である**——世代は「行が差し替わったか」、ここの seq は「どの要求か」を指す。統合しない。**両方を同じ場所で進めるのは [`crate::egui_shell::search_state::SearchState`] の private な行差し替え点である**（#1039。この型はその内側に住む private フィールドであり、外から名前で届かない）。
//!
//! **実装を替えても同じ型を使う**——計測コードが改修の前後で同じ区間を測ることが受け入れの条件である（#1000 の「同じ器を当てられること」）。

use std::time::{Duration, Instant};

/// 採り込みが成立したときの経過。**打鍵起点と dispatch 起点の両方を持つ**——trailing で発行した要求は、打鍵起点の経過に debounce の待ちを含む（leading で発行した要求は含まない・#1443）。片方だけでは worker 往復の費用を読めない。
pub struct Settled {
    pub seq: u64,
    pub since_key: Duration,
    pub since_dispatch: Duration,
}

struct Pending {
    seq: u64,
    key_at: Instant,
    dispatched_at: Instant,
}

#[derive(Default)]
pub struct SearchDispatch {
    next_seq: u64,
    pending: Option<Pending>,
}

impl SearchDispatch {
    /// 新しい要求へ seq を振る。前の要求は破棄される（最新クエリ勝ち）。
    pub fn issue(&mut self, key_at: Instant, now: Instant) -> u64 {
        self.next_seq += 1;
        self.pending = Some(Pending {
            seq: self.next_seq,
            key_at,
            dispatched_at: now,
        });
        self.next_seq
    }

    /// 結果が届いたときに呼ぶ。**現 pending と一致するときだけ `Some`** を返し、pending を消す。
    pub fn accept(&mut self, seq: u64, now: Instant) -> Option<Settled> {
        match &self.pending {
            Some(p) if p.seq == seq => {}
            _ => return None,
        }
        let pending = self.pending.take()?;
        Some(Settled {
            seq,
            since_key: now.duration_since(pending.key_at),
            since_dispatch: now.duration_since(pending.dispatched_at),
        })
    }

    /// in-flight を失効させる。
    ///
    /// 「同期で行を差し替える出所は必ずここを通す」（spec §4.5・
    /// docs/superpowers/specs/2026-08-10-search-worker-design.md（docs/superpowers/ は削除済み。aa370a74 の版で読める））は、規約ではなく**機構**が守る
    /// （#1039）。呼び出しは [`crate::egui_shell::search_state::SearchState`] の**行の差し替えと同じ private
    /// メソッドの内側**にあり、`results` は private で、そこへ代入する経路が
    /// その 1 メソッドしか無いため、**差し替えを書いて失効を書き忘れる形が表現できない**。
    ///
    /// **機構が保証するのはその向きだけである。** このメソッドは `egui_shell` の内側から見えるので、
    /// 行を差し替えずにここだけ呼ぶ新しい経路は書ける（`rg "\.invalidate\(\)"` の production ヒットは
    /// [`crate::egui_shell::search_state::SearchState`] の行差し替え点 1 件だけで、本ファイルの
    /// `#[cfg(test)]` に 2 件。**行を差し替えずに呼ぶ経路はまだ無い**）。それを足すなら、`pending` の
    /// 生成 1 に対し破棄 1 が全終端にあるという不変条件を自分で確かめること。
    pub fn invalidate(&mut self) {
        self.pending = None;
    }

    /// 現在 in-flight の seq（無ければ 0）。判定器が「失効した結果を採っていないか」を読む材料である。
    ///
    /// **0 が sentinel として曖昧でないのは、[`SearchDispatch::issue`] が `next_seq += 1` を先に行い
    /// seq が 1 始まりだからである。** 消費者はこれに依存する: `pending_seq() == seq` を「その seq が
    /// まだ in-flight である」と読む形（`LauncherController::drain_search` が捨てた理由を切り分ける
    /// のに使う）は、0 と実在の seq が衝突しないことで初めて全域で正しい。
    pub fn pending_seq(&self) -> u64 {
        self.pending.as_ref().map_or(0, |p| p.seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_latest_seq() {
        let base = Instant::now();
        let mut d = SearchDispatch::default();
        let first = d.issue(base, base + Duration::from_millis(50));
        let second = d.issue(
            base + Duration::from_millis(60),
            base + Duration::from_millis(110),
        );
        assert!(second > first, "seq は単調に増える");
        assert!(
            d.accept(first, base + Duration::from_millis(120)).is_none(),
            "追い越された結果は採らない"
        );
        let settled = d
            .accept(second, base + Duration::from_millis(130))
            .expect("最新の seq は採る");
        assert_eq!(settled.since_key, Duration::from_millis(70), "打鍵起点");
        assert_eq!(
            settled.since_dispatch,
            Duration::from_millis(20),
            "dispatch 起点"
        );
    }

    #[test]
    fn accept_is_once_per_issue() {
        let base = Instant::now();
        let mut d = SearchDispatch::default();
        let seq = d.issue(base, base);
        assert!(d.accept(seq, base).is_some());
        assert!(
            d.accept(seq, base).is_none(),
            "同じ結果を二度採らない（採り込みは行の差し替えと一対一）"
        );
    }

    #[test]
    fn invalidate_drops_in_flight() {
        let base = Instant::now();
        let mut d = SearchDispatch::default();
        let seq = d.issue(base, base);
        d.invalidate();
        assert!(
            d.accept(seq, base).is_none(),
            "同期で行を差し替えたら in-flight は必ず古い（spec §4.5）"
        );
    }

    #[test]
    fn stale_result_is_dropped_after_synchronous_replacement() {
        let base = Instant::now();
        let mut d = SearchDispatch::default();
        // `c:\u` を打って worker が走り出した
        let in_flight = d.issue(base, base);
        // クエリを空にした → 行を差し替える側（`SearchState::put_rows`・#1039）が撃つ
        d.invalidate();
        // worker の結果が遅れて届く
        assert!(
            d.accept(in_flight, base + Duration::from_millis(20))
                .is_none(),
            "空クエリの下に古い行が生え直してはならない"
        );
    }
}
