# plan.md レビュー（gate 迂回・観点 1 並行性 / 観点 2 文書の整合）

対象: workspace/plan.md（#1612）。案そのものの是非は争点にしない。

## 要対処

### R1. worker ループの旗の扱いを、計画のテストが 1 つも検出しない（観点 1）
- 計画のテストは「`pace` が迂回なら deadline を返す」「`wake_bypassing_gate` が `bypass_gate: true` を送る」だけ（plan.md「テスト方針」）。変異注入も「`pace` の迂回の分岐を消す」だけ。
- 計画の不変条件のうち、`pace`（repaint.rs:118 の純粋関数）の外にあるのは次の 4 つ。どれも `RepaintScheduler::new` の spawn クロージャ（repaint.rs:150-218）の中の局所変数と分岐で、`EventLoopProxy` を要るのでユニットテストから触れない。
  1. 旗を dispatch で落とす（`pending.take()` と同時。repaint.rs:191 の位置）。落とさない変異では、旗が立ちっぱなしになり、以後のすべての要求が gate を迂回する。#737 の上限が黙って消える。`pace` のテストは緑のまま。
  2. 畳むときに旗を OR する（repaint.rs:183-188 の `pending` の更新）。上書きにする変異でも `pace` のテストは緑。計画が「未確定」で確定した理由（drive の毎フレームの gated な `wake_results` が迂回を打ち消す）が、そのまま回帰する。
  3. 迂回の dispatch でも `next_allowed` を進める（repaint.rs:212）。迂回のときだけ進めない変異でも緑。
  4. 待ち先の計算に旗を渡す（repaint.rs:166）。`pace` を呼ぶときに旗を渡し忘れる変異（常に `false`）でも `pace` 単体のテストは緑。これは受け入れ条件 1 そのものが壊れる経路で、実測でしか分からない。
- 検出できるのは 60 Hz の実測（`SNOTRA_EGUI_WAKE_SEND` の間隔）だけだが、その実測にも穴がある（R2）。
- 提案: worker の状態遷移を、proxy を持たない純粋な状態機械へ切り出す。例として `Slot { pending: Option<Instant>, bypass: bool, next_allowed: Instant }` に、`on_request(deadline, bypass)`・`wait_target()`・`on_dispatch(now, interval)` を持たせる。`.claude/rules/rust.md` の「純粋な導出を切り出す」の型である。テストは次の 4 本。(a) 迂回の要求のあと gated の要求が来ても旗が残る（OR）。(b) `on_dispatch` で旗と pending が両方落ちる。そのあとの gated の要求の `wait_target` は gate を守る。(c) 迂回の dispatch のあと `next_allowed` が進んでいる。(d) gated だけのときは今の `pace` と同じ。変異注入は上の 1〜4 を各 1 つずつ当てる。`pace` の分岐を消す変異だけでは足りない。

### R2. 「gate の上限が保たれていることを WAKE_SEND の間隔で確かめる」手順が、いまのトレースでは実行できない（観点 1）
- plan.md「テスト方針」は、下限間隔より短い `WAKE_SEND` の間隔を数え、「それが迂回の dispatch に限られる」ことで確かめるとしている。ところが `WAKE_SEND` の出力は `SNOTRA_EGUI_WAKE_SEND window_id=...` だけで（repaint.rs:199-201）、その dispatch が迂回かどうかを示す情報が無い。
- 計画は repaint.rs の変更に、トレース行へ旗を足す項目を挙げていない。このままだと「迂回の dispatch に限られる」は、短い間隔と、同じ時刻の `wake_main_bypassing_gate` の呼び出しとの外部照合になる。照合に使える呼び出し側のトレースも計画に無い。
- 対処: (a) `trace_line!` に `bypass=true/false` を足す（既存の trace ハッチの行形式なので、`WAKE_SEND` を読むスクリプトを `git grep` で数える。今回の grep では PERFORMANCE.md と repaint.rs だけが名指しし、scripts/ は 0 件だった）。(b) 追加するなら、計画の「撤去までを新設の時点で決める」（AGENTS.md の条件別チェック）に当たるかを決める。恒久の診断行として残すなら、`snotra-egui-runtime/CLAUDE.md` や PERFORMANCE.md の `SNOTRA_EGUI_WAKE_TRACE` の説明（PERFORMANCE.md:4669）も直す対象になる。

### R3. 計画が挙げていない、偽になる散文（観点 2）
`git grep` で 下限間隔・フレーム上限・契約②・gate・wake_main・wake_results・min_interval・RequestRedraw・頭打ち・リフレッシュレートを数えた結果、計画の「変更するファイル」と「直さない」の両方に無い偽化を次のとおり見つけた。

