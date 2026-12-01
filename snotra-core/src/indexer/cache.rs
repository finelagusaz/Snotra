//! `index.bin` の入出力——オンディスク形式（現行版と旧版へのフォールバックチェーン）、起動時の読み込み
//! （[`load_cache_with_stats`]・外れても走査しない）、キャッシュと走査の振り分け
//! （[`load_or_scan_with_stats`]・計測ハーネスが使う）、保存、旧版を現行版へ書き直す形式昇格。
//!
//! **書き込みは `INDEX_WRITE_LOCK` で単一書き手に直列化する**——`BinFile::save` の tmp→rename は
//! 固定 tmp 名での原子的置換ゆえ、複数経路が同時に書くと tmp を食い合って破損する。
//! **走査は起動の中では走らない**——走るのは背景の構築（初回構築・`/s`・走査対象の変更による
//! 再構築・`index.bin` を読めなかった起動・#1448）だけで、キャッシュヒットの起動は読むだけで
//! 終わる（判断の記録は `docs/adr/ADR-rescan-explicit-only.md`）。**ただし「更新の契機」と「`index.bin` を書く契機」は
//! 同じではない**——旧版を読んだ起動は中身を変えないまま現行版で書き直す。migemo が有効なのに kana の
//! 節を持たない現行版を読んだ起動も、kana を足して書き直す（#1563）。
//!
//! **現行版（v11）は列ファイルである**（[`super::colfile`]）。読むときはメモリマップして全件を検証し、
//! 索引の列はファイルを指す（ヒープへ写さない）。
//!
//! 版を足すときに揃える項目は `snotra-core/CLAUDE.md`「IndexCache バージョン変更チェックリスト」。
//! オンディスク内訳の計測は子モジュール [`breakdown`] が担う。

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::binfmt::{BinFile, peek_version, try_deserialize_with_header};
use crate::columns::Backing;
use crate::config::{Config, ScanPath};
use crate::index_tree::{IndexTree, NameArena};
use crate::search::SearchEngine;
use crate::str_arena::{LowerFileColumn, LowerNameColumn};

use super::columns::{CachedLower, CachedMasks};
use super::scan::scan_all;
use super::{AppEntry, IndexMaterial, Material, colfile, derive_columns, sort_entries_canonical};

// 計測専用: `index.bin` のオンディスク内訳（親の private なオンディスク構造体を直接読む）。
mod breakdown;
pub use breakdown::{CacheByteBreakdown, CacheByteRow, cache_byte_breakdown_in};

#[cfg(test)]
mod tests;

pub(crate) const INDEX_MAGIC: [u8; 4] = *b"INDX";
/// `index.bin` の現行フォーマット版。
///
/// 計測ハーネス（`tests/memory_footprint.rs`）が「読めた版が現行版か」を判定するために読む。
/// **版のリテラルを他所へ焼き込まないこと**——反復 8 で v6 へ上げたとき、ハーネスの注記だけ
/// が `5` のまま取り残され、「現行は v5。実運用点は v6 のまま」という**それ自体が矛盾した**
/// 文を出し続けた（現行が v5 なら v6 は存在しえない）。
///
/// **v11 は列ファイルである**（`super::colfile`・#1563）。v10 までの postcard の線上表現は
/// [`IndexCacheV10`] で読む旧版になった。
#[doc(hidden)]
pub const INDEX_CACHE_VERSION: u32 = 11;

/// postcard の線上表現（[`IndexCacheV10`]）で書かれた最後の版。v10 は製品が読んで v11 へ昇格させる
/// 旧版である（[`load_cache_in`] の v10 の分岐）。
const INDEX_V10: u32 = 10;

/// postcard の線上表現（[`IndexCacheV10`]）で書かれた最初の版。
///
/// これより後の postcard の版上げは派生の列の意味だけを変えた（v8・#1309、v9・#1285、v10・#1395）。
/// **製品は v7〜v9 を読まない**が、内訳の計測コード（`cache_byte_breakdown_in`）は同じ構造体で
/// `INDEX_WIRE_SINCE..=INDEX_V10` を読む——数えるのはバイトであって意味ではないからである。
/// v11 からは線上表現が列ファイルに替わったので、計測コードは目次から数える。
const INDEX_WIRE_SINCE: u32 = 7;

/// 索引の読み込み（`load_cache_with_stats`・`load_or_scan_with_stats`）の各フェーズ所要時間。
///
/// **`cache_load` と `total` の間に処理を足すときは、必ずここに並ぶ項目を作ること。**
/// 項目が無い処理は `total` にしか効かず、差を読む者がいなければ計測上は存在しないままに
/// なる（**規則の正本はここ**。反復 6 で実際に踏んだ経緯は
/// `PERFORMANCE.md`「採用: 背景再スキャンの比較を digest へ（ロード 395 → 312 ms・反復 6）」が持つ）。
///
/// **全項目を丸めずに [`Duration`] で運ぶ**（#1027 で `total` だけ、#1178 で残りを移した）。
/// ミリ秒への丸めは表示境界（`src-tauri` の `startup.rs` の `to_ms`・`main.rs` の
/// `[index-load]` 行・`tests/memory_footprint.rs` のフェーズ内訳）でだけ行う。
#[derive(Debug, Clone, Copy)]
pub struct LoadOrScanStats {
    pub cache_hit: bool,
    pub hash: Duration,
    pub cache_load: Duration,
    /// `index.bin` を開く時間。**`cache_load` の内数である**
    /// （他の項目と違い、フェーズの和には足さない）。
    ///
    /// `cache_load` は「開く」と「解析する」の 2 つを 1 つの数にしており、
    /// **両者はオンディスク形式の変更に対して逆向きに振る舞う**——読むバイトを減らせば前者は
    /// 減るが、形式を圧縮すれば後者は増えうる。分けずに測ると、どちらが効いたのか原理的に
    /// 区別できない。cache-miss の分岐では [`Duration::ZERO`]（読む対象が無い）。
    ///
    /// **v11（列ファイル・#1563）ではメモリマップを張る時間であり、ページはまだ読まれない。**
    /// ページが読まれるのは `cache_load − cache_read`（解析と全件検証）が触ったときなので、この値は
    /// v10 以前の「読む」と同じ区間ではない。前後の値を同じ区間として比べないこと。マップできない
    /// 場所では、今までどおり読んで写す時間である。
    pub cache_read: Duration,
    pub scan: Duration,
    pub sort: Duration,
    /// キャッシュ保存にかかった時間。**分岐によって和への足し方が違う。**
    ///
    /// cache-miss 分岐（scan して save する）では `scan` / `sort` に続く独立フェーズであり、
    /// フェーズの和に足す。**cache-hit 分岐で旧版昇格（`upgrade_legacy_cache_in`）が走った
    /// 場合はここに昇格の save 時間が入るが、`cache_load` の内数である**
    /// （`cache_read` と同じ扱い——足すと二重計上になり、`total` から差し引く残余計算が
    /// 負に振れる）。save は `load_cache_in` 呼び出しの
    /// 内側（`LegacyUpgrade::Write` で旧版を読んだとき）で起きるため、`cache_load` の外に
    /// 出しようがない。cache-hit かつ現行版を読んだときは [`Duration::ZERO`]。
    /// **この [`Duration::ZERO`] を「昇格が走らなかった」の判定に使ってはならない**——区別が
    /// 要る読み手は `LoadCacheResult::upgrade_save` の variant を見る（#1054 / #1063）。
    /// 判定を値に負わせないというこの規約は、分解能が ms から ns へ上がっても変わらない
    /// （#1178 で型が変わり、`Instant::elapsed` が 0 を返す確率は実質消えたが、
    /// **「昇格が走ったか」を表しているのは依然として variant のほうである**）。
    ///
    /// **この struct の生成元（`load_cache_with_stats`・`load_or_scan_with_stats`）は常に `LegacyUpgrade::Write` で
    /// 呼ぶ**——`LegacyUpgrade::Skip` は corpus テストの入口（`load_cached_entries`）と走査しない再構築の入口（`load_cached_material`）専用で、
    /// `LoadOrScanStats` を生成しない。ゆえにここでは `Skip` は考慮しなくてよい
    /// （`LoadCacheResult::upgrade_save` の doc は `Skip` 経由の `None` も併記しているが、
    /// それは `LoadCacheResult` 自体が両方の呼び出し元を持つため）。
    pub cache_save: Duration,
    /// 読み込み全体（起動では `load_cache_with_stats`）の所要時間。**丸めずに `Duration` で運ぶ。**
    ///
    /// 起動の計測コード（`src-tauri` の `startup.rs`）はこの値と外側の区間の差を
    /// `index_load_unattributed_ms` として出す。その引き算は両辺を同じ関数（`to_ms`）へ
    /// 通すので、**ここが丸めた値を入れると、外側と丸め方が食い違って差が負へ振れうる**（#1027）。
    ///
    /// **この要求を守る検査は見つかっていない。** 生成を四捨五入へ変える変異を入れて
    /// `docs/build-commands.md` のカテゴリ A〜F を一通り（fmt・clippy `--all-targets`・両 crate の
    /// `cargo test`・`cargo doc`・`npm test`・`governance:check`・Pester・`smoke:startup`・
    /// `smoke:egui`）と `bench-startup.ps1` を回したが、**どれも緑だった**（2026-08-25 実測）。
    ///
    /// 届かない理由は層ごとに違う。**テストは構造的に見ない**——`index_load_unattributed_ms` を
    /// 固定するテストは `Timeline` を直に組むので、この struct の生成側を一度も通らない
    /// （ゆえに「あちらへ検知器をもう 1 本足す」では塞がらない）。**`bench-startup.ps1` の
    /// `>= 0` が見るのは症状（負値）**であり、丸めが足す高々 1 ms が余裕（**機体依存**。
    /// 実測した構成では 3〜4 ms）に収まると掛からない。**切り捨てで丸める形に至っては出力が
    /// 変わらない**（`floor ∘ floor = floor`。`to_ms` が切り捨てであることは
    /// `to_ms_truncates_toward_zero` が固定している）ので、余裕がいくら小さくても発火しない。
    /// **ゆえにこの一行は規約でしか守られていない。**
    ///
    /// **これは「この値がミリ秒へ落ちる場所は 1 つだ」という主張ではない。** 表示のために
    /// `as_millis()` する消費者は別に在る（現在の一覧は `git grep "\.total\b"` が出す）。
    /// それらは各自の表示境界であって、上の引き算とは無関係である。
    pub total: Duration,
}

