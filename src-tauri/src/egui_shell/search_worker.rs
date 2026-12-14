//! 検索を実行する worker（#1004）。**プロセス寿命の 1 本**であり、要求は最新だけを走らせる。
//!
//! **都度 spawn を採らない理由**は `spawn_folder_load` の doc と対である——あちらの per-nav spawn は dead UNC の hang を隔離するための選択で、`engine.search` には転移しない（hang しない代わりに必ず共有 Mutex を要求する）。打鍵ごとに spawn すると、捨てるとわかっている結果のために lock と CPU を払う。
//!
//! **走り始めた検索は打ち切らない**——続けて打つときに古い検索が新しい要求を塞ぐのは、15 ms 未満の打鍵の対の直後に限られ、
//! 打ち切りで縮む額は測れる幅に入らなかった（`PERFORMANCE.md`「不採用: 新しい打鍵が来たら、走っている古い検索を打ち切る（#1670・2026-12-14 計測・HAL9000）」）。
//!
//! **`egui::Context` を持たない**——長寿命 worker が Context clone を握ると `RepaintScheduler` の Arc がウィンドウの `Destroyed` を越えて生き、停止を妨げる（#671）。起床は `wake_main_bypassing_gate` を使う（結果の採り込みを下限間隔の刻みで遅らせない・#1612）。

use std::sync::mpsc::{Receiver, Sender, channel};

use snotra_core::ui_types::SearchResult;
use tauri::Manager;

pub struct SearchRequest {
    pub seq: u64,
    pub query: String,
}

pub enum SearchMsg {
    Done {
        seq: u64,
        results: Vec<SearchResult>,
        /// H6 のゲート材料である。**engine lock を握っている区間で取る**（lock を増やさない）。
        index_entries: usize,
    },
}

/// 溜まった要求から最後の 1 つを選ぶ（最新クエリ勝ち）。
pub fn coalesce(first: SearchRequest, rest: impl Iterator<Item = SearchRequest>) -> SearchRequest {
    rest.fold(first, |_, next| next)
}

/// worker を 1 本立てる。`Sender` が drop されると `recv` が Err を返しループが終わる（join はしない・best-effort）。
///
/// **逆向きの契約が対である。** この worker の死（`AppState` 不在・engine lock の毒・将来足す
/// 経路のいずれでも）は、`req_rx` が drop されることで**送信側の `Err`** として現れ、
/// `LauncherController::run_search_with` の Plain 分岐が行をクリアして誤起動を止める。無界チャネル
/// ゆえ `Err` は「受け手が死んだ」以外を意味しない（混雑による偽陽性が無い）。**検知は 1 要求ぶん
/// 遅れる**——死を招いた要求は応答もクリアも得ず、次の送信が失敗して初めて現れる。
pub fn spawn_search_worker(app: tauri::AppHandle) -> (Sender<SearchRequest>, Receiver<SearchMsg>) {
    let (req_tx, req_rx) = channel::<SearchRequest>();
    let (msg_tx, msg_rx) = channel::<SearchMsg>();
    std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            // recv で 1 つ取った後、溜まっている分を吸って最後だけ採用する。
            let picked = coalesce(first, req_rx.try_iter());
            // **死ぬのが正しい。** `continue` にしてはならない——worker が生きたまま要求だけ
            // 落ちると、送信は成功し続け seq は永久に settle せず、UI は古い行を保ったまま
            // 無音になる——**沈黙する失敗を選ばない**。ここで抜ければ `req_rx`
            // が drop され、次の送信が `Err` として送信側へ死を伝える（→ `run_search_with` の
            // Plain 分岐が行をクリアする）。**現に到達しない**（`AppState` は Builder 段階で
            // manage され `unmanage` の呼び出し点は無い）が、到達したときに沈黙しない形を選ぶ。
            let Some(state) = app.try_state::<crate::AppState>() else {
                return;
            };
            let (results, index_entries) = {
                // 毒（poisoned）は debug/test でのみ生じる（release は `panic = "abort"`）。
                // ここで panic して死ぬのは正しい——不整合な `Engine` で検索を続けると診断が
                // 濁る。死は上と同じく送信側の `Err` として下流が受け止める。
                let mut engine = state.engine.lock().unwrap();
                let n = engine.entry_count();
                (engine.search(&picked.query), n)
            }; // lock 解放
            if msg_tx
                .send(SearchMsg::Done {
                    seq: picked.seq,
                    results,
                    index_entries,
                })
                .is_err()
            {
                return; // 受け手が消えた（プロセス終了）
            }
            crate::egui_shell::wake_main_bypassing_gate(&app);
        }
    });
    (req_tx, msg_rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(seq: u64, q: &str) -> SearchRequest {
        SearchRequest {
            seq,
            query: q.to_string(),
        }
    }

    #[test]
    fn coalesce_keeps_only_the_last_request() {
        let picked = coalesce(req(1, "c"), vec![req(2, "c:"), req(3, "c:\\")].into_iter());
        assert_eq!(picked.seq, 3, "溜まった要求は最後だけ走らせる");
        assert_eq!(picked.query, "c:\\");
    }

    #[test]
    fn coalesce_of_single_request_is_itself() {
        let picked = coalesce(req(7, "abc"), std::iter::empty());
        assert_eq!(picked.seq, 7);
    }
}