1. **repaint.rs の worker ループ内コメント**。計画は `//!` と `pace` の doc とテストだけを挙げている。
   - repaint.rs:159-162「待ち先は pace(deadline, gate)…**Timeout 到達 = gate 通過**」。迂回があると、Timeout は「gate 通過」でも「迂回の要求の満期」でもありうるので偽になる。
   - repaint.rs:211「契約②: **次の dispatch は min_interval 以上あける**（gate 更新）」。迂回の dispatch は直前の dispatch から min_interval 未満でも起きるので偽になる。
   - repaint.rs:152「前回 dispatch + min_interval（契約②の gate）」は真のまま。
2. **window_coordinator.rs:656-659 の `wake_results` の doc**。「呼び出しは main の update() 内 2 箇所: snapshot 差分検知時…と `drive_results_window`」とある。差分検知の箇所が `wake_results_bypassing_gate` に替わるので、「`wake_results` の呼び出しは 2 箇所」は偽になる。同 doc の「`wake_main` を使う」はクリック逆流の話で真のまま。
3. **search_worker.rs:5 の `//!`**「起床は `wake_main` を使う」。計画は同ファイルの呼び出し点だけを直す。`wake_main_bypassing_gate` へ替えると偽になる。
4. **snotra-egui-runtime/CLAUDE.md:27**。計画は「配送の規律」の保証の行（25 行目）を狭めるとしているが、27 行目の「下限間隔はフレーム上限で、ウィンドウが載っているモニターのリフレッシュレートである」も偽になる。迂回の dispatch があるので、フレーム数は「リフレッシュレートの上限＋迂回の数」までありうる。計画の「直す」リストには、この一文が入っていない。architecture.md:73 の「下限間隔＝フレーム上限」だけが「例外を添える」になっている。
5. **PERFORMANCE.md:4676（#737 の「操作中の上限」の項、常時ロードの基準値の行）**。「`RequestRedraw` の配送は…リフレッシュレートで頭打ちになる」「ポインタ移動中の p50 がリフレッシュレートの逆数を大きく下回ったら回帰を疑う」という現在形の主張と回帰の判定基準である。ポインタ移動中は迂回しない（受け入れ条件 2）ので、判定基準は真のままだが、前半の主張は偽になる。計画が更新する PERFORMANCE.md の節は #1612 と #1599 だけで、この行は入っていない。
6. **monitor.rs:1 の `//!`**。「契約②『配送には下限間隔がある』の供給側」と、契約②の文言を鉤括弧で引用している。計画が契約②の文言を狭めるなら、引用が原文と食い違う。計画は「契約②の名を引くだけ」で直さないとしたが、鉤括弧の引用は名だけではなく文言の引用である。直すか、鉤括弧を外す。
7. **docs/architecture.md:205・226 以外の「wake_main」の言及**。architecture.md:233 のクリック逆流は計画のとおり直さない。ほかに architecture.md を `wake_` で grep しても 205・226・233 の 3 行だけだった（計画の記述と一致）。

## 軽微