/// `load_cache_with_stats`・`load_or_scan_with_stats` の戻り値。
pub struct LoadOrScanResult {
    /// ロード or スキャンされた索引の材料（ツリーと派生データの組）。
    ///
    /// **`Vec<AppEntry>` ではない**——v7 は `target_path` をディスクに持たないので、
    /// 実体へ戻すと削った 312,691 回の確保がその場で復活する。
    ///
    /// **組のまま渡す。** ほどいた 2 値を持ち回せると、ツリーを伸ばしてマスクを追記し忘れる形が書けるようになる（正本は [`IndexMaterial`] の doc）。
    pub material: IndexMaterial,
    /// キャッシュが無く（または stale で）フルスキャンが走った場合 true。
    pub cache_changed: bool,
    /// `index.bin` が、返した材料と同じ走査の結果か（#1456）。engine の ledger の初期値になる
    /// ——偽なら、次の走査しない再構築は `index.bin` を読まずに走査する。
    pub cache_in_sync: bool,
    /// 各フェーズの所要時間。
    pub stats: LoadOrScanStats,
}

/// v5 フォーマット: ビットマスクに加えて lower_names / lower_file_names を保存。
/// 起動時に SearchEngine の Wave 1（normalize_for_match）を完全スキップできる。
///
/// **v4 との差は `normalized_keys` を持たないことだけである**（実測 35.56 MiB / 312,377 件）。
/// `target_path` から `normalize_entry_key_into` で導出できる純粋な派生であり、検索時に
/// 必要な候補についてだけ詰め直す形へ移した（`PERFORMANCE.md`「パスクエリ全走査のコスト — `normalized_keys` を保持するか導出するか」）。
///
/// **owned/borrowed を単一 struct に統合する（`Cow<'a, [T]>`）**。save は `Cow::Borrowed` で
/// `entries` の全件 clone を避けてシリアライズし、load は `Cow::Owned` で deserialize する
/// （`IndexCacheV10<'static>`）。単一 struct ゆえ「owned 版と borrowed 版でフィールド順がズレて
/// `index.bin` を無言破損する」footgun は型として起こり得ない。`Cow<[T]>` は Borrowed/Owned とも
/// 内側スライスの `serialize_seq` に委譲し `Vec<T>`/`&[T]` とバイト列が一致するため、
/// Cow 化そのものはバイト形式を変えない。形式の絶対安定は
/// `index_cache_on_disk_format_is_stable`（golden bytes）でガードする。
#[derive(Serialize, Deserialize)]
struct IndexCacheV10<'a> {
    built_at: u64,
    /// 表示名（`AppEntry.name`）。
    ///
    /// **型は `Vec<String>` ではなく [`NameArena`] だが、線上のバイト列は変わっていない**
    /// ——アリーナは `seq of str` として読み書きし、要素ごとの `String` を作らずに 1 本の
    /// バッファへ流し込む（正本は [`NameArena`] の doc）。ゆえにこの変更は
    /// `INDEX_CACHE_VERSION` のバンプを伴わず、旧版フォールバックも増えない。
    /// **検知器は `index_tree` 側の `arena_wire_format_is_identical_to_vec_of_string` である**
    /// ——下の golden は名前の形を混ぜて持たないので、この一致だけを守る役には立たない
    /// （適用範囲は [`NameArena`] の doc）。
    names: Cow<'a, NameArena>,
    is_folder: Cow<'a, [bool]>,
    /// ツリーの親（`crate::index_tree::TreeNodes::parent_of`）。
    parent: Cow<'a, [u32]>,
    /// ツリーの `table` 添字（`crate::index_tree::TreeNodes::aux_of`）。
    aux: Cow<'a, [u32]>,
    /// 拡張子と、親を持たないエントリのフルパスの intern 表。
    table: Cow<'a, [String]>,
    /// 保存時に測った整列済みフラグ。**5 列と違い、読む側は検証せずそのまま信じる**——
    /// 理由と被害範囲は [`crate::index_tree::IndexTree::from_parts`] の doc に書いてある
    /// （壊れた値の帰結は同スコアの tie-break の順序に閉じる）。
    sorted_by_path: bool,
    config_hash: u64,
    char_masks: Cow<'a, [u64]>,
    file_name_char_masks: Cow<'a, [u64]>,
    /// `None` = `names[i]` とバイト一致（実データで 86.6%）。
    ///
    /// **型は `[Option<String>]` ではなく [`LowerNameColumn`] だが、線上のバイト列は
    /// 変わっていない**——`names` が [`NameArena`] へ移ったのと同じ理屈で、要素ごとの
    /// `String` を作らずに 1 本のバッファへ流し込む（正本は `crate::str_arena` の doc）。
    /// **検知器は `str_arena` 側の `lower_name_column_wire_format_is_identical_to_vec_of_option_string`
    /// である**——下の golden は名前の形を混ぜて持たないので、この一致を守る役には立たない。
    lower_names: Cow<'a, LowerNameColumn>,
    /// 3 状態（`LowerFileName`）。「無い」と「`lower_name` と同一」を別の値で表す。
    ///
    /// 線上表現は `Vec<LowerFileName>` のままである（`lower_names` と同じ理屈。検知器は
    /// `lower_file_column_wire_format_is_identical_to_vec_of_lower_file_name`）。
    lower_file_names: Cow<'a, LowerFileColumn>,
}

/// v6 フォールバック用スキーマ（`target_path` を全件そのまま持つ旧形式）。
///
/// **v7 との差は `target_path` の表現だけである。** v6 は 312,691 件のフルパスを実体で持ち
/// （実測 36.01 MiB・ディスクの 70%）、v7 はツリーの親と拡張子 id に置き換えて持たない。
/// 読み込みはどちらも成功し、**違うのは確保の回数**——v6 を読むと `String` を 312,691 個
/// 余分に作り、`PathStore` へ組み替えた `assemble` が即座に捨てる。
#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct IndexCacheV6 {
    /// 昇格が持ち越す（[`BuiltAt::Carried`]）。**旧版のこの値は死んでいない。**
    built_at: u64,
    entries: Vec<AppEntry>,
    config_hash: u64,
    char_masks: Vec<u64>,
    file_name_char_masks: Vec<u64>,
    /// **v7 と線上表現が同一なので、同じ列の型で読む。** ここを `Vec<Option<String>>` の
    /// ままにすると、旧版の分岐でだけ per-entry の `String` が 41,994 個復活し、しかも
    /// `CachedLower::Collapsed` へ渡すために詰め替えが要る（正本は `crate::str_arena` の doc）。
    lower_names: LowerNameColumn,
    lower_file_names: LowerFileColumn,
}

/// v5 フォールバック用スキーマ（派生文字列を全件そのまま持つ旧形式）。
///
/// **v6 との差は `lower_names` / `lower_file_names` の表現だけである。** v5 は全 312,690 件を
/// 実体で持ち（実測 21.63 MiB）、v6 は共有を測って潰した形で持つ（1.90 MiB）。読み込みは
/// どちらも成功し、**違うのは確保の回数**——v5 を読むと 625,380 個の `String` を作り、
/// うち 527,000 個は `assemble` が即座に捨てる。
#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct IndexCacheV5 {
    /// 昇格が持ち越す（[`BuiltAt::Carried`]）。**旧版のこの値は死んでいない。**
    built_at: u64,
    entries: Vec<AppEntry>,
    config_hash: u64,
    char_masks: Vec<u64>,
    file_name_char_masks: Vec<u64>,
    lower_names: Vec<String>,
    lower_file_names: Vec<Option<String>>,
}

/// v4 フォールバック用スキーマ（末尾に `normalized_keys` を持つ旧形式）。
///
/// **読むだけで捨てる。** 導出可能な派生を持たない形へ移したため、v4 バイト列から
/// 復元するのは v5 と同じ 4 本（マスク 2 本 + lower 2 本）である。**それらは v4 にも
/// 揃っているので Wave 1 はスキップされたまま**で、v4 ユーザーの初回起動は遅くならない。
/// `Serialize` は**テストのときだけ**derive する。製品が v4 を書く経路はもう無い
/// （読むだけ・書くのは常に現行版）が、「中身は同じだが版だけ古い」状況を作る治具には要る。
#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct IndexCacheV4 {
    /// 昇格が持ち越す（[`BuiltAt::Carried`]）。**旧版のこの値は死んでいない。**
    built_at: u64,
    entries: Vec<AppEntry>,
    config_hash: u64,
    char_masks: Vec<u64>,
    file_name_char_masks: Vec<u64>,
    lower_names: Vec<String>,
    lower_file_names: Vec<Option<String>>,
    #[allow(dead_code)]
    normalized_keys: Vec<String>,
}

/// v3 フォールバック用スキーマ（ビットマスクのみ、lower names なし）。
#[derive(Serialize, Deserialize)]
struct IndexCacheV3 {
    /// 昇格が持ち越す（[`BuiltAt::Carried`]）。**旧版のこの値は死んでいない。**
    built_at: u64,
    entries: Vec<AppEntry>,
    config_hash: u64,
    char_masks: Vec<u64>,
    file_name_char_masks: Vec<u64>,
}

/// v2 フォールバック用スキーマ（ビットマスクフィールドなし）。
/// v2 キャッシュをヒットした場合はマスクなし（None）で返し、
/// SearchEngine::new() が通常通りマスクを計算する。
#[derive(Serialize, Deserialize)]
struct IndexCacheV2 {
    /// 昇格が持ち越す（[`BuiltAt::Carried`]）。**旧版のこの値は死んでいない。**
    built_at: u64,
    entries: Vec<AppEntry>,
    config_hash: u64,
}

/// `index.bin` の有効性を判定するキー。**走査対象そのものの同一性だけを表す**（入力の内訳と、
/// `include_path_env` / `migemo_enabled` を含めない理由は [`scan_identity_hash`] の doc）。
///
/// **この値は `index.bin` に焼き込まれ、次の起動が同じ計算で照合する**（[`load_cache_in`] の
/// 各分岐の `config_hash != config_hash` 判定）。ゆえに**入力・順序・ハッシュ関数のどれを変えても
/// 全ユーザーのキャッシュが一斉に無効になる**——不一致は破損ではなく「設定が変わった」と
/// 読まれるので、次の起動は cache-miss になり、背景の構築で全走査を払う（索引の更新は
/// 明示操作だけという設計上、これが自動で走る唯一の場所である・#1448 で起動の中から背景へ移した）。
///
/// **[`DefaultHasher`] の出力は Rust のリリース間で安定しない**（std の契約——値ではなく
/// アルゴリズムが未規定である）。ツールチェインを上げた版を配ると、設定を何も変えていない
/// ユーザーが一度だけ全走査を払いうる。**症状は「その日の起動だけ構築中が続く」で、検索結果は
/// 正しいまま**ゆえ挙動テストでは検出されない。安定を要求するなら std ではないハッシュへ
/// 移すことになり、それ自体が同じ一斉無効化を 1 回払う。
fn compute_config_hash(scan: &[ScanPath], show_hidden_system: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    for sp in scan {
        sp.path.hash(&mut hasher);
        sp.extensions.hash(&mut hasher);
        sp.include_folders.hash(&mut hasher);
    }
    show_hidden_system.hash(&mut hasher);
    hasher.finish()
}

/// `compute_config_hash`（private）を crate 外から呼ぶための薄い入口。**走査対象そのものの
/// 同一性だけを表す**——入力は `scan` と `show_hidden_system` の 2 つだけで、
/// `include_path_env` / `migemo_enabled` は含まない（それらは走査ではなく索引の**構築**を
/// 左右する入力であり、`engine::IndexInputs` が別に持つ）。
///
/// **消費者は `src-tauri` の `scan_log`（`scan-log.jsonl` の `scan_id`）である**——進捗表示の
/// 分母を、いまと同じ走査対象で完走した記録の行に限るために照合する。`DefaultHasher::new()` は
/// 固定キーなので、値はプロセスをまたいで安定する（`index.bin` の `config_hash` と同じ前提）。
/// **`extensions` / `include_folders` を変えただけでも値は変わる**ので、分母は出なくなる
/// （表示がフォルダ数だけへ落ちるだけで、無害である）。
/// **内部を丸ごと公開する代わりに、比較に要る計算だけをここへ閉じ込めてある。**
pub fn scan_identity_hash(scan: &[ScanPath], show_hidden_system: bool) -> u64 {
    compute_config_hash(scan, show_hidden_system)
}

fn cache_bin_file_in(dir: &Path) -> BinFile {
    BinFile::new_in(dir, INDEX_MAGIC, INDEX_CACHE_VERSION, "index.bin")
}

/// `index.bin` が示す最終構築時刻（UNIX 秒）を読む。読めなければ `None`。
///
/// **索引本体を読まない。** 設定アプリがこれを呼ぶので、17 MiB の確保を持ち込まない。
///
/// **`built_at` が全版で先頭フィールドであることは、観測された性質であって契約ではない**
/// （v2 から現行版まで確認した）。新しい版を足すときも先頭へ置くこと——この依存は
/// `index_cache_on_disk_format_is_stable` の assertion 1 本が固定している。
pub fn index_built_at_in(dir: &Path) -> Option<u64> {
    // u64 の postcard varint は最大 10 バイト。
    cache_bin_file_in(dir).peek_first_field::<u64>(10)
}

/// `index.bin` に載っているときだけエントリを返す（**走査は絶対にしない**）。実データを
/// corpus として使うテスト専用。
///
/// **`load_or_scan_with_stats` で代用してはならない。** あちらの cache-miss の分岐は全走査を
/// 走らせたうえで `index.bin` を書く。`INDEX_WRITE_LOCK` はプロセス内の `static` ゆえ、
/// **テストバイナリが複数プロセスに分かれると排他が効かず**、固定 tmp 名（`index.bin.tmp`）の
/// 食い合いでキャッシュが壊れうる（`snotra-core/CLAUDE.md`「index.bin 書き込みの排他」）。
/// 開発者の `cargo test` が黙って C ドライブを全走査する副作用も同時に消える。
///
/// **既定のスイートで実データを読むテストはすべてここを通すこと**（`search/tests/path.rs` の
/// corpus 2 件と `tests/path_query_cost.rs` の `derives_same_bytes_as_normalize_entry_key`）。
/// `#[ignore]` の計測ハーネスのうち `cached_masks` を要するものだけは
/// [`load_or_scan_with_stats`] のままでよい——手元で 1 つずつ意図して走らせるものであり、
/// 実運用の起動経路を測ることが目的だからである。
///
/// **返すのはツリーを実体へ戻したものであり、ディスクに在った文字列ではない**（v7 は
/// `target_path` を持たない）。ゆえに「組み直しが原文と一致するか」をこの返り値と
/// 突き合わせても、**組み直しの結果どうしを比べることになる**。その照合の裏付けは
/// `index_tree_raw_matches_frozen_v6_specimen`（旧形式の凍結バイト列が唯一の原文）が持つ。
///
/// **返せなかったときは理由を [`CachedEntriesMiss`] で返す。** corpus テストは理由を区別して
/// スキップを報せる——区別しないと、緑が「実データで一致した」のか「何も走らなかった」のかが
/// 出力から分からない（#1400）。
#[doc(hidden)]
pub fn load_cached_entries(
    scan: &[ScanPath],
    show_hidden_system: bool,
) -> Result<Vec<AppEntry>, CachedEntriesMiss> {
    let dir = Config::config_dir().ok_or(CachedEntriesMiss::NoConfigDir)?;
    load_cached_entries_in(&dir, compute_config_hash(scan, show_hidden_system))
}

/// [`load_cached_entries`] が `index.bin` からエントリを返せなかった理由。文言は持たない
/// （組み立てるのは corpus テストの側である）。
///
/// **版で分ける 3 つは、ヘッダーの版と [`INDEX_CACHE_VERSION`] の大小だけで決める**
/// （[`classify_cache_miss`]）。フォールバックチェーンが読む版の一覧はここへ写さない——写すと、
/// 版を足すたびに分類だけが古くなる。
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachedEntriesMiss {
    /// `Config::config_dir` が引けない。
    NoConfigDir,
    /// `index.bin` が無い、または読めない。
    NoFile,
    /// 短すぎるか magic が違い、版を読めない。
    Unrecognized,
    /// 現行より古い版で、読めなかった。設計上読まない版（`load_cache_in` の v6 分岐の手前の
    /// コメント）のほか、読める旧版でも `config_hash` が食い違えばここに入る。どれも現行版で
    /// 置き換えれば読める。
    Older { found: u32 },
    /// 現行より新しい版（このコードより新しい製品が書いた）。
    Newer { found: u32 },
    /// 現行版だが受け付けなかった（`config_hash` の不一致や、壊れた本体）。
    Rejected,
}

/// [`load_cached_entries`] を `dir` 注入で行う（分類のテスト用）。
fn load_cached_entries_in(
    dir: &Path,
    config_hash: u64,
) -> Result<Vec<AppEntry>, CachedEntriesMiss> {
    // **実体化の規則は `IndexTree::materialize` の 1 つである。** ここに写しを置いていた
    // ときは、ツリー →`Vec<AppEntry>` の規則が 2 部出荷されていた——片方に触れば corpus テストは
    // 製品が決して見ないデータを検証することになる（`index_tree.rs` の `//!` が「辿る規則は
    // 1 つ」と定めているのと同じ理屈で、戻す規則も 1 つでなければならない）。
    //
    // **`LegacyUpgrade::Skip` を渡す。** ここは開発者の実 `%APPDATA%\Snotra\index.bin` を
    // 読む corpus テストの入口であり（`search/tests/common.rs`）、`Write` にすると
    // テストを走らせるだけで実データを書き換える。
    match load_cache_in(dir, config_hash, LegacyUpgrade::Skip) {
        Some(result) => Ok(result.material.materialize()),
        None => Err(classify_cache_miss(dir)),
    }
}

/// `load_cache_in` が `None` を返した後に、その理由を `index.bin` のヘッダーから決める。
///
/// **バイト列を読み直す。** 間に `index.bin` が置き換わると分類がずれうるが、通るのは corpus
/// テストの入口だけで、ずれても出る文言が変わるだけである。
fn classify_cache_miss(dir: &Path) -> CachedEntriesMiss {
    use crate::error::BinError;

    let Some(bytes) = cache_bin_file_in(dir).load_bytes() else {
        return CachedEntriesMiss::NoFile;
    };
    // **ヘッダーの照合は `try_deserialize_with_header` の 1 つを通す**（magic を見てから版を見る。
    // 配置を知るのは `binfmt` だけにする）。`()` で読むのは、本体を復号せずに照合だけを使うためである。
    match try_deserialize_with_header::<()>(&bytes, INDEX_MAGIC, INDEX_CACHE_VERSION) {
        Err(BinError::VersionMismatch { actual, .. }) if actual < INDEX_CACHE_VERSION => {
            CachedEntriesMiss::Older { found: actual }
        }
        Err(BinError::VersionMismatch { actual, .. }) => CachedEntriesMiss::Newer { found: actual },
        Err(BinError::MagicMismatch { .. } | BinError::BufferTooShort) => {
            CachedEntriesMiss::Unrecognized
        }
        // 版は現行と一致した。
        Ok(()) | Err(BinError::DeserializeFailed | BinError::SerializeFailed) => {
            CachedEntriesMiss::Rejected
        }
    }
}