- **M1. 旗と gated の畳みの順序は決定的ではない（観点 1）**。view.rs:1340 の publish の迂回の wake の直後に、drive の無条件の `wake_results`（window_coordinator.rs:1489）が同じ main フレームの中で続く。worker が先に迂回の要求を受けて dispatch すると（旗と pending を同時に落とし、gate を進める）、後着の drive の gated な要求は新しい pending になり、gate まで最大 1 フレーム待ってから results の余分なフレームを 1 枚出す。計画の「未確定」の OR の根拠は、drive の要求が dispatch の前に届く順序のときだけ効く。逆順では迂回は打ち消されないが、フレームが 1 枚増える。これは正しさの破れではなく F3（フレーム増）の一部だが、計画は「畳まれる」順序だけを書いている。M2 の測定で、1 打鍵あたりの results のフレーム数を数える項目（計画にある）が拾える。受け入れの記述に「順序は非決定」と一言足すとよい。
- **M2. 「迂回の要求が届いても worker が起きない」経路は、計画の記述からは生じない（観点 1・確認済み）**。`pending` が `None` なら `recv()`（repaint.rs:174）で、`Some` なら `recv_timeout`（repaint.rs:168）で待っており、どちらも送信で起きる。起きたあと `Request` を処理してループ先頭へ戻り、`target` を旗つきで再計算するので、gate 待ちの `recv_timeout` は迂回の要求で必ず再評価される。迂回の要求の deadline は `Instant::now()` なので、`pending` の最小化（repaint.rs:183-188）のあとの `target` は過去か現在になる。迂回の dispatch の遅れは起きない。ただし `wake_bypassing_gate` が `delay > 0` を取るようになると、旗つきの将来の deadline が成り立つ。いまは `Duration::ZERO` 固定にしてあることを doc に書くとよい。
- **M3. Stop・切断の経路は不変（観点 1・確認済み）**。`Stop` は repaint.rs:181 で `break`、`Disconnected` は :171 で `break` する。旗の追加は `Request` の分岐だけを触る。`WindowWaker::stop()`（:58）が送る `SchedulerMessage::Stop` の形も変わらない。旗が落ちずに残る経路も、計画の記述には無い。dispatch の分岐（:190-216）に入る前に `pending` が `None` で `continue` するのは到達しない経路で、そこでも旗は `pending` と同じ変数に持たせれば落ちる。旗を別変数で持つ実装にすると、`let Some(_) = pending.take() else { continue }`（:191）の `continue` 側で落とし忘れる形が書ける。`Option<(Instant, bool)>` のように `pending` と同じ値に持たせるのが安全である（R1 の切り出しなら構造的に防げる）。
- **M4. hidden・活性化前（観点 1・確認済み）**。活性化前の `wake_bypassing_gate` はチャネルに queue され（既存の `wake_before_activation_is_queued` と同じ性質）、活性化後に処理される。計画は `wake_before_activation_is_queued` と同型のテストを求めていないが、`Request` の形が変わるので、既存テスト（repaint.rs:328-334 の `Request { .. }` パターン）は通る。
- **M5. 迂回の dispatch が増やす gated 要求の遅れ（観点 1）**。迂回の dispatch が gate を進めるので、直後の打鍵のフレーム（`scheduler.request(ZERO)` を撃つ入力起因のフレーム。PERFORMANCE.md:4531）が、最大 1 刻み待たされる。打鍵の間隔が 300 ms なら問題にならないが、速い連打では「検索が速く終わるほど、次の打鍵のフレームが遅れる」向きの代償である。計画は「上限を保つ側を選ぶ」と書き、この向きも承知している（PERFORMANCE.md:4487 の「測っていないもの」にも既出）。#1612 の節にこの代償を測らなかったと書く行があるとよい。
- **M6. 計画の用語（plan.md「新しく導入する用語」）**。gate は repaint.rs の既存の語だが、`snotra-egui-runtime/CLAUDE.md` と architecture.md では「gate」を使っていない（grep の結果、CLAUDE.md は 0 件、architecture.md も 0 件）。迂回の説明を CLAUDE.md へ書くときは、「gate」を repaint.rs の語として定義するか、「配送の下限間隔」と言い換えるかを選ぶ。
- **M7. repaint.rs の `//!` 2-3 行目**「gate は要求 deadline を**早めも取りこぼしもしない**」は、迂回があっても gated の要求については真のままだが、迂回の要求は gate を無視して dispatch されるので、「gate」の主語を gated の要求に限る言い方に直すのが安全。計画の `//!` の修正に含まれるはず（確認はできない）。

## 未検証

- ⚠️ **U1. 実際のテストの書き方**。R1 の純粋な状態機械の切り出しは、計画の「変更するファイル」にも作業項目にも無い。切り出しの形（`pace` に旗を足すだけか、状態機械か）は実装者の判断になっている。計画が採る形を決めないと、変異注入の「`pace` の迂回の分岐を消す」だけで完了と読まれる。
- ⚠️ **U2. 旗を落とさない変異を、実測で確かめられるか**。旗が残ると、以後のすべての要求が迂回になる。ただし ポインタ移動のような gated の洪水は計画の実測（打鍵の孤立したクエリ）には含まれない。M1/M2 の 10 巡の測定では、旗の残りは「打鍵のフレームが gate の外で走る」として現れるはずだが、`WAKE_SEND` の間隔の分布で下限間隔未満が増えることを、旗つきのトレース（R2）なしに見分けられるかは確かめていない。
- ⚠️ **U3. results の dispatch 後の drive の wake が、旗を持つ新しい pending を作るか**。drive の要求は gated なので旗を持たない。M1 の順序で、迂回の dispatch のあとに作る pending には旗が無い、という理解でよいが、実装でこれが保たれることはコードがまだ無いので見ていない。
- ⚠️ **U4. SPEC.md**。`SPEC.md` を `下限間隔|フレーム上限|gate|RepaintScheduler|リフレッシュレート` で grep して 0 件だったことは確かめた（この review の grep では SPEC.md は無関係の「下限」「頭打ち」のみ）。ただし「検索結果が見えるまでの時間」を定める SPEC の節（応答性の記述）があるかは、この review では grep していない（観点の範囲外とした）。
- ⚠️ **U5. docs/superpowers/ の削除済み設計書**。契約②の原文は読めない（`snotra-egui-runtime/CLAUDE.md:25` が aa370a74 を指す）。契約②の元の文言が「配送には下限間隔がある」であること（monitor.rs:1 の引用）を、原文では確かめていない。
- ⚠️ **U6. scripts/smoke-egui.ps1:569 と scripts/manual-smoke.ps1:112**。計画は「gate の内側に残す wake を指す」と判断した。manual-smoke.ps1:112 の「drive 末尾の無条件 wake_results」は gated のままなので真。smoke-egui.ps1:569 は `config-applied / indexing-* / updater 完了の wake_main` で、これも gated のまま。この判断は grep の行と一致するが、smoke の「repaint 要求は飛ぶ」の前後の判定が、迂回の追加でトレース行の数を変えるか（検索の完了の wake が 1 フレーム早くなる）は、スクリプト全体を読んでいない。