/// 走査して正準の並びへ整列するまで（保存はしない）と、その 2 段の所要時間。
struct Scanned {
    entries: Vec<AppEntry>,
    scan: Duration,
    sort: Duration,
}

/// 全走査して [`sort_entries_canonical`] を通し、2 段を測って返す。
///
/// **保存する分岐と保存しない分岐（`Config::config_dir` が引けないとき）が同じここを通る。**
/// 書き起こすと計測コードが 2 部出荷になり、片方だけが段を足したときに `scan` / `sort` の
/// 意味が分岐ごとにずれる——**どちらの分岐を測ったのかは `LoadOrScanStats` の値からは
/// 区別できない**ので、ずれても数字はもっともらしいまま残る。**再構築の経路
/// （[`rebuild_and_save`]）も同じ理由でここを通る**——`scan-log.jsonl` の `scan_ms` / `sort_ms` と
/// 起動時の `LoadOrScanStats` の同名の区間が、同じ範囲を測る。
///
/// **`INDEX_WRITE_LOCK` は取らない。** 走査は共有資源に触れないが、保存する分岐は
/// 「走査から保存までを 1 回のロック取得で覆う」ことに依存している（→
/// [`upgrade_legacy_cache_in`] だけがその例外である理由は `LoadCacheResult::upgrade_save`
/// の doc）。ゆえにロックの範囲は呼び出し側が決める。
fn scan_and_sort_timed(scan: &[ScanPath], show_hidden_system: bool, dirs: &AtomicUsize) -> Scanned {
    let scan_started = Instant::now();
    let mut entries = scan_all(scan, show_hidden_system, dirs);
    let scan_took = scan_started.elapsed();

    let sort_started = Instant::now();
    sort_entries_canonical(&mut entries);
    let sort_took = sort_started.elapsed();

    Scanned {
        entries,
        // **shorthand を使わない。** `scan` は同スコープの `scan: &[ScanPath]` 引数の名前で
        // あり、フィールド名と衝突する（#1178）。
        scan: scan_took,
        sort: sort_took,
    }
}

/// `load_or_scan_with_stats` と同じ手順を `dir` 注入で行う（統合テスト用）。
///
/// **製品の入口（`Config::config_dir()` を解決する側）でテストを書かないこと。**
/// 実 `%APPDATA%\Snotra` を読み書きし、テスト実行が実運用のデータを動かす（#1013・
/// `snotra-core/CLAUDE.md`「開発ルール」）。
///
/// **「`load_or_scan` と同じで、ただし〜」と書いてはならない**（かつてそう書いていた）。その関数は #984 で削除され、この doc だけが実在しない名前を基準に自分を説明する状態になっていた。
fn load_or_scan_with_stats_in(
    dir: &Path,
    scan: &[ScanPath],
    show_hidden_system: bool,
    migemo_enabled: bool,
) -> LoadOrScanResult {
    let MissedLoad {
        total_started,
        hash: hash_took,
        cache_load: cache_load_took,
        config_hash: current_hash,
    } = match try_load_with_stats_in(dir, scan, show_hidden_system, migemo_enabled) {
        Ok(hit) => return hit,
        Err(missed) => missed,
    };
    // 権威的書き手: scan + sort + save を書き込みロック保持下で行い、
    // 別ビルドとの index.bin 同時書き込みを防ぐ。
    // フェーズ計測はクロージャの戻り値として持ち出す。
    let (material, saved, scan_took, sort_took, cache_save_took) = with_index_write_lock(|| {
        // **shorthand を使わない**（`scan` は引数名と衝突する・#1178）。
        let Scanned {
            entries,
            scan: scan_took,
            sort: sort_took,
        } = scan_and_sort_timed(scan, show_hidden_system, &AtomicUsize::new(0));

        let cache_save_started = Instant::now();
        // **保存が返す索引をそのまま使う**（書いた列ファイルをマップした索引・`save_columns_in`）。
        // 走査結果を保存のために建て直させると、同じ索引を 2 回組むことになる。
        let (material, saved) =
            save_cache_sorted_in(dir, entries, current_hash, BuiltAt::Scanned, migemo_enabled);
        let cache_save_took = cache_save_started.elapsed();

        (material, saved, scan_took, sort_took, cache_save_took)
    });

    let stats = LoadOrScanStats {
        cache_hit: false,
        hash: hash_took,
        cache_load: cache_load_took,
        // cache-miss の分岐は `index.bin` を読み切れていない（不在・stale・破損のいずれか）。
        cache_read: Duration::ZERO,
        scan: scan_took,
        sort: sort_took,
        cache_save: cache_save_took,
        total: total_started.elapsed(),
    };

    LoadOrScanResult {
        // **cache-miss でも派生データを持って返る。** 保存側が `index.bin` へ書いたのと同じ 4 本であり、キャッシュヒット時に `load_cache_in` が返すものと**表現まで同じ**である（どちらも `collapse_lower_pair` = `measure_derived_sharing` を通した `Collapsed`）。ゆえに `cache_changed` は「どのコンストラクタが選ばれるか」を決めない。
        material,
        cache_changed: true,
        cache_in_sync: saved,
        stats,
    }
}

/// [`try_load_with_stats_in`] が外れたときに、それまでに測った区間を呼び出し側へ運ぶ。
struct MissedLoad {
    total_started: Instant,
    hash: Duration,
    cache_load: Duration,
    config_hash: u64,
}

/// キャッシュを読む。当たれば `Ok`、外れたら `Err` でそれまでの区間を返す。**走査も、外れたときの
/// 保存もしない**——そこから先は呼び出し側が決める（[`load_or_scan_with_stats_in`] は走査し、
/// [`load_cache_with_stats_in`] は空を返す・#1448）。
///
/// 旧版は `LegacyUpgrade::Write` で読み、その場で現行版へ書き戻す（当たった分岐でだけ起きる）。
fn try_load_with_stats_in(
    dir: &Path,
    scan: &[ScanPath],
    show_hidden_system: bool,
    migemo_enabled: bool,
) -> Result<LoadOrScanResult, MissedLoad> {
    let total_started = Instant::now();

    let hash_started = Instant::now();
    let current_hash = compute_config_hash(scan, show_hidden_system);
    let hash_took = hash_started.elapsed();

    let cache_load_started = Instant::now();
    if let Some(result) =
        load_cache_in_with(dir, current_hash, LegacyUpgrade::Write, migemo_enabled)
    {
        let cache_load_took = cache_load_started.elapsed();
        let stats = LoadOrScanStats {
            cache_hit: true,
            hash: hash_took,
            cache_load: cache_load_took,
            cache_read: result.read,
            scan: Duration::ZERO,
            sort: Duration::ZERO,
            // 昇格が走らなかった分岐は `None` ゆえ `ZERO`。
            // **この値は計測用であって、昇格の有無の判定には使えない**——判定を負っているのは
            // 向こうの variant であり、こちらは時間を運ぶだけである（#1054 / #1063）。
            // `cache_load` の内数——フェーズの和には足さない。
            cache_save: result.upgrade_save.unwrap_or(Duration::ZERO),
            total: total_started.elapsed(),
        };
        return Ok(LoadOrScanResult {
            material: result.material,
            cache_changed: false,
            cache_in_sync: true,
            stats,
        });
    }
    Err(MissedLoad {
        total_started,
        hash: hash_took,
        cache_load: cache_load_started.elapsed(),
        config_hash: current_hash,
    })
}

/// 起動時の読み込み（#1448）。キャッシュが読めればそれを返し、**読めなければ走査せず空の材料を返す**。
/// 走査と保存は、呼び出し側が背景の構築へ回す——起動の中で走査すると、全走査のあいだ
/// トレイもホットキーも出ない。
///
/// 外れたときの返り値は、`cache_hit` / `cache_changed` / `cache_in_sync` がどれも偽で、`stats` は
/// 外れるまでに測った区間（`hash`・`cache_load`・`total`）だけを持つ。保存先が引けない環境でも
/// 同じく空を返す。旧版は、これまでどおり当たった分岐で昇格する（[`try_load_with_stats_in`]）。
pub fn load_cache_with_stats(
    scan: &[ScanPath],
    show_hidden_system: bool,
    migemo_enabled: bool,
) -> LoadOrScanResult {
    match Config::config_dir() {
        Some(dir) => load_cache_with_stats_in(&dir, scan, show_hidden_system, migemo_enabled),
        None => missed_without_scan(Instant::now(), Duration::ZERO, Duration::ZERO),
    }
}

/// [`load_cache_with_stats`] を `dir` 注入で行う（テスト用）。
fn load_cache_with_stats_in(
    dir: &Path,
    scan: &[ScanPath],
    show_hidden_system: bool,
    migemo_enabled: bool,
) -> LoadOrScanResult {
    match try_load_with_stats_in(dir, scan, show_hidden_system, migemo_enabled) {
        Ok(hit) => hit,
        Err(missed) => missed_without_scan(missed.total_started, missed.hash, missed.cache_load),
    }
}

/// 走査しなかった cache-miss の返り値（空の材料）。
fn missed_without_scan(
    total_started: Instant,
    hash: Duration,
    cache_load: Duration,
) -> LoadOrScanResult {
    LoadOrScanResult {
        material: IndexMaterial::from_tree(IndexTree::empty()),
        cache_changed: false,
        cache_in_sync: false,
        stats: LoadOrScanStats {
            cache_hit: false,
            hash,
            cache_load,
            cache_read: Duration::ZERO,
            scan: Duration::ZERO,
            sort: Duration::ZERO,
            cache_save: Duration::ZERO,
            total: total_started.elapsed(),
        },
    }
}

/// キャッシュを読む、無ければ全走査して保存する。返すのは [`LoadOrScanResult`]——索引の材料（[`IndexMaterial`]）とフェーズ計測である。
///
/// 保存先（`Config::config_dir()`）を解決してから [`load_or_scan_with_stats_in`] へ委譲する薄い
/// ラッパーである。解決できない環境では保存できないが索引は建てられる——`save_cache_sorted` の
/// `None` 分岐と同じ方針で、走査はして `index.bin` へは書かない。
///
/// **cache-hit でも書きうる。** 常に `LegacyUpgrade::Write` で読むので、置かれているのが
/// 旧版なら**その場で現行版へ書き戻す**（`upgrade_legacy_cache_in`）。ゆえに `#[ignore]` の
/// 計測ハーネスがこれを呼ぶと、**1 回目の実行が開発者の実 `index.bin` を現行版へ変える**
/// ——旧版のロードを測りたければ**先に退避すること**。2 回目以降は昇格後の姿しか測れず、
/// しかも出力は成功時とまったく同じに見える。実データを**書き換えずに**読む口は
/// [`load_cached_entries`]（`LegacyUpgrade::Skip`）で、既定のスイートはそちらを通る。
pub fn load_or_scan_with_stats(
    scan: &[ScanPath],
    show_hidden_system: bool,
    migemo_enabled: bool,
) -> LoadOrScanResult {
    match Config::config_dir() {
        Some(dir) => load_or_scan_with_stats_in(&dir, scan, show_hidden_system, migemo_enabled),
        None => {
            // **ここだけ `with_index_write_lock` を経由しない。** 保存先が無いので
            // `index.bin` を書かず、保護すべき共有資源（tmp→rename の書き込み対象）が
            // そもそも存在しない——「index.bin を書く経路は排他を経由する」契約
            // （→「index.bin 書き込みの排他」）が対象を持たないだけで、免除ではない。
            let total_started = Instant::now();

            // **shorthand を使わない**（`scan` は引数名と衝突する・#1178）。
            let Scanned {
                entries,
                scan: scan_took,
                sort: sort_took,
            } = scan_and_sort_timed(scan, show_hidden_system, &AtomicUsize::new(0));

            LoadOrScanResult {
                material: IndexMaterial::from_tree(IndexTree::build(entries)),
                cache_changed: true,
                cache_in_sync: false,
                stats: LoadOrScanStats {
                    cache_hit: false,
                    // **照合する相手が居ないので計算しない。** `config_hash` は `index.bin` へ
                    // 焼き込んで次の起動と突き合わせるための値であり、書かない分岐では
                    // 消費者が居ない（かつては捨てる前提で計算し、この項目を埋めていた）。
                    hash: Duration::ZERO,
                    cache_load: Duration::ZERO,
                    cache_read: Duration::ZERO,
                    scan: scan_took,
                    sort: sort_took,
                    cache_save: Duration::ZERO,
                    total: total_started.elapsed(),
                },
            }
        }
    }
}

/// `index.bin` へ書く `built_at` の出どころ。
///
/// **「走査した時刻」を示す値なので、走査していない書き手が現在時刻を打ってはならない。**
/// 形式昇格（[`upgrade_legacy_cache_in`]）は旧版のバイト列を現行版へ詰め替えるだけで
/// 走査を伴わないため、ここで現在時刻を打つと**索引の中身は何日も前のまま、示す時刻だけが
/// 今**になる。表示（設定アプリの最終構築日時・[`index_built_at_in`]）はそれを唯一の手がかりに
/// 「再構築が要ることに気づく」ためにあるので、嘘をつく相手は**最も索引が古い層**——旧版のまま
/// 放置していたユーザー——に限られる。
///
/// **引数にしてあるのは、書き手に選ばせるためではなく選ばざるを得なくするためである。**
/// 既定を「現在時刻」にすると、走査しない書き手を足した日に何も書かなくても通ってしまう。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuiltAt {
    /// いま走査した結果を書く。
    Scanned,
    /// 走査していない（形式昇格）。読めた値をそのまま持ち越す。
    Carried(u64),
}

impl BuiltAt {
    fn resolve(self) -> u64 {
        match self {
            BuiltAt::Scanned => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            BuiltAt::Carried(secs) => secs,
        }
    }
}

/// エントリをツリーへ組み替えて保存し、**そのツリーと、書いたばかりの派生データを返す**。
///
/// **`&[AppEntry]` を借りる形にしてはならない。** v7 が書くのはツリーであり、ツリーを建てる段は
/// `target_path` の `String` を move で吸い上げる。借りる形にすると保存のたびに全件を
/// clone することになり、削ったはずの 36.01 MiB が保存経路で復活する。返り値にしてあるのは、
/// 呼び出し側がそのまま索引の材料に使えるようにするためである（`rebuild_and_save` と
/// cache-miss の分岐が実際にそうする）。
///
/// **派生データを持たない材料を返す分岐がある。** `config_dir` が引けないときは `index.bin` を書かないので派生データも計算しない——常に計算する形にすると、誰も読まない列を全件ぶん組み立てることになる。**この分岐がこの性質の正本である**（数え上げは他へ書かない）。
///
/// **2 つ目の値は `index.bin` へ書けたか**（[`save_cache_sorted_in`] の返り値）。保存先が引けない
/// 分岐は書かないので偽である。
fn save_cache_sorted(
    entries: Vec<AppEntry>,
    config_hash: u64,
    migemo_enabled: bool,
) -> (IndexMaterial, bool) {
    let Some(dir) = Config::config_dir() else {
        return (IndexMaterial::from_tree(IndexTree::build(entries)), false);
    };
    save_cache_sorted_in(&dir, entries, config_hash, BuiltAt::Scanned, migemo_enabled)
}

/// `save_cache_sorted` と同じ保存処理を `dir` 注入で行う（統合テスト用、issue #429）。
///
/// **`INDEX_WRITE_LOCK` は取らない**（`save_cache_sorted` と同じ契約で、呼び出し側が保持する）。
/// この契約は型に無いので、**呼び出し元をこのモジュールの中に閉じておくこと**が唯一の担保で
/// ある（→「index.bin 書き込みの排他」）。導出だけを要する検知器は [`derive_columns`] を呼ぶ。
///
/// **書いた列ファイルをそのまま索引の材料にする**（#1563）。導出した列から索引を組んで列ファイルへ
/// 書く。書けたら、そのファイルをメモリマップして解析した索引を返す（[`save_columns_in`]）。
/// 計算したものを捨てて作り直さない（`PERFORMANCE.md`「採用: 保存が返した派生データを cache-miss がそのまま使う」）。
///
/// **書き込みの失敗は索引に影響しない。** 書けなければ、書こうとした所有バッファをそのまま
/// 同じ解析へ通す。次回が cache-miss になるだけで、この起動の索引は正しい。
///
/// **2 つ目の値は書けたかである**（#1456）。書けなかった走査の後の `index.bin` は、いまの索引と別の
/// 走査の結果でありうる。走査しない再構築（[`load_cached_material`]）がそれを読まないよう、
/// engine の ledger がこの値を持つ。
fn save_cache_sorted_in(
    dir: &Path,
    entries: Vec<AppEntry>,
    config_hash: u64,
    built_at: BuiltAt,
    migemo_enabled: bool,
) -> (IndexMaterial, bool) {
    let (tree, masks) = derive_columns(entries).into_cached_masks();
    let engine = SearchEngine::new_with_cached_masks(tree, masks, migemo_enabled);
    save_columns_in(dir, &engine, config_hash, built_at)
}

/// 組んだ索引を列ファイルとして `index.bin` へ書き、その索引の材料を返す。
///
/// 書けたら書いたファイルをメモリマップして解析する（索引の列はヒープから消え、ファイルを指す）。
/// 書けなかった・読み直しが検証に落ちたときは、書こうとした所有バッファをそのまま解析する（写さない）。
///
/// **`INDEX_WRITE_LOCK` は取らない**（呼び出し側が保持する・[`save_cache_sorted_in`] と同じ契約）。
fn save_columns_in(
    dir: &Path,
    engine: &SearchEngine,
    config_hash: u64,
    built_at: BuiltAt,
) -> (IndexMaterial, bool) {
    let bf = cache_bin_file_in(dir);
    let owned = colfile::write(&engine.columns_ref(), built_at.resolve(), config_hash);
    let saved = bf.save_bytes(owned.bytes());
    if !saved {
        eprintln!("[indexer] failed to save {}", bf.path().display());
    }
    let parse = |backing: Backing| colfile::parse(Arc::new(backing));
    let mapped = saved
        .then(|| Backing::open(bf.path()))
        .flatten()
        .and_then(parse);
    let parsed = match mapped {
        Some(parsed) => parsed,
        None => parse(owned).expect("書いたばかりの列ファイルは検証を通る"),
    };
    (
        IndexMaterial::prepared(SearchEngine::from_columns(parsed.columns)),
        saved,
    )
}

/// `index.bin` に載っている索引の材料を、**走査も書き込みもせずに**読む（#1456）。
///
/// 走査対象（`scan` と `show_hidden_system`）が同じでも、`include_path_env` と `migemo_enabled` を
/// 切り替えれば索引は建て直しになる。その 2 つは走査の結果を変えない（PATH エントリは保存の後に
/// マージし、kana 列は `index.bin` が持っていれば使い、無ければ組み立て〈`SearchEngine::from_material`〉
/// が足す・#1563）ので、読み直して建てれば全走査と同じ索引になる。
/// 走査対象が違う・ファイルが無い・壊れているときは `None` を返し、呼び出し側は走査する。
///
/// **`LegacyUpgrade::Skip` で読む。** 旧版を読んでも書き戻さない——起動の後に `index.bin` を書くのは
/// 走査（[`rebuild_and_save`]）だけに保つ。
///
/// **読んだものが engine の索引と同じ走査の結果かは、ここでは分からない。** 走査対象のハッシュが
/// 合っても、前の走査で保存に失敗していれば、さらに前の走査の結果が残っている。それを見張るのは
/// 呼び出し側（engine の ledger の `cache_in_sync`）である。
pub fn load_cached_material(scan: &[ScanPath], show_hidden_system: bool) -> Option<IndexMaterial> {
    let dir = Config::config_dir()?;
    load_cached_material_in(&dir, compute_config_hash(scan, show_hidden_system))
}

/// [`load_cached_material`] を `dir` 注入で行う（テスト用）。
fn load_cached_material_in(dir: &Path, config_hash: u64) -> Option<IndexMaterial> {
    load_cache_in(dir, config_hash, LegacyUpgrade::Skip).map(|result| result.material)
}

/// Force rebuild: scan and save cache, regardless of existing cache.
/// Called from settings dialog (Phase 5).
///
/// **書いた派生データをそのまま返す。** かつては捨てており、呼び出し側はツリーしか受け取れず Wave 1/2 を建て直していた——**計算したものを捨ててから、同じものを作り直していた**（額は `PERFORMANCE.md`「採用: `PrebuiltIndex` を `CachedMasks` 込みで建てる」）。
///
/// **派生データを持つかは [`IndexMaterial`] の内側の話である**（保存先が引けない分岐では計算しない）。**持たない場合を数え上げてはならない**——正本は `save_cache_sorted` の分岐である。
///
/// PATH エントリをマージするなら [`IndexMaterial::extend_with_path_entries`] を通すこと。
///
/// **区間を測って [`RebuildStats`] として返す。** 走査と整列は cache-miss の分岐と同じ
/// `scan_and_sort_timed` を通る（区間の意味を経路ごとにずらさない）。`dirs` は走査が
/// フォルダ数を足していくカウンタで、呼び出し側は走査中に別スレッドから読める（[`scan_all`]）。
pub fn rebuild_and_save(
    scan: &[ScanPath],
    show_hidden_system: bool,
    dirs: &AtomicUsize,
    migemo_enabled: bool,
) -> (IndexMaterial, RebuildStats) {
    // 権威的書き手: scan + sort + save を書き込みロック保持下で行い、
    // 別の書き手との index.bin 同時書き込みを防ぐ。
    with_index_write_lock(|| {
        // **shorthand を使わない**（`scan` は引数名と衝突する・#1178）。
        let Scanned {
            entries,
            scan: scan_took,
            sort: sort_took,
        } = scan_and_sort_timed(scan, show_hidden_system, dirs);
        let scanned = entries.len();
        let config_hash = compute_config_hash(scan, show_hidden_system);
        let save_started = Instant::now();
        let (material, saved) = save_cache_sorted(entries, config_hash, migemo_enabled);
        let save_took = save_started.elapsed();
        let stats = RebuildStats {
            scan: scan_took,
            sort: sort_took,
            save: save_took,
            scanned,
            dirs: dirs.load(Ordering::Relaxed),
            saved,
        };
        (material, stats)
    })
}

/// [`rebuild_and_save`] の区間と数、と保存の成否。**区間と数は、どの分岐を通ったかの判定には使わない。**
#[derive(Debug, Clone)]
pub struct RebuildStats {
    /// `scan_all` の区間。
    pub scan: Duration,
    /// `sort_entries_canonical` の区間。
    pub sort: Duration,
    /// `save_cache_sorted` の呼び出しの区間。**派生列の導出（`derive_columns`）・索引の組み立て
    /// （`assemble`。migemo が有効なら kana も）・列ファイルの書き出し・書いたファイルのマップと全件
    /// 検証を含む**（v11・#1563。v10 以前は組み立てを `build` の側で払っていた）——
    /// cache-miss の分岐の `LoadOrScanStats::cache_save` と同じ区間である。**保存先が引けない
    /// 分岐ではツリーを建てるだけの時間になる**が、その分岐は `rebuild_and_save` の外から
    /// 観測できない（分岐の正本は `save_cache_sorted`）。`Option` にしないのはそのためである
    /// ——`None` を作れる呼び出し点がここに無い。
    pub save: Duration,
    /// 登録したエントリの件数（PATH のマージ前）。
    pub scanned: usize,
    /// `read_dir` に成功したディレクトリの数（[`scan_all`]）。
    pub dirs: usize,
    /// `index.bin` へ書けたか。**これだけは時計でも数でもない**——engine の ledger が
    /// `index.bin` を走査しない再構築に使ってよいか（`cache_in_sync`）を決めるのに読む（#1456）。
    pub saved: bool,
}

/// キャッシュ読み込み結果。
struct LoadCacheResult {
    /// 索引の材料。**現行版（v11）は列ファイルを解析した索引、v10 はツリーと派生列をディスクから
    /// 直接読み、それより前の版は `target_path` から建て直す。**
    ///
    /// v11 は版によらず [`IndexMaterial::prepared`] を返す。**旧版の構築子は `upgrade`
    /// （[`LegacyUpgrade`]）で分かれる。** `Write` は現行版を書き戻し（`upgrade_legacy_cache_in`、
    /// v10 は `write_back_engine_in`）、書いた索引（`IndexMaterial::prepared`）を返す。`Skip` は
    /// ディスクの生データをそのまま使うため、マスクを持つ旧版（v3〜v6・v10）は
    /// [`IndexMaterial::from_untrusted`]（列長を検証する）、マスクを持たない v2 だけ `from_tree` を通る。
    material: IndexMaterial,
    /// `index.bin` をバイト列として読み終えるまでの時間（`LoadOrScanStats::cache_read` へ運ぶ）。
    read: Duration,
    /// 旧版昇格（`upgrade_legacy_cache_in`）が走った場合の save 所要時間
    /// （`LoadOrScanStats::cache_save` へ運ぶ）。昇格が走らなかった分岐（現行版・
    /// `LegacyUpgrade::Skip`）では `None`。
    ///
    /// **`Some` を作れるのは [`upgrade_legacy_cache_in`] の内側だけである。** ゆえに
    /// variant が「昇格 save を通ったか」そのものであり、**時間の値は判定に使わない**
    /// ——`Some(Duration::ZERO)` は「通ったが測れる時間を要さなかった」を表す正当な値である。
    /// 壁時計のミリ秒を「通った」の代理に使っていた頃は、1 件の治具で区間が時計の量子化に載り、
    /// 検知器が確率的に落ちた（#1054 / #1063 実測）。判定を variant へ移したので、
    /// 代理は残っていない。**#1178 で `u128` のミリ秒から [`Duration`] へ替えたが、
    /// この規約は分解能の話ではない**——値が判定を負わないことが要点であり、ns へ上げても
    /// 「`Some` かどうか」を見る読み方は変わらない。
    ///
    /// **`INDEX_WRITE_LOCK` の取得待ちを含む。** 昇格は読み終えてからロックを取りに行くので、
    /// 計測の始点がロックの外にある——**cache-miss 分岐の `cache_save` とは非対称で**、
    /// あちらは scan ごとロックの内側なので待ちが save の数に乗らない。**今のところ待ちは
    /// 立たない**: 製品の呼び出し元は `main` の起動段の 1 つだけで、もう一方の書き手
    /// （索引ビルドのスレッド）は `AppHandle` を要求するためその時点でまだ存在しない。
    /// 待ちが立ちうる書き手を足す日には、この値が「save が遅い」と読める形で嘘をつく。
    upgrade_save: Option<Duration>,
    /// 実際に読めた形式のバージョン。**現行版とは限らない**——フォールバック経路で読めた
    /// ときは旧版であり、`Write` のときは旧版の分岐（`upgrade_legacy_cache_in`）がその場で
    /// 現行版へ書き戻す（[`LegacyUpgrade`] の doc）。
    ///
    /// **読み手はテストだけである**（`allow(dead_code)` はそのためである）。かつては背景
    /// 再スキャンの昇格判定の入力だったが、昇格がロードの旧版の分岐へ移り、判定は分岐そのものに
    /// なった。**残すのは、フォールバックのチェーンのどの分岐で読めたのかを外から見る手段がこれ
    /// しか無いからである**——材料だけを見ても v5 の分岐で読めたのか v6 の分岐で読めたのかは
    /// 区別できず、チェーンの分岐選択の退行は静かに通る。
    #[allow(dead_code)]
    version: u32,
}

/// 旧版を読んだとき、その場で現行版へ書き戻すか。**migemo が有効なのに kana の節を持たない現行版
/// （v11）を読んだときの kana の書き戻しも同じ扱いである**（#1563 の裁定）。
///
/// **`Skip` が要るのは、製品の起動経路以外にも `load_cache_in` を通る入口があるからである。**
/// `load_cached_entries` は corpus テストの入口（`search/tests/common.rs`）であり、
/// 開発者の実 `%APPDATA%\Snotra\index.bin` を読む。ここで書き戻すと、テストを走らせる
/// だけで実データを書き換える（#1013 と同型）。もう 1 つは、起動の後に走る走査しない再構築
/// （[`load_cached_material`]・#1456）である。起動の後に `index.bin` を書くのを走査だけに保つため、
/// 旧版を読んでも書き戻さない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LegacyUpgrade {
    Write,
    Skip,
}

/// 旧版を読んだ分岐の共通処理: **走査結果を既に手に持っているので、その場で現行版へ書き戻す。**
///
/// **返す材料は書き戻しの副産物である**（`save_cache_sorted_in` が返すツリーとマスクをそのまま
/// 使う）。旧版が持っていたマスクは捨てて derive し直すが、これは**昇格する起動でだけ払う
/// 一回性の代価**であり、以後は現行版の分岐に入る。
///
/// **保存に失敗してもロードは成功させる。** 昇格は最適化であって、失敗が索引の可用性を
/// 落としてはならない——落とすと、書けない環境（読み取り専用・ディスク満杯）で
/// 旧版ユーザーだけが索引を失う。
///
/// **`from_untrusted` を通さない。** `save_cache_sorted_in` → `derive_columns` がこの場で
/// 導出した組から索引を組み、書いた索引（`IndexMaterial::prepared`）を返す。ディスクから読んだ
/// 検証すべき組ではない（`IndexMaterial` の型 doc）。列長は `derive_columns` が 1 周で 4 本を
/// 埋める構成上の保証であり、`Option` で失敗を返す理由が無い。
///
/// **`built_at` は旧版が示していた値を持ち越す**（[`BuiltAt::Carried`]）。ここは走査しない
/// 書き手なので、現在時刻を打つと「最後に走査した時刻」の意味が壊れる（理由の正本は
/// [`BuiltAt`] の doc）。検知器は `upgrade_carries_the_built_at_it_read`。
fn upgrade_legacy_cache_in(
    dir: &Path,
    mut entries: Vec<AppEntry>,
    config_hash: u64,
    read: Duration,
    version: u32,
    built_at: u64,
    migemo_enabled: bool,
) -> LoadCacheResult {
    // **他の全呼び出し元と同じく、保存の直前に整列する。** `save_cache_sorted_in` は
    // 名前どおり整列済みの入力を前提とする——ここだけ怠ると、旧版ファイルが現在の
    // canon と違う順序で書かれていた場合に親の解決が当てにならなくなり（規約と帰結は
    // `sort_entries_canonical` の doc）、平たいツリーと `sorted_by_path=false` が現行版へ
    // そのまま焼き込まれる。
    sort_entries_canonical(&mut entries);
    // **`index.bin` を書く経路はすべて書き込みロックを経由する契約である。**
    //
    // **ここで測る save_ms はロック取得の待ちを含む**（`Instant::now()` が
    // `with_index_write_lock` より前にある）。**cache-miss 分岐の `cache_save` とは
    // 非対称である**——あちらは scan + sort + save をまとめて包むロックの内側で計測を
    // 始めるので、待ちは `scan` より前に落ちて save の数には乗らない。直前の
    // `sort_entries_canonical` を含めない点だけが両者で揃っている。
    //
    // この区間全体は呼び出し元の `cache_load_started` の計測区間の内側で起きるため、
    // `LoadOrScanStats::cache_save` へ運んだ値は `cache_load` の**内数**になる
    // （フェーズの和には足さない——doc を参照）。
    let save_started = Instant::now();
    let (material, _) = with_index_write_lock(|| {
        save_cache_sorted_in(
            dir,
            entries,
            config_hash,
            BuiltAt::Carried(built_at),
            migemo_enabled,
        )
    });
    // **`Some` を作るのは昇格の書き手だけである**（ここと、ツリーを直に読む版・kana の書き戻しの
    // [`write_back_engine_in`]）。昇格 save を通ったことは、時間の値ではなくこの variant が表す。
    let upgrade_save = Some(save_started.elapsed());
    LoadCacheResult {
        material,
        read,
        upgrade_save,
        // **`version` は「読めた」版のままにする。** 呼び出し側はこれで「旧版だった」を
        // 知る。書き戻した後の版を入れると、その事実が消える。
        version,
    }
}

/// 読んだ索引を列ファイルとして書き戻す（ツリーを直に読む版 v10 の昇格と、kana を持たない列ファイルへの
/// kana の補完・#1563）。**`LegacyUpgrade::Write` の分岐からだけ呼ぶ。**
///
/// ロックの取り方・`built_at` の持ち越し・`upgrade_save` の意味は [`upgrade_legacy_cache_in`] と同じ。
/// 読んだ列ファイルをマップしたまま置き換える（自プロセスの書き手は tmp → rename で置き換えるので、
/// 古いマップは古い中身を読み続ける・`crate::font_file::map_shared` の `SAFETY`）。
fn write_back_engine_in(
    dir: &Path,
    engine: &SearchEngine,
    config_hash: u64,
    read: Duration,
    version: u32,
    built_at: u64,
) -> LoadCacheResult {
    let save_started = Instant::now();
    let (material, _) = with_index_write_lock(|| {
        save_columns_in(dir, engine, config_hash, BuiltAt::Carried(built_at))
    });
    LoadCacheResult {
        material,
        read,
        upgrade_save: Some(save_started.elapsed()),
        // 「読めた」版のままにする（[`upgrade_legacy_cache_in`] と同じ）。
        version,
    }
}

/// 旧版の分岐が読み終えた生の材料。**判定（`LegacyUpgrade`）はまだ載っていない。**
///
/// `masks` は v2 だけ `None`（マスクを持たない版）。それ以外の旧版は必ず `Some`。
struct LegacyRead {
    entries: Vec<AppEntry>,
    masks: Option<CachedMasks>,
    version: u32,
    /// 旧版が示していた最終構築時刻。**昇格はこれを持ち越す**（理由は [`BuiltAt`] の doc）。
    built_at: u64,
}

/// 旧版の分岐の出口を一本化する。**`match upgrade` を書くのはここ 1 か所だけである。**
///
/// 旧版の分岐を 1 本足すときは、その版のバイト列を [`LegacyRead`] へ組み立ててここへ渡すだけでよい
/// ——`Write`/`Skip` の 2 分岐を分岐ごとに書き起こす義務は生まれない（判定の写しを作らない）。
fn finish_legacy_read(
    dir: &Path,
    config_hash: u64,
    // **`read_took` である**——同じ引数列に `read: LegacyRead`（読めた材料）が居るので、
    // フィールド名 `read` をそのまま使えない（#1178）。
    read_took: Duration,
    upgrade: LegacyUpgrade,
    migemo_enabled: bool,
    read: LegacyRead,
) -> Option<LoadCacheResult> {
    match upgrade {
        LegacyUpgrade::Write => Some(upgrade_legacy_cache_in(
            dir,
            read.entries,
            config_hash,
            read_took,
            read.version,
            read.built_at,
            migemo_enabled,
        )),
        LegacyUpgrade::Skip => {
            let tree = IndexTree::build(read.entries);
            let material = match read.masks {
                Some(masks) => IndexMaterial::from_untrusted(tree, masks)?,
                // マスクを持たない版（v2）ゆえ検証する列が無い（ツリーの整合は `IndexTree::build` が持つ）。
                None => IndexMaterial::from_tree(tree),
            };
            Some(LoadCacheResult {
                material,
                read: read_took,
                // **`Skip` は書き戻さないので save は起きない。**
                upgrade_save: None,
                version: read.version,
            })
        }
    }
}

/// `dir` の `index.bin` を、版のフォールバックチェーンで読む（`dir` 注入は issue #429）。
///
/// **`INDEX_WRITE_LOCK` を保持したまま呼んではならない。** `LegacyUpgrade::Write` で旧版を
/// 読むと、この関数は [`upgrade_legacy_cache_in`] 経由で同じロックを取りに行く——
/// `std::sync::Mutex` は再入できないので、その場で自己デッドロックする（**索引ロードが
/// 永久に返らない**形なので、テストが落ちるのではなくハングする）。
///
/// **ロードは「読むだけ」に見えるが、旧版の分岐は書き手である**——`load_cache_in` を「読み取り
/// なのでロックの内側でも安全」と読んだ瞬間にこの罠へ落ちる。実際の呼び出し順は
/// [`load_or_scan_with_stats_in`] が正本で、そこはロックの**外**でこれを呼び、cache-miss と
/// 判ってから初めてロックを取る。
fn load_cache_in(dir: &Path, config_hash: u64, upgrade: LegacyUpgrade) -> Option<LoadCacheResult> {
    load_cache_in_with(dir, config_hash, upgrade, false)
}

/// [`load_cache_in`] に migemo の設定を渡す形。`migemo_enabled` が効くのは書き戻し（昇格と kana の補完）
/// だけである——kana を持たない列ファイルを `Write` で読んだら kana を足して書き戻し、旧版の昇格は
/// kana を入れて書く。**索引の kana を migemo に合わせるのは組み立て（`SearchEngine::from_material`）
/// の側である**（`Skip` で読んだ材料も同じ形で組み上がる）。
fn load_cache_in_with(
    dir: &Path,
    config_hash: u64,
    upgrade: LegacyUpgrade,
    migemo_enabled: bool,
) -> Option<LoadCacheResult> {
    let bf = cache_bin_file_in(dir);
    let read_started = Instant::now();
    // **マップは「読み」を後へ送る。** ページはここでは読まれず、下の全件検証が触ったときに読まれる。
    let backing = Arc::new(Backing::open(bf.path())?);
    let read_took = read_started.elapsed();

    // 現行版: 列ファイル（#1563）。全件を検証してからマップした列をそのまま索引にする。
    if backing.bytes().get(0..4) == Some(&INDEX_MAGIC[..])
        && peek_version(backing.bytes()) == Some(INDEX_CACHE_VERSION)
    {
        let parsed = colfile::parse(Arc::clone(&backing))?;
        if parsed.config_hash != config_hash {
            return None;
        }
        let built_at = parsed.built_at;
        let lacks_kana = parsed.columns.kana.is_none();
        let mut engine = SearchEngine::from_columns(parsed.columns);
        // **kana の書き戻しは旧版の昇格と同じ扱いである**（起動の `Write` だけ・#1563 の裁定）。
        if upgrade == LegacyUpgrade::Write && migemo_enabled && lacks_kana && engine.len() > 0 {
            engine.set_kana(true);
            return Some(write_back_engine_in(
                dir,
                &engine,
                config_hash,
                read_took,
                INDEX_CACHE_VERSION,
                built_at,
            ));
        }
        return Some(LoadCacheResult {
            material: IndexMaterial::prepared(engine),
            read: read_took,
            // **書き戻さない分岐では save は起きない。**
            upgrade_save: None,
            version: INDEX_CACHE_VERSION,
        });
    }
    let bytes = backing.bytes();

    // v10: postcard の線上表現の最後の版。ツリーの列 + ビットマスク + **共有を潰した** lower names。
    // deserialize は Cow::Owned を返すため .into_owned() は clone なしの move。
    if let Ok(cache) =
        try_deserialize_with_header::<IndexCacheV10<'static>>(bytes, INDEX_MAGIC, INDEX_V10)
    {
        if cache.config_hash != config_hash {
            return None;
        }
        // **検証を通してからツリーにする。** 5 本の列は独立に読まれるので、壊れたファイルは
        // 長さの揃わない列や範囲外の添字を与えうる（帰結は `IndexTree::from_parts` の doc）。
        // 通らなければ `None`＝全走査へ落とす——**版が読めたことは中身が健全であることを
        // 意味しない。**
        let tree = IndexTree::from_parts(
            cache.names.into_owned(),
            cache.is_folder.into_owned(),
            cache.parent.into_owned(),
            cache.aux.into_owned(),
            cache.table.into_owned(),
            cache.sorted_by_path,
        )?;
        let masks = CachedMasks {
            char_masks: cache.char_masks.into_owned(),
            file_name_char_masks: cache.file_name_char_masks.into_owned(),
            // **`Collapsed` で渡す**——記録側が潰した列である。`Raw`（未測定の全件）とは型が違い、
            // 取り違えはコンパイルを通らない（分ける理由は `CachedLower` の doc）。
            lower: Some(CachedLower::Collapsed {
                lower_names: cache.lower_names.into_owned(),
                lower_file_names: cache.lower_file_names.into_owned(),
            }),
        };
        let material = IndexMaterial::from_untrusted(tree, masks)?;
        return Some(match upgrade {
            // **ツリーを直に読む版の昇格は、読んだツリーと派生列から列ファイルを組む**——
            // `target_path` から作り直さない（#1326）。
            LegacyUpgrade::Write => {
                let Material::Tree {
                    tree,
                    masks: Some(masks),
                } = material.into_inner()
                else {
                    unreachable!("from_untrusted はマスク付きのツリーを返す")
                };
                let engine = SearchEngine::new_with_cached_masks(tree, masks, migemo_enabled);
                write_back_engine_in(
                    dir,
                    &engine,
                    config_hash,
                    read_took,
                    INDEX_V10,
                    cache.built_at,
                )
            }
            LegacyUpgrade::Skip => LoadCacheResult {
                material,
                read: read_took,
                upgrade_save: None,
                version: INDEX_V10,
            },
        });
    }

    // **v7〜v9 は読まない（cache-miss ＝ 1 回だけの全走査）。** 線上表現は現行版と同じだが、
    // `lower_names` / `lower_file_names` とマスクは、照合用の正規化が今と違う意味で書かれている
    // （v7 は名前の空白を正規化していない・#1309、v8 は Unicode の合成をしていない・#1285、
    // v9 はラテン文字を nucleo-matcher 0.3.1 の壊れた表で畳んでいる・#1395）。
    // どれも `entries` を持たないので、旧版の分岐のように手に持った走査結果から導き直して
    // 書き戻すことができない——ツリーから作り直すと「indexer.rs の索引更新の契機」が戒める
    // 複製が戻る（#1326）。
    //
    // v6 フォールバック: `target_path` を全件そのまま持つ形式。**読めるが確保が 312,691 回
    // 余分にかかる**——フルパスの `String` を作り、ツリーへ組み替えた段で即座に捨てる。
    if let Ok(cache) = try_deserialize_with_header::<IndexCacheV6>(bytes, INDEX_MAGIC, 6) {
        if cache.config_hash != config_hash {
            return None;
        }
        let masks = CachedMasks {
            char_masks: cache.char_masks,
            file_name_char_masks: cache.file_name_char_masks,
            lower: Some(CachedLower::Collapsed {
                lower_names: cache.lower_names,
                lower_file_names: cache.lower_file_names,
            }),
        };
        return finish_legacy_read(
            dir,
            config_hash,
            read_took,
            upgrade,
            migemo_enabled,
            LegacyRead {
                entries: cache.entries,
                masks: Some(masks),
                version: 6,
                built_at: cache.built_at,
            },
        );
    }

    // v5 フォールバック: 派生文字列を全件そのまま持つ形式。**読めるが確保が倍以上かかる**
    // ——625,380 個の `String` を作り、うち約 527,000 個は `assemble` が測って即座に捨てる。
    if let Ok(cache) = try_deserialize_with_header::<IndexCacheV5>(bytes, INDEX_MAGIC, 5) {
        if cache.config_hash != config_hash {
            return None;
        }
        let masks = CachedMasks {
            char_masks: cache.char_masks,
            file_name_char_masks: cache.file_name_char_masks,
            lower: Some(CachedLower::Raw {
                lower_names: cache.lower_names,
                lower_file_names: cache.lower_file_names,
            }),
        };
        return finish_legacy_read(
            dir,
            config_hash,
            read_took,
            upgrade,
            migemo_enabled,
            LegacyRead {
                entries: cache.entries,
                masks: Some(masks),
                version: 5,
                built_at: cache.built_at,
            },
        );
    }

    // v4 フォールバック: 末尾の normalized_keys を**読んで捨てる**。`Skip`（corpus テストの
    // 入口のみが通る）のときは v5 と同じ 4 本を復元し、どれも v4 に揃っているため
    // **Wave 1 はスキップされたまま**（v4 ユーザーの初回起動は遅くならない）。
    //
    // **`Write` のときは `finish_legacy_read` がその場で現行版へ書き戻す。** かつては
    // 「次回の save」に賭けていたが、当時 save が来る契機は索引の中身が変わったときだけで
    // あり、変わらない限りその「次回」は来なかった——実運用点で v4 が残り続け、毎起動
    // 35.98 MiB を読んで捨てていた（2026-08-07 実測）。
    if let Ok(cache) = try_deserialize_with_header::<IndexCacheV4>(bytes, INDEX_MAGIC, 4) {
        if cache.config_hash != config_hash {
            return None;
        }
        let masks = CachedMasks {
            char_masks: cache.char_masks,
            file_name_char_masks: cache.file_name_char_masks,
            lower: Some(CachedLower::Raw {
                lower_names: cache.lower_names,
                lower_file_names: cache.lower_file_names,
            }),
        };
        return finish_legacy_read(
            dir,
            config_hash,
            read_took,
            upgrade,
            migemo_enabled,
            LegacyRead {
                entries: cache.entries,
                masks: Some(masks),
                version: 4,
                built_at: cache.built_at,
            },
        );
    }

    // v3 フォールバック: ビットマスクのみ。`Skip` のときは lower names を持たないため
    // Wave 1 が実行される。**`Write` のときは `finish_legacy_read` 経由で derive し直すため、
    // v3 ユーザーも Wave 1 がスキップされるようになる**（昇格する起動 1 回ぶんの代価は
    // `upgrade_legacy_cache_in` の doc を参照）。
    if let Ok(cache) = try_deserialize_with_header::<IndexCacheV3>(bytes, INDEX_MAGIC, 3) {
        if cache.config_hash != config_hash {
            return None;
        }
        let masks = CachedMasks {
            char_masks: cache.char_masks,
            file_name_char_masks: cache.file_name_char_masks,
            lower: None,
        };
        return finish_legacy_read(
            dir,
            config_hash,
            read_took,
            upgrade,
            migemo_enabled,
            LegacyRead {
                entries: cache.entries,
                masks: Some(masks),
                version: 3,
                built_at: cache.built_at,
            },
        );
    }

    // v2 フォールバック (マスクなし)。`masks: None` を渡すと `finish_legacy_read` の `Skip` 分岐が
    // `from_tree` へ落とす（検証する列が無いため）。
    if let Ok(cache) = try_deserialize_with_header::<IndexCacheV2>(bytes, INDEX_MAGIC, 2) {
        if cache.config_hash != config_hash {
            return None;
        }
        return finish_legacy_read(
            dir,
            config_hash,
            read_took,
            upgrade,
            migemo_enabled,
            LegacyRead {
                entries: cache.entries,
                masks: None,
                version: 2,
                built_at: cache.built_at,
            },
        );
    }

    None
}

/// `index.bin` の scan + save 区間を直列化する書き込みロック。
/// 書き手（`rebuild_and_save` / `load_or_scan_with_stats` の cache-miss save（計測ハーネスだけが
/// 通る）/ ロードの旧版の分岐の昇格 / ロードの kana の書き戻し・#1563）が共有する。
/// `save_cache_sorted` 自体はロックを取らない（呼び出し側が保持する契約）。
///
/// **形式昇格と kana の書き戻しは、読みがロックの外にある**（どちらも `LegacyUpgrade::Write` の
/// 分岐で、[`write_back_engine_in`] か [`upgrade_legacy_cache_in`] を通る）。内容を決めてから
/// 保存するまでの間に別の書き手が新しい索引を書き終えると、昇格がそれを古い内容で上書きしうる。**このウィンドウが今日開かない
/// のは機構ではなく順序による**——製品でこの経路を通る呼び出し元は `main` の起動段の 1 つだけで、
/// もう一方の書き手（索引ビルドのスレッド）は `AppHandle` を要求するためその時点でまだ存在しない。
/// 索引ビルドのスレッドも `index.bin` を読む（走査しない再構築の [`load_cached_material`]）が、
/// `LegacyUpgrade::Skip` で読むのでこの経路を通らない。
/// **ロード後に走りうる書き手をこの経路へ足す日には、ウィンドウが戻る。** 他の 2 つの書き手は
/// 走査から保存までを 1 回のロック取得で覆うので、構造的に開かない。
///
/// **プロセスをまたぐ同時起動は守らない**——このロックはプロセス大域の `static` である。
static INDEX_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 書き込みロックをブロッキングで取得し、クロージャを実行して結果を返す。
fn with_index_write_lock<R>(f: impl FnOnce() -> R) -> R {
    // Mutex<()> は保持する状態を持たないため、poison しても into_inner で回復して継続する。
    // （`.unwrap()` だと一度の panic 以降、全 index 書き込みが永久に panic する）
    let _guard = INDEX_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}
