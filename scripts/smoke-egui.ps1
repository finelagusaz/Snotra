# 位置引数を拒む（#1296）。理由と検査は `lib/SnotraSmoke.Tests.ps1` の PositionalBinding の Describe
[CmdletBinding(PositionalBinding = $false)]
param(
  # 空なら debug 本体を導く（#1179・#1292）。**理由の正本は `Resolve-SnotraCargoExecutable` の doc**。
  [string]$ExePath = '',
  [int]$StartupWaitMs = 4000,
  [int]$ObserveTimeoutMs = 8000,
  # hotkey の仮想キーコード列（カンマ区切り・押下順・解放は逆順）。
  # **通常は指定不要**——既定では起動時の `hotkey:registered` trace から、アプリが実際に
  # 登録した VK 列を読む（対応表の SSOT は src-tauri/src/platform/hotkey.rs の PreparedHotkey）。
  # 明示指定したときだけ trace より優先される（trace が出ない旧バイナリの検証など）。
  # pwsh -File / npm 経由で配列引数が壊れないよう文字列で受けて内部で分割する。
  [string]$HotkeyVks = "18,123"
  ,
  # results ウィンドウの検証に使う検索クエリ（1 文字想定）。既定 "z" は seed が置くダミー
  # zsnotrasmoke.exe に一致する（#804: 検証用プロファイルを**常に** seed するので、
  # 既定が空振りすることはない）。
  # **空文字を明示的に渡すと下の guard でアプリを起こさずに落ちる**——これが
  # フォールトインジェクションの注入口である（docs/build-commands.md）。
  [string]$ResultsQuery = "z"
  ,
  # 失敗して trace が 0 行だったときだけ、追加でこの時間まで「最初の 1 行」を待つ（#693）。
  # **観測時間を延ばす前に遅延を測るため**の予算であって、合否には影響しない（失敗は失敗のまま）。
  # 0 を渡すと事後観測を行わない。
  [int]$PostMortemWaitMs = 30000
  ,
  # `hotkey:registered`（起動後**最初**の観測）専用の予算（#693）。ここだけ cold start を含む。
  # 予算が吸収する遅れと、壁時計から起動レイテンシを推定してはならない理由は、`docs/build-commands.md`
  # 「スモーク運用メモ」の「`hotkey:registered` だけは別の予算を持つ」と「壁時計から起動レイテンシを
  # 推定してはならない」の項にある。
  # 以降の観測（show/hide/results）はアプリのウォームアップ後ゆえ `ObserveTimeoutMs` のまま。
  # 広げた分の盲目化は、成功時のレイテンシ表示（下）が補う。
  [int]$StartupObserveTimeoutMs = 25000
)

# egui 経路の自動回帰 smoke（#532）。
#
# 構成（検査の一覧と順序の正本は、各ブロックの `# --- … ---` の見出し行である）:
# - シナリオ 1（既定のプロファイル）: 1 つのプロセスへ検査を順に当てる。各検査は、それより前の
#   検査が残した状態を入力にする——`$failures` が 0 件のときだけ次へ進むゲート、`$vks` /
#   `$resultsChecked` / `$pathTyped`、入力欄の中身、ウィンドウの可視性。
# - シナリオ 2（toast あり）: 起動時に読む env が要るので、別のプロセスで起動する。不合格は
#   同じ `$failures` へ積み、後段がまとめて集計する。
# - 順序の制約（理由は各ブロックのコメントが持つ）: seed の健全性の検査は show の観測の後・results の
#   検査より前。押しっぱなしの Z 以降の検査は、hide 後の trace 不変条件の判定より後。シナリオ 2 は
#   シナリオ 1 のプロセスの終了を待ってから起動する。
# - 段取り（起動・注入・trace の待ち）は `lib/SnotraSmoke.psm1` と、このスクリプト内の関数が持つ。
# - 検証用プロファイル（#804）: SNOTRA_CONFIG_DIR で target/smoke-egui/profile を指し、そこへ
#   最小の有効 TOML を**常に** seed する。**実ユーザーの %APPDATA%\Snotra は読みも書きもしない**
#   ——退避も復元も持たないことが、異常終了しても実 config が壊れない構造的な保証である。
#   seed は results 検証用の索引対象を 1 件だけ含む（-ResultsQuery 既定 "z" の導出元）。
#   seed を起動より前に置くことで first-run 経路（snotra-settings --first-run の spawn が
#   フォーカスを奪う）も踏まない——下の 3 判定（seed 健全性 / first-run 不発 / env 到達性）で
#   それぞれを肯定的に検査する。
# - egui が唯一の UI 経路である（env による経路選択は無い・#532）。

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
Import-Module (Join-Path $PSScriptRoot 'lib/SnotraSmoke.psm1') -Force
# H1（hide 後に results が取り残されない）の判定はここに書かない——`manual-smoke.ps1` と
# **同じ導出**を共有する（#757）。
Import-Module (Join-Path $PSScriptRoot 'lib/SnotraTraceInvariants.psm1') -Force

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $ExePath) {
  $ExePath = Resolve-SnotraCargoExecutable -RepositoryRoot $repoRoot -Profile debug
}
if (-not (Test-Path -LiteralPath $ExePath)) {
  throw "Executable not found: $ExePath（先に cargo build -p snotra）"
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path   # 出力へ載せる形（理由は resolver の doc）
Write-Host "本体: $ExePath"

# === シナリオ 1: 既定のプロファイル ===

# 検証用プロファイル（#804）。**target/ の下に置く**（`visual-check-colors.ps1` の `$profileDir` のコメントと同じ理由
# ——cargo clean が掃くので新しい後始末機構を足さない。CARGO_TARGET_DIR を設定している環境では
# cargo の掃除対象から外れるが、それは受容する残余である）。
# パスの計算に副作用は無いので guard より前に置いてよい（下の throw が指し先を示せる）。
$profileDir = Join-Path $PSScriptRoot '..\target\smoke-egui\profile'

# results の検証が skip されるなら、ここで落とす（results の検証は**無条件の要求**である・#804）。
#
# **skip へ至る経路のうち沈黙するのはこの 1 本だけである**——他は必ず exit≠0 で鳴る:
# 実行ファイル不在 / `hotkey:registered` 未観測 / `egui_show:done` 未観測 / `egui_results:show`
# 未観測 / `ResultsQuery` が A-Z 単字でない（`Get-LetterVk` が throw）。ゆえにこの 1 箇所で
# 黙って失敗する経路を塞げる。**アプリ起動前に判定が確定している**ので、この guard はプロセスを
# 起こさずに落ちる（フォールトインジェクションが実機を触らずに済む）。
#
# **results の検証を opt-in や既定 skip にしない。** 検証用プロファイルを常に seed する以上、索引は
# ローカルでも常に制御下にあり、「ローカルでは索引を制御できない」は skip の理由にならない（ローカルでも
# 赤くなる・#804）。
if ([string]::IsNullOrEmpty($ResultsQuery)) {
  throw @"
results window coverage would be SKIPPED: -ResultsQuery が空である。
  profile: $profileDir
検証用プロファイルは常に seed されるので、既定（"z"）のままなら必ず results 検査が走る。
空文字を明示的に渡したのなら、それは**フォールトインジェクションの注入口**であり、
この throw が期待される結果である（docs/build-commands.md「スモーク運用メモ」）。
"@
}

# results ウィンドウの検証用に、索引に必ず 1 件載るダミーを置く（中身は問わない——indexer は
# 拡張子だけで判定する: snotra-core/src/indexer.rs の matches_extension）。
# 名前は既存の索引と衝突しにくい接頭辞にし、-ResultsQuery 既定の "z" で引けるようにする。
$scanDir = Join-Path $env:TEMP "snotra_smoke_scan"
New-Item -ItemType Directory -Force -Path $scanDir | Out-Null
$dummy = Join-Path $scanDir "zsnotrasmoke.exe"
if (-not (Test-Path $dummy)) { New-Item -ItemType File -Path $dummy | Out-Null }
$scanDirToml = $scanDir -replace '\\', '/'
# 最小の有効 TOML。共通セクションの骨格は共有モジュールが持ち、results 固有の scan だけを
# PathEntries として渡す（#843）。3 本の seed が同型ではないことは維持する。
# config.toml を置く共通の理由は New-SnotraVerificationProfile の上のコメントが正本。
# egui 固有の帰結は「first-run になると実マシンが索引され、results 用に置いた 1 件だけを
# 出す前提が崩れる」ことである。値は分離プロファイルの既定（snotra-core の hotkey.rs）と同一
# （hotkey は検証用プロファイルの既定 Alt+F12 = 本スクリプト既定の -HotkeyVks 18,123 と一致）。
# scan は上の 1 ファイルだけを対象にする（索引は 1 件・ビルドは即座に終わる）。
# **`scan = []` と `[[paths.scan]]` を併記してはならない**——同一キーの再定義で TOML の
# parse が落ち、config 破損復旧経路へ落ちる。`[paths]` を空ヘッダで置き、その下に
# array-of-tables を続ける（`PathsConfig.scan` は #[serde(default)] ゆえ空でも可）。
$pathEntries = @"
[[paths.scan]]
path = "$scanDirToml"
extensions = [".exe"]
include_folders = false
"@
$profile = New-SnotraVerificationProfile -ProfileDir $profileDir -PathEntries $pathEntries
$cfgPath = $profile.ConfigPath
$profileFull = $profile.FullPath
Write-Host "Seeded verification profile: $cfgPath (scan: $scanDir)"

$VK_ESCAPE = 0x1B
$VK_BACK = 0x08

# 1 文字クエリの VK は英字のみを想定（VK_A..VK_Z = 0x41..0x5A = ASCII 大文字と同値）。
function Get-LetterVk {
  param([string]$Ch)
  $u = $Ch.ToUpperInvariant()
  if ($u.Length -ne 1 -or $u[0] -lt 'A' -or $u[0] -gt 'Z') {
    throw "ResultsQuery must be a single A-Z letter, got: '$Ch'"
  }
  return [byte][int][char]$u[0]
}

# 段取りのスクリプト内関数（どの検査も判定はここに持たせない）。
# モジュールへ寄せないのは、このスクリプトだけが使うからである。

# 1 キーを打つ（down → HoldMs → up）。後ろの待ちは持たない——打鍵の後に何 ms 置くかは
# 呼び出し側の文脈（debounce を跨がせる・全件走査を待つ）で決まるので、呼び出し側に残す。
function Send-KeyTap {
  param(
    [Parameter(Mandatory)] [byte]$VirtualKey,
    [int]$HoldMs = 50
  )
  Send-SnotraKey -VirtualKey $VirtualKey
  if ($HoldMs -gt 0) { Start-Sleep -Milliseconds $HoldMs }
  Send-SnotraKey -VirtualKey $VirtualKey -Up
}

# `$Action` が引き起こす**新しい 1 件**の `$EventName` を待つ。件数は `$Action` の**前**に数える
# ——後に数えると、引き起こした 1 件が基準へ紛れ、`件数 + 1` が「もう 1 件」を要求してしまう。
# 観測できなければ `$null` を返す（throw するか `$failures` へ積むかは検査ごとに違うので、呼び出し側が決める）。
function Invoke-AndWaitNextEvent {
  param(
    [Parameter(Mandatory)] [string]$Path,
    [Parameter(Mandatory)] [string]$EventName,
    [Parameter(Mandatory)] [scriptblock]$Action
  )
  $base = Get-SnotraTraceEventCount -Path $Path -EventName $EventName
  $null = & $Action   # Action の出力を戻り値へ混ぜない
  return Wait-SnotraTraceEvent -Path $Path -EventName $EventName `
    -TimeoutMs $ObserveTimeoutMs -MinMatchCount ($base + 1)
}

# `$AfterSeq` より後の `egui_input:changed` を全件返す。呼び出し側で `@()` に包む
# （関数境界で配列が展開され、0 件のとき `$null` になる・シナリオ 2 のコメント）。
function Get-InputChangesSince {
  param(
    [Parameter(Mandatory)] [string]$Path,
    [Parameter(Mandatory)] [long]$AfterSeq
  )
  return @((Read-SnotraTraceSnapshot -Path $Path).Events | Where-Object {
    $_.event -eq 'egui_input:changed' -and [long]$_.seq -gt $AfterSeq
  })
}

# 入力の変化を失敗文言用に `before->after` の列へ整形する（例 `0->1, 1->2`）。
function Format-InputChanges {
  param([object[]]$Events)
  # 0 件で `$null` を渡されても `->` の 1 件を作らない（`$null` をパイプへ流すと 1 要素になる）。
  return (@($Events | Where-Object { $null -ne $_ }) | ForEach-Object { "$($_.data.before_chars)->$($_.data.after_chars)" }) -join ', '
}

# 既存インスタンスは single-instance 転送で smoke を汚すため停止（smoke-startup.ps1 と同じ前提）。
# **終了待ちは `Resolve-SnotraExistingProcess` が持つ**（#872）。ここに固定の待ちを足さない。
# 落とすのはこのリポジトリのビルド成果物の残留だけで、普段使いの Snotra は落とさない（#1306）。
# 検証用プロファイルは分離プロファイルなので、普段使いの Snotra とは単一インスタンスが別である。
Resolve-SnotraExistingProcess -Policy Stop -BuildRoot (Resolve-SnotraCargoTargetDirectory -RepositoryRoot $repoRoot)

$webviewBefore = @(Get-Process msedgewebview2 -ErrorAction SilentlyContinue).Count

$errPath = Join-Path $env:TEMP "snotra_smoke_egui.err"
$outPath = Join-Path $env:TEMP "snotra_smoke_egui.out"
Remove-Item $errPath, $outPath -Force -ErrorAction SilentlyContinue

# env は共有モジュールが Start-Process の成功・例外の両経路で元へ戻す（#843）。
$proc = Start-SnotraProcess -ConfigDir $profileFull -Trace -FilePath $ExePath `
  -StandardErrorPath $errPath -StandardOutputPath $outPath
$launchedAt = Get-Date
# 内訳の行（下の hotkey 観測・#1621）の起点。区間の長さは単調時計で、本体の `ts_ms`（UNIX epoch ms）
# との比較は epoch ms で取る。`$launchedAt` は既存の観測行の定義なので変えない。
$launchStopwatch = [System.Diagnostics.Stopwatch]::StartNew()
$launchedEpochMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()

# 内訳の行の 1 欄を書く。内訳は合否に使わないので、欠けた値・数値でない値は例外にせず `n/a` と出す
# （trace の欄は `Get-SnotraTraceProperty` で読み、数値へは `ConvertTo-BreakdownNumber` で変換する）。
# **`-as` を値へ直接当てない。** `$null -as [double]` と `'' -as [double]` は `$null` ではなく 0 を返す
# （pwsh 7.7 で実測）ので、欠けた欄が `0 ms` に化け、`ts_ms` の欠けは起点との差を巨大な負値にする。
function ConvertTo-BreakdownNumber {
  param($Value)
  if ($null -eq $Value -or ($Value -is [string] -and [string]::IsNullOrWhiteSpace($Value))) { return $null }
  return ($Value -as [double])
}
function Format-BreakdownMs {
  param($Value)
  $number = ConvertTo-BreakdownNumber $Value
  if ($null -eq $number) { return 'n/a' }
  return ('{0:N0} ms' -f $number)
}

# 失敗時の証拠出力（#693）。
#
# **失敗チャネルは 2 本ある**——`throw`（前提が崩れて続行不能）と `$failures` への
# 蓄積（検査項目の不合格）。両チャネルの証拠をこの 1 関数へ合流させる。`throw` の経路は
# `finally`（プロセス kill だけ）を通るので、ここを通さなければ手掛かりを残さない。
# CI で `hotkey:registered` 未観測が出たとき、証拠の無いログには seed から例外までの 18 秒の
# 空白しか無く、「アプリが遅れた」のか「起動せず死んだ」のかを**区別できなかった**。
#
# プロセスの生死を先に出すのが要点である: trace 0 行のとき「観測できなかった」と
# 「イベントが出なかった」は別物で、前者ならプロセス状態が切り分ける。
function Show-FailureEvidence {
  param(
    [string]$Path,
    [System.Diagnostics.Process]$Proc,
    [string]$Context,
    [datetime]$LaunchedAt,
    [int]$PostMortemWaitMs = 0
  )
  Write-Host ""
  Write-Host "--- 失敗時の証拠（$Context）---" -ForegroundColor Yellow
  if ($PSBoundParameters.ContainsKey('LaunchedAt')) {
    Write-Host ("起動からの経過: {0:N0} ms" -f ((Get-Date) - $LaunchedAt).TotalMilliseconds)
  }
  $alive = $false
  if ($null -ne $Proc) {
    if ($Proc.HasExited) {
      Write-Host ("プロセス: 既に終了 (exit code $($Proc.ExitCode)) — 起動途中で落ちた疑い") -ForegroundColor Red
    } else {
      $alive = $true
      Write-Host "プロセス: 生存中 — 起動はしている（クラッシュではなく未到達/遅延）"
    }
  } else {
    Write-Host "プロセス: 本スクリプトが既に終了させた後（生死は判定材料にならない）"
  }
  if (-not (Test-Path $Path)) {
    Write-Host "trace ファイルが存在しない: $Path" -ForegroundColor Red
    return
  }
  $all = @(Get-Content -Path $Path -ErrorAction SilentlyContinue)
  Write-Host ("trace 行数: {0}" -f $all.Count)

  # **観測時間を延ばす前に、まず遅延を測る。**「なぜか通った」で終わらせないため。
  # 0 行かつプロセス生存のときだけ、追加で待って最初の 1 行が出るかを見る。
  # 出れば「遅延」（何 ms かが分かる＝観測時間を決める根拠になる）、出なければ
  # 「未到達/ハング」で、両者は対処が違う。失敗時だけ走るので通常時間には効かない。
  if ($all.Count -eq 0 -and $alive -and $PostMortemWaitMs -gt 0) {
    Write-Host ("0 行。事後観測に入る（最大 {0:N0} ms・最初の 1 行が出るかを測る）..." -f $PostMortemWaitMs)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalMilliseconds -lt $PostMortemWaitMs) {
      Start-Sleep -Milliseconds 250
      $all = @(Get-Content -Path $Path -ErrorAction SilentlyContinue)
      if ($all.Count -gt 0) { break }
      if ($Proc.HasExited) {
        Write-Host ("事後観測中にプロセスが終了 (exit code $($Proc.ExitCode))") -ForegroundColor Red
        break
      }
    }
    if ($all.Count -gt 0) {
      $total = ((Get-Date) - $LaunchedAt).TotalMilliseconds
      Write-Host ("**遅延**: 最初の trace は起動から約 {0:N0} ms 後に出た（ハングではない）。観測時間を決める根拠にできる。" -f $total) -ForegroundColor Yellow
    } else {
      Write-Host ("**未到達**: 追加 {0:N0} ms 待っても 1 行も出ない。観測時間を延ばしても解決しない。" -f $PostMortemWaitMs) -ForegroundColor Red
    }
  }

  if ($all.Count -eq 0) {
    Write-Host "**0 行** — アプリが 1 行も出していない。起動前に落ちたか SNOTRA_TRACE が効いていない。" -ForegroundColor Red
    return
  }
  Write-Host "--- trace tail ---"
  $all | Select-Object -Last 40
}

$failures = @()
$resultsChecked = $false
# シナリオ 1 を終えた時点の不合格の件数。シナリオ 1 を終える前は 0 のまま。
$scenario1FailureCount = 0

# **throw で終わるときも、それまでに積まれた `$failures` を出す**（#1414）。`$failures` は末尾の集計
# ブロックでしか出力されないので、後から throw が起きると（シナリオ 1 の終了待ち・シナリオ 2 の
# 前提崩れなど）、先に壊れていた検査の文言が出力に 1 行も残らない。throw 経路はスクリプトの scope
# まで処理されずに上がってくるので、ここで 1 か所に受ける。`break` で元の例外を再送出する。
#
# 証拠は、シナリオ 1 が不合格を積んで終わった後の throw でだけ `$errPath` について出す。シナリオ 1 の
# 中の throw では、シナリオ 1 の catch が同じ証拠を既に出している。シナリオ 2 の不合格の証拠は、
# シナリオ 2 の catch が出す（2 経路の証拠を `Show-FailureEvidence` へ寄せた形は変えない）。
#
# **trap は置いた位置によらず scope 全体に効く。** `$failures` を作る前の throw（実行ファイルの不在
# など）でも走るので、変数の有無を確かめてから読む（StrictMode の下で未定義を読むと、trap 自身の
# 例外が元の例外を覆い隠す）。
trap {
  $pending = Get-Variable -Name failures -ValueOnly -ErrorAction Ignore
  if ($null -ne $pending -and $pending.Count -gt 0) {
    Write-Host ""
    Write-Host "egui smoke failed（throw の前に積まれていた不合格）:" -ForegroundColor Red
    foreach ($f in $pending) {
      Write-Host " - $f" -ForegroundColor Red
    }
    if ((Get-Variable -Name scenario1FailureCount -ValueOnly -ErrorAction Ignore) -gt 0) {
      Show-FailureEvidence -Path $errPath -Proc $null -Context "検査項目の不合格（throw の前・シナリオ 1）" -LaunchedAt $launchedAt
    }
  }
  break
}

try {
  # --- hotkey を注入して show を観測する ---
  # 起動完了（hotkey 登録含む）待ち。既定は hidden 起動（show_on_startup=false）。
  $sleepStopwatch = [System.Diagnostics.Stopwatch]::StartNew()
  Start-Sleep -Milliseconds $StartupWaitMs
  $sleptMs = $sleepStopwatch.ElapsedMilliseconds
  if ($proc.HasExited) {
    throw "Process exited during startup (exit code $($proc.ExitCode))"
  }

  # hotkey 注入（押下順 → 逆順で解放。Alt を含む場合、Alt up が最後に来ることで
  # ShowAfterAltRelease〔Alt 押下中は show を最大 350ms 繰り延べる〕が解決する）。
  # CI runner は起動直後の負荷で初回注入を取りこぼすことがある（PR #662 で flake 実測・
  # 再走で合格）ため、観測できなければ一度だけ再注入する。
  # 押すキーは**アプリが実際に登録した値**から採る（scripts が config を読み解いて
  # VK へ変換すると、core の意味 parser と platform の Win32 変換が PowerShell 側にも写り、
  # ドリフトする）。-HotkeyVks が明示指定されたときだけそちらを使う。
  # $hotkeySource / $vksLabel は「実際に注入する VK 列」を失敗メッセージへも一致させるための
  # 単一の出所（#671）。$HotkeyVks（既定値・未指定でも常に非空）を
  # そのままメッセージへ出すと、trace 由来の VK で失敗したときに実際と異なる値を報告してしまう。
  if ($PSBoundParameters.ContainsKey('HotkeyVks')) {
    $hotkeySource = "explicit"
    $vks = @($HotkeyVks -split ',' | ForEach-Object { [byte]([int]$_.Trim()) })
    Write-Host "Hotkey VKs (explicit): $($vks -join ',')"
  } else {
    $hotkeySource = "from trace"
    # **この 1 件だけ別予算を使う**（$StartupObserveTimeoutMs）。cold start を含むのはここだけで、
    # 以降の観測（show/hide/results）はアプリのウォームアップ後だから ObserveTimeoutMs のままでよい。
    # 一律に広げると、本来速いはずの検査の失敗検出まで鈍る。
    #
    # **待ちの前に 1 度読む**（#1621）。行が既にファイルに見えていたのに待ちが長いならハーネスの
    # 待ち関数、見えていなかったなら本体の書き込みかファイルの可視化、と分けるためである。
    $waitEntryMs = $launchStopwatch.ElapsedMilliseconds
    $entryReadStopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    $entryVisible = @(@(Read-SnotraTraceEvents -Path $errPath) |
        Where-Object { (Get-SnotraTraceProperty -InputObject $_ -Name 'event') -eq 'hotkey:registered' }).Count -gt 0
    $entryReadMs = $entryReadStopwatch.ElapsedMilliseconds
    $waitStopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    $hkEvent = Wait-SnotraTraceEvent -Path $errPath -EventName "hotkey:registered" -TimeoutMs $StartupObserveTimeoutMs
    $waitMs = $waitStopwatch.ElapsedMilliseconds
    $observedMonoMs = $launchStopwatch.ElapsedMilliseconds
    $observedEpochMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $harnessBreakdown = "固定待機 {0:N0} ms / 入口 {1:N0} ms / 入口の読み {2:N0} ms（見えていた: {3}）/ 待ち {4:N0} ms" -f `
      $sleptMs, $waitEntryMs, $entryReadMs, $(if ($entryVisible) { 'yes' } else { 'no' }), $waitMs
    if ($null -eq $hkEvent) {
      Write-Host "起動→hotkey:registered 内訳（未観測）: $harnessBreakdown"
      throw "hotkey:registered trace not observed within ${StartupObserveTimeoutMs}ms — cannot determine which keys to inject"
    }
    $hk = $hkEvent.data
    if (-not $hk.ok) {
      throw "hotkey registration failed in the app (modifier=$($hk.modifier) key=$($hk.key)) — smoke cannot proceed"
    }
    $vks = @($hk.vks | ForEach-Object { [byte][int]$_ })
    # **成功時にもレイテンシを出す**（#693）。予算を広げただけだと、アプリの起動が
    # 遅くなっても予算内に収まる限り緑のままで**気づけない**。数字を毎回出せば、退行は
    # 予算に触れる前に人が読める（`event_count` を成功時に出すのと同じ考え方）。
    $startupMs = ((Get-Date) - $launchedAt).TotalMilliseconds
    Write-Host ("Hotkey VKs (from trace): $($vks -join ',') (modifier=$($hk.modifier) key=$($hk.key))")
    # **固定待機を併記する**——この値は「アプリが何 ms で準備できたか」ではなく
    # 「観測できたのが何 ms 後か」であり、下限が StartupWaitMs で頭打ちになっている。
    # 併記しないと 4,052ms を「起動に 4 秒かかった」と読まれる（実際の trace は 118ms）。
    Write-Host ("起動→hotkey:registered 観測: {0:N0} ms（うち固定待機 {1:N0} ms・予算 {2:N0} ms）" -f `
      $startupMs, $StartupWaitMs, $StartupObserveTimeoutMs)
    # **観測行の内訳**（#1621）。欄の読み方は `docs/build-commands.md`「スモーク運用メモ」の
    # 観測レイテンシの項にある。`startup:ready` は `hotkey:registered` の次に書かれる行で、最初の行の
    # 書き込みが遅れた回ほど遅れて出るので、1 度読むだけにせず短い予算で待つ（合否には使わない）。
    # 成立しないときの警告が smoke の失敗と読まれないよう、診断のための待ちだと文面に出す。
    $readyEvent = Wait-SnotraTraceCondition -Path $errPath -TimeoutMs 1000 -PollMs 100 `
      -Description '内訳の行のための startup:ready（合否に使わない）' `
      -Predicate { (Get-SnotraTraceProperty -InputObject $_ -Name 'event') -eq 'startup:ready' }
    $readyData = Get-SnotraTraceProperty -InputObject $readyEvent -Name 'data'
    $hkTs = ConvertTo-BreakdownNumber (Get-SnotraTraceProperty -InputObject $hkEvent -Name 'ts_ms')
    $readyTs = ConvertTo-BreakdownNumber (Get-SnotraTraceProperty -InputObject $readyEvent -Name 'ts_ms')
    $appMs = if ($null -ne $hkTs) { $hkTs - $launchedEpochMs } else { $null }
    $writeUpperMs = if ($null -ne $hkTs -and $null -ne $readyTs) { $readyTs - $hkTs } else { $null }
    $sinceEmitMs = if ($null -ne $hkTs) { $observedEpochMs - $hkTs } else { $null }
    # `main()` の中のどの区間が伸びたかを分けるため、`startup:ready` の区間別の値も載せる。欄名は
    # ここに並べず、`data` のうち `_ms` で終わる欄を回して出す（欄の正本は `src-tauri/src/startup.rs` の
    # `Timeline::to_json`。写すと区間を足したときにずれる）。`Phase` の各区間のほかに、`index_load` の
    # 内側の派生の欄（`index_load_unattributed`）も載るので、足し合わせて post_main と比べない。
    # pre_main / post_main は上の欄が出すので除く。
    $phaseItems = @()
    if ($null -ne $readyData) {
      foreach ($property in $readyData.PSObject.Properties) {
        if ($property.Name -notlike '*_ms' -or $property.Name -in @('pre_main_ms', 'post_main_ms')) { continue }
        $phaseValue = ConvertTo-BreakdownNumber $property.Value
        $phaseText = if ($null -eq $phaseValue) { 'n/a' } else { '{0:N0}' -f $phaseValue }
        $phaseItems += ('{0} {1}' -f ($property.Name -replace '_ms$', ''), $phaseText)
      }
    }
    $phaseSummary = if ($phaseItems.Count -gt 0) { ($phaseItems -join '・') + '（ms）' } else { 'n/a' }
    $breakdownFormat = '起動→hotkey:registered 内訳: {0} / 本体 hotkey:registered 起動から {1}（pre_main {2}・post_main {3}）' +
      ' / 書き込みの上限 {4} / 出てから観測まで {5} / 起動→観測（単調時計） {6:N0} ms / 区間 {7}'
    Write-Host ($breakdownFormat -f $harnessBreakdown, (Format-BreakdownMs $appMs),
      (Format-BreakdownMs (Get-SnotraTraceProperty -InputObject $readyData -Name 'pre_main_ms')),
      (Format-BreakdownMs (Get-SnotraTraceProperty -InputObject $readyData -Name 'post_main_ms')),
      (Format-BreakdownMs $writeUpperMs),
      (Format-BreakdownMs $sinceEmitMs), $observedMonoMs, $phaseSummary)
  }
  $vksLabel = ($vks -join ',')
  if ($vks.Count -lt 1) {
    if ($hotkeySource -eq "explicit") {
      throw "HotkeyVks must contain at least one VK code"
    } else {
      throw "hotkey:registered trace reported an empty VK list — cannot determine which keys to inject"
    }
  }
  $shown = $false
  foreach ($attempt in 1..2) {
    Send-SnotraKeyChord -VirtualKeys $vks
    if ($null -ne (Wait-SnotraTraceEvent -Path $errPath -EventName "egui_show:done" -TimeoutMs $ObserveTimeoutMs)) {
      $shown = $true
      break
    }
  }
  if (-not $shown) {
    $failures += "egui_show:done not observed within ${ObserveTimeoutMs}ms x2 after hotkey ($vksLabel, $hotkeySource)"
  }

  # --- seed の健全性と first-run の不発（#804）---
  # **seed 健全性と first-run の判定はここで行う**（#804）。
  #
  # **`Start-Sleep $StartupWaitMs` の直後では早すぎる**（実測）: `-RedirectStandardError` は
  # プロセス起動時に**空のファイルを作る**ので `Test-Path` は真になり、本体がまだ 1 行も
  # 書いていない段階では `Select-String` が 0 件を返して**黙ったまま合格する**。CI では
  # 「起動後 12,000ms 経っても trace 0 行」を 3 回実測しており、固定待機 4,000ms はその保証に
  # ならない。上の hotkey 観測（予算 $StartupObserveTimeoutMs）と `egui_show:done` 観測を
  # 通過した時点なら本体は必ず出力しているので、**ここが最も早い健全な観測点である**。
  # **results 検査より前**であることは保つ——不変条件 4 が要求するのはその順序であって、
  # 位置そのものではない。
  #
  # **ログが空なら赤にする**——「観測できなかった」を合格と読ませない。
  if (@(Get-Content $errPath -ErrorAction SilentlyContinue).Count -eq 0) {
    throw "本体が stderr へ 1 行も出していません（$errPath）。seed が読めたかを確かめられません。"
  }

  # **seed が読めたことを肯定的に確かめる**（不変条件 4）。seed が parse に失敗すると既定 config で
  # 起動し、索引が空になって `egui_results:show` が出ない——**症状は「results 検査の失敗」と同じだが
  # 原因が違う**。ここで先に落とすことで赤の理由が正確になる。
  # **config.toml.bak の不在を根拠にしない**——退避は best-effort で、fs::rename が失敗すれば parse
  # 失敗でも .bak は現れない（config.rs の backup_invalid）。`[config] ` 付きの eprintln は読み込み
  # 失敗の全 arm に在るので、これが健全な観測点である。**ただし「成功時には出ない」は無条件には
  # 真でない**——duplicate instant command と invalid hotkey fallback は parse 成功後に出る。
  # この seed は instant_commands 無し・妥当な Alt+F12 ゆえどちらも踏まないが、
  # **seed を変えるときはこの前提を確かめること**。
  # `visual-check-colors.ps1` の `Test-SeedHealth` と同型だが、共有ヘルパーにはしない（#843）。
  $configDiag = @(Select-String -Path $errPath -SimpleMatch '[config] ')
  if ($configDiag.Count -gt 0) {
    throw ("seed した config が読めていません（results 検査の失敗ではありません）:`n" +
      (($configDiag | ForEach-Object { "  " + $_.Line }) -join "`n"))
  }

  # **first-run 経路を踏んでいないことを肯定的に確かめる**（不変条件 6）。使い捨てプロファイルを
  # 使う以上、config.toml が無ければ `setup_first_run` が `launch_settings_process(--first-run)` を
  # 呼び、設定 GUI がフォーカスを奪う。
  # **上の `[config] ` 検査ではこれを検出できない**——config.toml が「存在しない」分岐では読み込み
  # 失敗の eprintln が出ないからである（だから別の検査が要る）。
  # **失敗を表すイベント名の汎用パターンにも頼れない**——実際のイベント名は :not_found / :spawned /
  # :already_running / :exited で（`commands/window.rs`）どれも :error で終わらない。
  $firstRunEvents = @(Select-String -Path $errPath -SimpleMatch 'cmd:launch_settings_process:')
  if ($firstRunEvents.Count -gt 0) {
    throw ("first-run 経路を踏みました（seed が起動より前に置かれていない）:`n" +
      (($firstRunEvents | ForEach-Object { "  " + $_.Line }) -join "`n"))
  }

  # --- results ウィンドウの表示（#671/#673）---
  # results ウィンドウの検証は**常に走る**（#804）——検証用プロファイルを
  # 常に seed するので `$ResultsQuery` は起動前の guard で非空が保証されている。下の条件に
  # `IsNullOrEmpty` が残っているのは防御であって、skip の経路が生きているという意味ではない。
  $resultsChecked = $false
  if ($failures.Count -eq 0 -and -not [string]::IsNullOrEmpty($ResultsQuery)) {
    $resultsChecked = $true
    $queryVk = Get-LetterVk $ResultsQuery
    # 索引構築中は plain 検索が抑止される（SPEC §4.7）。起動直後の負荷で 1 回目の打鍵が
    # 抑止側に落ちることがあるため、hotkey 注入と同じく一度だけ再注入する。入力欄は
    # 打鍵間でクリアされないため、2 回目の前に Backspace を 1 回送って先行入力を消してから
    # 再注入する（送らないと 2 回目は実質 "zz" になり、単一文字マッチ前提の索引とは
    # 原理的に一致しえない）。打鍵が落ちていたケースでは Backspace も同様に落ちるだけで
    # 2 回目の単独入力は無害、抑止で 1 回目が吸収されたケースでは Backspace が残存文字を
    # 消して単一文字クエリを再成立させる。
    $resultsShown = $false
    foreach ($attempt in 1..2) {
      if ($attempt -gt 1) {
        Send-KeyTap -VirtualKey $VK_BACK
        Start-Sleep -Milliseconds 50
      }
      Send-KeyTap -VirtualKey $queryVk
      if ($null -ne (Wait-SnotraTraceEvent -Path $errPath -EventName "egui_results:show" -TimeoutMs $ObserveTimeoutMs)) {
        $resultsShown = $true
        break
      }
    }
    if (-not $resultsShown) {
      $failures += "egui_results:show not observed within ${ObserveTimeoutMs}ms x2 after typing '$ResultsQuery'"
    }
  }

  # --- パスクエリ打鍵（#1004）----------------------------------------------
  # `c:\` は has_path_sep が真になり incremental cache が無効化される＝全件走査の経路。
  # 打鍵から結果までの区間は egui_input:changed → egui_search:settled で切れるが、
  # その所要を判定する不変条件は無い（SnotraTraceInvariants.psm1 の一覧に載っていない）。
  # 下の Ctrl+H ブロックが「3 文字になった」ことの根拠に読むので、ブロックが走らない経路でも定義しておく。
  $pathTyped = $null
  # ウィンドウが出ている根拠が要る（$resultsChecked のブロックが egui_results:show を観測済み）ため、
  # 既存の 1 文字クエリ注入・Escape 注入と同じく $failures.Count -eq 0 でガードする——
  # ウィンドウが無い状態で注入すると、キューへ送った打鍵が前面の別アプリへ飛ぶ。
  if ($failures.Count -eq 0 -and $resultsChecked) {
    # 先行の 1 文字クエリが入力欄に残っているため、消してから打鍵する（results 検査の再注入前と
    # 同じ Backspace の作法）。送らないと "c" が残ったまま "c:\" ではなく
    # "cc:\" 相当になり、全件走査の経路（has_path_sep）に正しく入らない。
    Send-KeyTap -VirtualKey $VK_BACK
    Start-Sleep -Milliseconds 50

    Send-KeyTap -VirtualKey 0x43               # c
    Start-Sleep -Milliseconds 120              # debounce の trailing を跨がせる
    Send-SnotraKeyChord -VirtualKeys @(0x10, 0xBA)   # Shift + ; = :
    Start-Sleep -Milliseconds 120
    Send-KeyTap -VirtualKey 0xDC               # \
    Start-Sleep -Milliseconds 300              # 全件走査 + 採り込みの完了を待つ

    # **打鍵が入ったことを観測する。** 固定 sleep だけで済ませると、3 キーのどれかが
    # 落ちても $failures が増えず沈黙する。とくに `\` が落ちると has_path_sep が偽のまま
    # incremental cache の経路に落ち、**全件走査を一度も叩かずに緑を返す**。既存 3 ブロック
    # （hotkey / 1 文字クエリ / Escape）が例外なく観測を持つのと同じ理由である。
    # `after_chars -eq 3` は 3 キーすべてが入ったことの証拠——Backspace で空にしてから
    # "c" "Shift+;（:）" "\" と打つので 3 文字になる。
    $pathTyped = Wait-SnotraTraceCondition -Path $errPath -TimeoutMs $ObserveTimeoutMs `
      -Description "パスクエリ 3 文字の入力" `
      -Predicate { $_.event -eq 'egui_input:changed' -and $_.data.after_chars -eq 3 }.GetNewClosure()
    if ($null -eq $pathTyped) {
      $failures += "path query 'c:\' not observed as 3 chars within ${ObserveTimeoutMs}ms"
    }
  }

  # --- Ctrl+英字で文字が入らないこと（#1268）------------------------------
  # 文字は subclass が `WM_CHAR` の中身から取る（#1289）。Ctrl+H の `WM_CHAR` は制御文字 0x08 なので
  # 弾かれ、egui へは修飾つきの `Key(H)` だけが届く。文字を VK や Ctrl を外した字から作る形へ崩れると
  # `h` が入る（Ctrl+A で `a`・#1268 の症状）。変換核の単体テストは制御文字の破棄を縛るが、
  # 修飾が drain の時点で載ることまでを通しで見るのはここだけなので、実機に打つ。
  #
  # **Ctrl+H を使うのは、打鍵の効果がそのまま到達の証拠になるからである。** egui は Windows でも
  # Ctrl+H を 1 字削除に束縛しているので、正常なら `c:\` → `c:`（3→2）の 1 件になる。取り違えると
  # 同じ打鍵が `Key(H)` と `h` の確定を同じ RawInput に積み、削除してから `h` が入って 3→3 になる。
  # 効果の無い英字（Ctrl+G 等）だと「文字が入らなかった」と「打鍵が届かなかった」が見分けられず、
  # Ctrl+A だと全選択を伴うので取り違えても文字数が減る（3→1）——どちらも「増えない」の断言を
  # すり抜ける。打鍵が落ちたときは観測なしで赤になる（緑にはならない）。
  #
  # **検出しないもの**: focus 獲得時に押していたキーの文字が入る退行。focus 獲得時に押下中のキーが
  # 要るので、H1 判定の後の押しっぱなしの Z のブロック（#1274）が検出する。
  if ($failures.Count -eq 0 -and $null -ne $pathTyped) {
    # 3 文字の観測そのものを起点にする——これより後の変化だけが Ctrl+H の帰結である。
    $ctrlBaseSeq = [long]$pathTyped.seq
    Send-SnotraKeyChord -VirtualKeys @(0x11, 0x48)   # Ctrl + H
    $ctrlChanged = Wait-SnotraTraceCondition -Path $errPath -TimeoutMs $ObserveTimeoutMs `
      -Description "Ctrl+H 後の入力変化" `
      -Predicate { $_.event -eq 'egui_input:changed' -and [long]$_.seq -gt $ctrlBaseSeq }.GetNewClosure()
    if ($null -eq $ctrlChanged) {
      $failures += "Ctrl+H produced no egui_input:changed within ${ObserveTimeoutMs}ms (expected 'c:\' -> 'c:')"
    } else {
      # 1 件と決め打ちして待つのではなく、少し待ってから区間の全件を数える——想定外の追加変化も赤にする。
      Start-Sleep -Milliseconds 300
      $ctrlEvents = @(Get-InputChangesSince -Path $errPath -AfterSeq $ctrlBaseSeq)
      # 件数を先に見る——読み取りが一時的に失敗して 0 件のとき、`[0]` を引くと StrictMode が
      # 例外にして赤の理由がこの文言から外れる（`-or` は短絡するので添字は 1 件のときだけ評価される）。
      if ($ctrlEvents.Count -ne 1 -or $ctrlEvents[0].data.before_chars -ne 3 -or $ctrlEvents[0].data.after_chars -ne 2) {
        $observed = Format-InputChanges -Events $ctrlEvents
        $failures += ("Ctrl+H changed the input as [$observed], expected exactly [3->2]" +
          " — a Ctrl-stripped character was typed (text taken from the VK or with Ctrl stripped instead of from WM_CHAR? #1268)")
      }
    }
  }

  # --- WebView2 プロセスの増分 0 ---
  # WebView2 の UI 経路は撤去済みであり（#532）、表示で WebView2 プロセスが増えていないこと
  # （グローバル before/after で測る）
  $webviewAfter = @(Get-Process msedgewebview2 -ErrorAction SilentlyContinue).Count
  if ($webviewAfter -gt $webviewBefore) {
    $failures += "msedgewebview2 count increased: $webviewBefore -> $webviewAfter"
  }

  # --- Escape で hide し、hide 後の trace 不変条件を判定する（#671・#757）---
  if ($failures.Count -eq 0) {
    # Escape 注入（表示中の egui ウィンドウがフォーカスを持つ前提）。シナリオ 1 で最初の hide なので
    # presence で待つ（増分の待ちにそろえない）。
    Send-KeyTap -VirtualKey $VK_ESCAPE

    if ($null -eq (Wait-SnotraTraceEvent -Path $errPath -EventName "egui_hide:done" -TimeoutMs $ObserveTimeoutMs)) {
      $failures += "egui_hide:done not observed within ${ObserveTimeoutMs}ms after Escape"
    }

    # main の hide は hide_egui_main が results も同時に隠す（#646）。
    # show 側を検査したときだけ対で検査する（対称ペア・/symmetric-check）。
    if ($resultsChecked -and
        $null -eq (Wait-SnotraTraceEvent -Path $errPath -EventName "egui_results:hide" -TimeoutMs $ObserveTimeoutMs)) {
      $failures += "egui_results:hide not observed within ${ObserveTimeoutMs}ms after Escape"
    }

    # hide 後に results だけが最前面に取り残されないこと（H1・orphan 検出・#671）。
    # **presence 検査ではこの事故では検出されない**——orphan でも egui_results:hide は出るため。
    # orphan は必ず「hide 以降の余分な egui_results:show」として現れる（main が hidden でも
    # repaint 要求は飛ぶ: config-applied / indexing-* / updater 完了の wake_main）。
    #
    # **判定の正本は `lib/SnotraTraceInvariants.psm1` の H1 である**（#757）。`manual-smoke.ps1` と
    # 同じ導出を共有するので、判定をここに書かない。オーケストレーション（静定待ち・ゲート・失敗文言）は
    # ここが持つ。
    # smoke の実行は最後まで hidden で終わるため hide 区間は閉じない——**違反は区間が閉じて
    # いなくても FAIL、無違反は SKIP** という H1 の非対称がこの経路を成立させている。
    if ($resultsChecked -and $failures.Count -eq 0) {
      Start-Sleep -Milliseconds 1500
      # 「捨てた行」の数え方は `Read-SnotraTraceSnapshot` が持つ（`manual-smoke.ps1` と同じ
      # 規則を共有する・`/dry-check`）——非 trace の診断行を数えると毎回 degrade する。
      $snapshot = Read-SnotraTraceSnapshot -Path $errPath
      $dropped = $snapshot.Dropped
      $invariants = Test-SnotraTraceInvariants -Events $snapshot.Events -Sections @() -DroppedLineCount $dropped

      # **H1 だけを読むと「判定できなかった」が「正常」と同じ値になる**（#879）。
      # smoke は最後まで hidden で終わるため H1 の正常値は SKIP であり、trace 不在・判定器の
      # 例外・イベント名のドリフトがすべて緑と見分けられない。3 つとも読み、さらに
      # **判定器が実際に走った肯定的な証拠**を要求する。
      if ($invariants.JudgeFailed) {
        $reasons = @($invariants.Unjudgeable | ForEach-Object { $_.Reason })
        $failures += "trace invariant judge aborted: $($reasons -join '; ')"
      }
      # 不変条件ごとに特殊分岐を置かない。判定の詳細は判定器が持つ。
      foreach ($invariant in (Get-SnotraTraceInvariantNames)) {
        if ($invariants.Overall[$invariant] -ne 'FAIL') { continue }
        $detail = @($invariants.Violations | Where-Object { $_.Invariant -eq $invariant })
        $failures += "trace invariant $invariant violated ($($detail.Count) x): $(($detail | ForEach-Object { $_.Message }) -join '; ')"
      }
      # **肯定的な証拠**: ここへ来る時点で `Wait-SnotraTraceEvent` が show / results:show / hide を
      # 観測済みなので、判定器が 1 件も `egui_results:show` を見ていないなら判定器側の欠陥である
      # （trace を読めていない・イベント名がドリフトした）。**無出力を合格と読ませない**。
      # 数えるのは判定器（`Observed`）である——ここで生イベントから数え直すと、イベント名の
      # 写しがこちらへ増え、名前がドリフトしたとき当の assertion が黙る。
      if ($invariants.Observed.ResultsShow -eq 0) {
        $failures += "trace invariant judge saw 0 x egui_results:show although Wait-SnotraTraceEvent observed it; the detector did not actually run"
      }
      # **捨てた行を failure にはしない**（#757）。ここで赤にすると、不変条件と無関係な理由で
      # CI が落ちる経路を作る。
      # 証拠としてだけ残す（H1 の PASS はモジュール側で SKIP へ落ちている）。
      if ($dropped -gt 0) {
        Write-Host "  [#757] parse できなかった trace 行が $dropped 件ある（H1 の PASS は SKIP へ落ちている）" -ForegroundColor Yellow
      }
    }
  }

  # --- focus 獲得時に押されていたキーの文字が入らないこと（#927 / #1274）--------------
  # `windows_ime.rs` の subclass は `WM_SETFOCUS` の瞬間に押されているキーを取り込み
  # （`held_keys`）、そのキーの down と、それに続く `WM_CHAR` を up まで落とす（`keyboard.rs` の
  # `KeyboardTranslator`）。取り込みか `WM_CHAR` の破棄のどちらかが欠けると、focus 獲得時に
  # 押していたキーの文字が入る。単体テストは変換核を縛るが、`GetAsyncKeyState` の取り込みと
  # Win32 のメッセージ順はここでしか測れないので、実機に打つ。
  #
  # Z を押したまま hotkey で隠して出し直すと、show の `WM_SETFOCUS` で Z が取り込まれる。
  # その後、押しっぱなしの Z へもう 1 回 down を送り、離してから X を 1 回打つ。正常なら 2 回目の
  # down（と、`TranslateMessage` がそれに付ける `WM_CHAR`）が落ち、入るのは X だけ（`[0->1]`）である。
  # **取り込みが起きなければ 2 回目の down が通って `[0->1, 1->2]` になり、赤になる**——「入らない」を
  # 不在の断言にせず、前提が崩れたときに黙って緑にならない形にしてある。
  #
  # **H1 判定より後に置く**——既存の待ちは 1 件でも現れれば成立するので、それより前に show / hide を
  # 足すと既存の断言が新しい事象で満たされる。ここで新しく書く待ちはすべて増分で待つ。
  # **検出しないもの**: 物理キーボードのオートリピート（`keybd_event` はリピートを生まない——
  # Z を 4 秒保持しても `repeat=true` は 0 件だった・#927 で実測。ゆえに注入ではこの経路を発火させられない）。
  if ($failures.Count -eq 0 -and $resultsChecked) {
    $VK_Z = 0x5A
    $VK_X = 0x58
    $zHeld = $false
    try {
      # 1. show する（直前の Escape で隠れている）。
      $plainShow = Invoke-AndWaitNextEvent -Path $errPath -EventName 'egui_show:done' `
        -Action { Send-SnotraKeyChord -VirtualKeys $vks }
      if ($null -eq $plainShow) { throw "held-key: egui_show:done not observed after hotkey ($vksLabel)" }

      # 2. 本体が前面のまま Z を押しっぱなしにし、その文字が入るのを待つ。Z が OS 上で押されたことの
      #    正の証拠であり、隠す前にフレームで消費させる（隠れたウィンドウはフレームが走らないので、
      #    残った文字が次の show の後に入り、正しいコードでも赤になる）。Z は seed の
      #    zsnotrasmoke.exe に一致するので results も出るが、この検査には関係しない。
      $plainShowSeq = [long]$plainShow.seq
      $zHeld = $true   # 注入より先に立てる——down が効いた後に例外が出ても finally が離す
      Send-SnotraKey -VirtualKey $VK_Z
      $zTyped = Wait-SnotraTraceCondition -Path $errPath -TimeoutMs $ObserveTimeoutMs `
        -Description "押しっぱなしの Z の入力" `
        -Predicate { $_.event -eq 'egui_input:changed' -and [long]$_.seq -gt $plainShowSeq -and $_.data.after_chars -eq 1 }.GetNewClosure()
      if ($null -eq $zTyped) { throw "held-key: holding Z produced no 0->1 egui_input:changed (Z never went down?)" }

      # 3. Z を押したまま hotkey で隠す。この hide の seq を区間の起点にする——合成の文字が
      #    `egui_show:done` より前に出ても区間へ入れるためである（hide から show までに入力欄が
      #    変わる経路は無い）。
      $heldHide = Invoke-AndWaitNextEvent -Path $errPath -EventName 'egui_hide:done' `
        -Action { Send-SnotraKeyChord -VirtualKeys $vks }
      if ($null -eq $heldHide) { throw "held-key: egui_hide:done not observed after hotkey with Z held" }

      # 4. Z を押したまま hotkey で出し直す（ここで subclass が Z を取り込む）。
      $heldShow = Invoke-AndWaitNextEvent -Path $errPath -EventName 'egui_show:done' `
        -Action { Send-SnotraKeyChord -VirtualKeys $vks }
      if ($null -eq $heldShow) { throw "held-key: egui_show:done not observed after hotkey with Z held" }
      Start-Sleep -Milliseconds 300

      # 5〜7. 押しっぱなしの Z へ 2 回目の down → Z を離す → X を 1 回打つ。
      #      Z は手順 2 から押したままなので、この down/up は `$zHeld` と組で扱い、打鍵の関数を使わない。
      Send-SnotraKey -VirtualKey $VK_Z
      Start-Sleep -Milliseconds 150
      Send-SnotraKey -VirtualKey $VK_Z -Up
      $zHeld = $false
      Start-Sleep -Milliseconds 150
      Send-KeyTap -VirtualKey $VK_X

      # 8. 区間の変化を全件数える（Ctrl+H と同じく、最初の 1 件を待ってから少し待って数える）。
      $heldHideSeq = [long]$heldHide.seq
      $firstChange = Wait-SnotraTraceCondition -Path $errPath -TimeoutMs $ObserveTimeoutMs `
        -Description "押しっぱなしの Z の後の入力変化" `
        -Predicate { $_.event -eq 'egui_input:changed' -and [long]$_.seq -gt $heldHideSeq }.GetNewClosure()
      if ($null -eq $firstChange) { throw "held-key: typing X after the held Z produced no egui_input:changed" }
      Start-Sleep -Milliseconds 300
      $heldEvents = @(Get-InputChangesSince -Path $errPath -AfterSeq $heldHideSeq)
      if ($heldEvents.Count -ne 1 -or $heldEvents[0].data.before_chars -ne 0 -or $heldEvents[0].data.after_chars -ne 1) {
        $observed = Format-InputChanges -Events $heldEvents
        $failures += ("held-key: the input changed as [$observed] after re-showing with Z held, expected exactly [0->1] (X only)" +
          " — a key held across focus gain typed a character (WM_CHAR after a suppressed down let through? #1274)" +
          " or the WM_SETFOCUS snapshot missed Z (Z was not suppressed)")
      }

      # 9. 隠して終える。
      if ($failures.Count -eq 0) {
        if ($null -eq (Invoke-AndWaitNextEvent -Path $errPath -EventName 'egui_hide:done' `
            -Action { Send-KeyTap -VirtualKey $VK_ESCAPE })) {
          $failures += "held-key: egui_hide:done not observed after the final Escape"
        }
      }
    } catch {
      $failures += $_.Exception.Message
    } finally {
      # どの経路で抜けても Z を OS 上に押したまま残さない。
      if ($zHeld) { Send-SnotraKey -VirtualKey $VK_Z -Up }
    }
  }

  # --- 打鍵を伴わない文字が subclass から 1 回ずつ入ること（#1289）---------------
  # キーボード由来の入力は `windows_ime.rs` の subclass が Win32 メッセージから作る。ここで打つのは
  # `keybd_event` の打鍵とは別の 2 経路で、どちらも subclass が拾わなければ入らない。
  #   (a) `SendInput` の `KEYEVENTF_UNICODE`: 非 ASCII（あ）と BMP 外（😀）を 1 文字ずつ。😀 は
  #       「down・CHAR(high)・up・down・CHAR(low)・up」で届くので、subclass がキーのメッセージを
  #       跨いでサロゲートを連結しなければ入らない（`keyboard.rs` の `on_char`）
  #   (b) `PostMessage(WM_CHAR)`: 直前のキー押下を持たない文字（#1269）
  # 正常なら区間の変化はちょうど `[0->1, 1->2, 2->3]` である。**二重に入れば件数か文字数が合わず、
  # 入らなければ待ちが切れて赤になる。** IME の確定は CI の runner に IME が無いので打てない
  # （手打ちで確かめる・#1289 の決定）。
  if ($failures.Count -eq 0 -and $resultsChecked) {
    try {
      $textShow = Invoke-AndWaitNextEvent -Path $errPath -EventName 'egui_show:done' `
        -Action { Send-SnotraKeyChord -VirtualKeys $vks }
      if ($null -eq $textShow) { throw "native-text: egui_show:done not observed after hotkey ($vksLabel)" }
      $textShowSeq = [long]$textShow.seq
      Start-Sleep -Milliseconds 300

      foreach ($step in @(
          @{ Label = "SendInput のあ"; Send = { Send-SnotraUnicodeText -Text ([string][char]0x3042) }; After = 1 },
          @{ Label = "SendInput の 😀（サロゲートペア）"; Send = { Send-SnotraUnicodeText -Text ([char]::ConvertFromUtf32(0x1F600)) }; After = 2 },
          @{ Label = "PostMessage(WM_CHAR) の p"; Send = {
              $mainHwnd = Wait-SnotraWindow -Title 'Snotra' -Process $proc -TimeoutMs 5000
              Send-SnotraPostedChar -WindowHandle $mainHwnd -Char 'p'
            }; After = 3 }
        )) {
        & $step.Send
        $after = $step.After
        $typed = Wait-SnotraTraceCondition -Path $errPath -TimeoutMs $ObserveTimeoutMs `
          -Description "native-text: $($step.Label)" `
          -Predicate { $_.event -eq 'egui_input:changed' -and [long]$_.seq -gt $textShowSeq -and $_.data.after_chars -eq $after }.GetNewClosure()
        if ($null -eq $typed) { throw "native-text: $($step.Label) produced no egui_input:changed to $after chars" }
      }
      Start-Sleep -Milliseconds 300
      $textEvents = @(Get-InputChangesSince -Path $errPath -AfterSeq $textShowSeq)
      $observed = Format-InputChanges -Events $textEvents
      if ($observed -ne '0->1, 1->2, 2->3') {
        $failures += "native-text: the input changed as [$observed], expected exactly [0->1, 1->2, 2->3] (a character entered twice or out of order? #1289)"
      }

      if ($failures.Count -eq 0) {
        if ($null -eq (Invoke-AndWaitNextEvent -Path $errPath -EventName 'egui_hide:done' `
            -Action { Send-KeyTap -VirtualKey $VK_ESCAPE })) {
          $failures += "native-text: egui_hide:done not observed after the final Escape"
        }
      }
    } catch {
      $failures += $_.Exception.Message
    }
  }
} catch {
  # **`finally` より前に走る**ので、ここではまだプロセスが生きている＝生死を証拠にできる。
  # 出したら握り潰さずに再送出する（exit code は非 0 のまま）。
  Show-FailureEvidence -Path $errPath -Proc $proc -Context "throw: $($_.Exception.Message)" `
    -LaunchedAt $launchedAt -PostMortemWaitMs $PostMortemWaitMs
  throw
} finally {
  if (-not $proc.HasExited) {
    Stop-Process -Id $proc.Id -Force
  }
}
$scenario1FailureCount = $failures.Count

# **シナリオ 2 の起動前に、シナリオ 1 のプロセスの終了を待つ**（#755/#801・#904）。
# `Stop-Process -Force` は終了を待たない。`tauri_plugin_single_instance` が登録されているため、
# 先発がまだ生きたまま後発を起動すると、後発は先発へ通知して即終了し——trace が 1 行も
# 書かれないまま `hotkey:registered` の待ちが予算を使い切ってから throw する（間欠的な赤）。
# **#1306 以後、2 つのシナリオの間ではこの転送は起きない**——プロファイルが別なので、単一インスタンスの
# mutex 名も別になる（`snotra-core` の `Config::isolated_profile_key`）。それでも待つのは、両プロファイルが
# 同じホットキー（Alt+F12）を登録するからである。`RegisterHotKey` は同じ組み合わせをシステムで
# 1 つにしか許さないので、先発が生きていると後発の登録が失敗する（Win32 の仕様からの導き。シナリオ 1 が
# 残る形は未実測で、ほかのプロセスが同じ組み合わせを握る形は #1413 で実測した）。
# 下の throw 文言は #1306 より前の理由のまま残してある（失敗文言はログの検索に使うので変えない）。
#
# **共有ヘルパ `Stop-SnotraProcessAndWait`（`lib/SnotraSmoke.psm1`・#872）と意図的に別である。**
# あちらは `finally` から呼ぶため throw せず警告と戻り値で表す。ここは「シナリオ 2 を始めて
# よいか」の前提条件なので、満たせなければ**中断する**のが正しい。片方を直すときは
# もう片方も見ること（重複ではなく、意味論の違う 2 つである）。
$scenario1ExitWaitMs = 5000
if (-not $proc.WaitForExit($scenario1ExitWaitMs)) {
  throw ("シナリオ 1 のプロセス（pid=$($proc.Id)）が ${scenario1ExitWaitMs}ms 以内に終了しませんでした。" +
    "single-instance 転送によりシナリオ 2 が沈黙する恐れがあるため中断します。")
}

# === シナリオ 2: toast ありで 2 回目の show の高さが保たれるか（#755 / #801）===
#
# **既定プロファイル（toast なし）の高さ断言は両 issue を 1 件も検出しない**——toast も status も
# 無い状態では main は常にバー高であり、そこは一度も壊れていない。検出するには「toast あり」かつ
# 「2 回目の show」が要る: #755 は 2 回目で 43px へ固着し、#801 は 1 フレームの伸びとして出る。
# **両者は 1 回の show では排他である**（2026-08-04 実測・#878 のコメント）。
#
# `SNOTRA_EGUI_FAKE_UPDATE` は起動時に読まれるためシナリオ 1 に相乗りできず、起動が 1 回増える。
#
# 高さは **DWM の実表示矩形**（`DWMWA_EXTENDED_FRAME_BOUNDS` = 属性 9）で読む。`GetWindowRect` は
# 不可視のリサイズ枠を含み、2 行の高さが 1 行の 2 倍にならない（実測: 118 / 64 に対し DWM は 110 / 56）。
$toastProfileDir = Join-Path $PSScriptRoot '..\target\smoke-egui\profile-toast'
# **font_size / bar_padding を明示 seed する**——既定値が変わってもこの検査の期待値が黙って動かない。
$toastProfile = New-SnotraVerificationProfile -ProfileDir $toastProfileDir -ShowIcons $false `
  -AdditionalSections "[visual]`r`nfont_size = 15`r`nbar_padding = 28"
$expectedBarLogical = 15 + 28   # layout::Metrics::from_config: bar_height = font_size + bar_padding
# **bar + toast/status の 2 行分**の期待値（#904。toast 行は bar と同じメトリクスで積まれる
# 前提——この前提が崩れたら両方の期待値を一緒に見直すこと）。
$expectedShowHeightLogical = $expectedBarLogical * 2
$toastErrPath = Join-Path $toastProfileDir 'stderr.log'
Remove-Item -LiteralPath $toastErrPath -Force -ErrorAction SilentlyContinue

# `[SnotraSmokeInterop.Native]` は `SnotraSmoke.psm1` の `Initialize-SnotraNativeInterop` が `Add-Type` した型で、
# 先にモジュールの関数が呼ばれていることに依存する。
function Get-MainWindowDwmSize {
  param([IntPtr]$Handle)
  $r = New-Object SnotraSmokeInterop.Native+RECT
  if ([SnotraSmokeInterop.Native]::DwmGetWindowAttribute($Handle, 9, [ref]$r, 16) -ne 0) {
    throw 'DwmGetWindowAttribute(EXTENDED_FRAME_BOUNDS) に失敗しました。'
  }
  [pscustomobject]@{ W = $r.Right - $r.Left; H = $r.Bottom - $r.Top }
}

# **可視区間に `-EventName` が現れないことを判定する（#904）。** 消費者は 2 つあり、どちらも
# 「起きてはならないことが起きていないか」の形である
# （形の正本は `src-tauri/CLAUDE.md`「trace の presence 検査は状態の検査ではない（#671 PR A′）」）:
#
# - `egui_main:height_mismatch`（#801）— 行が変わっていないのに高さが変わった
# - `egui_main:bar_rect_mismatch`（#878）— show が導いたバー矩形が、フレームが測る矩形と
#   食い違った
#
# **どちらも回復機構が外から見えなくする類の退行である**——過渡は表示直後の 1 フレーム
# （約 16ms）で、`Wait-SnotraWindow`（PollMs 200）や 100ms 間隔のサンプリングでは観測できない
# （間隔を置いて測る `min -ne max` の断言では、原理的に捉えられない）。**イベント名を引数へ出しているのは、
# 2 つ目を足すときに区間の切り方を書き写さないためである。**
#
# **判定は presence（区間内に 1 件でも出たか）で行う。** `seq` は全 trace 事象を貫く単一の
# AtomicU64（`src-tauri/src/trace.rs`）なので、区間の境界は show/hide の `seq` で切れる
# （`SnotraTraceInvariants.psm1` の `Get-SnotraTraceMarker` と同じ考え方）。`-BeforeSeq` を
# 省くと「ここまでに読めた分すべて」が上限になる（最終 round・次の hide が無い場合）。
function Test-SnotraNoTraceEventInWindow {
  param(
    [Parameter(Mandatory)] [string]$Path,
    [Parameter(Mandatory)] [string]$EventName,
    [Parameter(Mandatory)] [long]$AfterSeq,
    [long]$BeforeSeq
  )
  $events = (Read-SnotraTraceSnapshot -Path $Path).Events
  return @($events | Where-Object {
    $_.event -eq $EventName -and [long]$_.seq -gt $AfterSeq -and
    (-not $PSBoundParameters.ContainsKey('BeforeSeq') -or [long]$_.seq -lt $BeforeSeq)
  })
}

# **証拠出力へ渡す起点は自前で取る**——`$launchedAt` はシナリオ 1 の起動時刻であり、
# ここで使うと「起動からの経過」が数十秒ずれて手掛かりを誤らせる。
$toastLaunchedAt = Get-Date
# **高さ断言の不合格は throw ではなく `$failures` を通る**（下の round ループ）ため、
# このスクリプトの `catch`（$toastErrPath を渡す）を経由せず、集計失敗ブロック（末尾）まで
# 静かに検出されない。集計失敗ブロックが証拠を出すログをシナリオ 2 のものへ切り替えられるよう、
# ここで発生源を憶えておく（#904）。
$scenario2Failed = $false
$toastProc = Start-SnotraProcess -ConfigDir $toastProfile.FullPath -FilePath $ExePath -Trace `
  -StandardErrorPath $toastErrPath -ExtraVariables @{ SNOTRA_EGUI_FAKE_UPDATE = '1' }
try {
  $hk2 = Wait-SnotraTraceEvent -Path $toastErrPath -EventName 'hotkey:registered' -TimeoutMs $StartupObserveTimeoutMs
  if ($null -eq $hk2) { throw 'シナリオ 2: hotkey:registered を観測できませんでした' }
  # **登録の成否と VK 列を、既定のプロファイル側と同じく確かめる**（#1413）。見ずに進むと、登録の
  # 失敗は後の `egui_show:done` の待ちが切れる形で現れ、症状が原因から離れる。登録が失敗しうる経路と、
  # どれを実測したかは、上の終了待ちのコメントにある。
  if (-not $hk2.data.ok) {
    throw "シナリオ 2: アプリ内でホットキーの登録に失敗しました（modifier=$($hk2.data.modifier) key=$($hk2.data.key)）"
  }
  $vks2 = @($hk2.data.vks | ForEach-Object { [byte][int]$_ })
  if ($vks2.Count -lt 1) { throw 'シナリオ 2: hotkey:registered の VK 列が空です。注入するキーを決められません' }

  foreach ($round in 1..2) {
    # **presence ではなく increment で待つ**（#904）。round 2 の待ちが round 1 の行へ
    # 即座に一致して戻ると、round 1 の hide が効かなかった場合でも round 2 は可視のままの
    # ウィンドウをトグルし、`Wait-SnotraWindow` は `IsWindowVisible` しか見ないので通ってしまい、
    # #755/#801 が現れる局面を一度も観測しないまま緑になる。打鍵の前に件数を数え、
    # `件数 + 1` を待つことで自分が引き起こした新しい 1 件だけを待つ（`Invoke-AndWaitNextEvent`）。
    $showEvent = Invoke-AndWaitNextEvent -Path $toastErrPath -EventName 'egui_show:done' `
      -Action { Send-SnotraKeyChord -VirtualKeys $vks2 }
    if ($null -eq $showEvent) {
      throw "シナリオ 2: $round 回目の egui_show:done を観測できませんでした"
    }
    $hwnd2 = Wait-SnotraWindow -Title 'Snotra' -Process $toastProc -TimeoutMs 5000

    # **`egui_show:done` の payload の height を断言する**（#904）。DWM 実測（下）だけでは、
    # サンプリング区間中 `AppState.indexing` が真なら toast が 1 つも無くても bar+status の
    # 2 行で同じ高さになり得るため、単独では「toast が実際に出たか」の証拠にならない。
    # この値は DWM のようにスクリーン矩形を後から読むのではなく、本体がその show で
    # 適用した高さそのものとして報告する値であり、DPI 換算なしの論理 px である。
    if ($showEvent.data.height -ne $expectedShowHeightLogical) {
      $failures += ("toast ありの show #{0}: egui_show:done の height が bar+toast 2 行分（{1} 論理 px）ではありません（実測 {2}・#755）" -f `
        $round, $expectedShowHeightLogical, $showEvent.data.height)
      $scenario2Failed = $true
    }

    # **高さの実測（DWM 矩形）は 1 点で残す**——「`set_size` が OS へ実際に効いたか」を見る
    # 別の観点であり、捨てない。#801 の 1 フレームの伸びの検出は、上の payload 断言と下の
    # `egui_main:height_mismatch` 不在断言が担う。間隔を置いたサンプリング（`min -ne max`）を
    # 戻さない——#801 の過渡（約 16ms）は 100ms 間隔のポーリングでは原理的に観測できない。
    Start-Sleep -Milliseconds 300
    $size2 = Get-MainWindowDwmSize -Handle $hwnd2

    # 論理 px への換算は **config が幅を固定していることを較正点にする**（DPI API を別に読まない）。
    # seed の window_width は 600（New-SnotraVerificationProfile の既定）。
    $scale = $size2.W / 600.0
    $barPx = $expectedBarLogical * $scale

    # **片側の断言にする**——DWM 矩形には環境依存の数 px のずれが乗る（実測 +2px）。
    # 判別したいのは「バー 1 行（43 論理 px）」と「バー + toast（86 論理 px）」で、
    # 差は 43 論理 px ある。1.5 倍を閾値に置けば、ずれに影響されず両者を分けられる。
    if ($size2.H -lt 1.5 * $barPx) {
      $failures += ("toast ありの show #{0}: ウィンドウが toast 行を含む高さになっていない（DWM 高さ {1}px / バー 1 行 ≒ {2:N0}px・#755）" -f $round, $size2.H, $barPx)
      $scenario2Failed = $true
    }
    Write-Host ("toast ありの show #{0}: DWM {1}x{2}・payload height {3}（バー 1 行 ≒ {4:N0}px）" -f `
      $round, $size2.W, $size2.H, $showEvent.data.height, $barPx)

    $hideEvent = $null
    if ($round -lt 2) {
      $hideEvent = Invoke-AndWaitNextEvent -Path $toastErrPath -EventName 'egui_hide:done' `
        -Action { Send-KeyTap -VirtualKey $VK_ESCAPE }
      if ($null -eq $hideEvent) {
        throw "シナリオ 2: $round 回目の egui_hide:done を観測できませんでした"
      }
      Start-Sleep -Milliseconds 400
    } else {
      # 最終 round には次の hide が無いため、区間の終端を「ここまでの観測」にする。
      # #801 の不一致は表示直後の 1 フレームで起きるので、show 観測から DWM 実測までの
      # 経過で大半は足りるが、遅延到着分も拾えるよう軽く待ってから下の判定へ入る。
      Start-Sleep -Milliseconds 300
    }

    # 区間は「この round の egui_show:done の後、次の egui_hide:done（最終 round は
    # ここまでの観測）まで」（#904）。
    # **呼び出し側で `@()` に包む**——`Test-SnotraNoTraceEventInWindow` 内で `return @(...)` して
    # いても、関数境界を跨ぐと PowerShell は配列を要素ごとにパイプへ展開するため、一致 0 件の
    # とき `$mismatches` は空配列ではなく `$null` になる（`Set-StrictMode` 下で `.Count` が
    # 例外・実測）。このファイルの他の代入（`Wait-SnotraTraceCondition` の `$matched` 等）も
    # 同じ理由で呼び出し側 `@()` を徹底している。
    $seqArgs = @{ Path = $toastErrPath; AfterSeq = [long]$showEvent.seq }
    if ($null -ne $hideEvent) { $seqArgs['BeforeSeq'] = [long]$hideEvent.seq }

    $mismatches = @(Test-SnotraNoTraceEventInWindow @seqArgs -EventName 'egui_main:height_mismatch')
    if ($mismatches.Count -gt 0) {
      $failures += ("toast ありの show #{0}: 可視区間中に egui_main:height_mismatch が {1} 件出た（show_h={2} / frame_h={3}・#801）" -f `
        $round, $mismatches.Count, $mismatches[0].data.show_h, $mismatches[0].data.frame_h)
      $scenario2Failed = $true
    }

    # **show の位置決めの退行（#878）はここでしか見えない。** show はバー矩形を
    # OS へ書かずに導くので、導出が壊れてもウィンドウの実サイズは位置決めの後の `set_size` が
    # 決める（＝ DWM で測る幅・高さは正しいまま）し、位置のずれは可視中のクランプが次の
    # フレームで戻す。**発火しないことが正常である。**
    $rectMismatch = @(Test-SnotraNoTraceEventInWindow @seqArgs -EventName 'egui_main:bar_rect_mismatch')
    if ($rectMismatch.Count -gt 0) {
      $failures += ("toast ありの show #{0}: 可視区間中に egui_main:bar_rect_mismatch が {1} 件出た（show {2}x{3} / frame {4}x{5}・#878）" -f `
        $round, $rectMismatch.Count, $rectMismatch[0].data.show_w, $rectMismatch[0].data.show_h, $rectMismatch[0].data.frame_w, $rectMismatch[0].data.frame_h)
      $scenario2Failed = $true
    }
  }
} catch {
  Show-FailureEvidence -Path $toastErrPath -Proc $toastProc -Context "シナリオ 2 throw: $($_.Exception.Message)" `
    -LaunchedAt $toastLaunchedAt -PostMortemWaitMs $PostMortemWaitMs
  throw
} finally {
  if (-not $toastProc.HasExited) { Stop-Process -Id $toastProc.Id -Force }
}

# === 後段: env 到達の確認と、両シナリオの集計 ===

# --- 検証用プロファイルへの書き込み（env が届いたこと・#804）---
# **env が効いたことの肯定的証拠**（#804・不変条件 1）。効いていなければ本体は実 config を読み、
# 実プロファイルへ書くので、ここには seed した config.toml しか残らない。「env が届いていない」と
# 「検査対象が出なかった」を切り分けるのはこの 1 行である
# （`visual-check-colors.ps1` の `$generated` の判定と同型。実測で出るのは index.bin で、索引 0 件でも書かれる）。
$generated = @(Get-ChildItem -Path $profileDir -Filter '*.bin' -ErrorAction SilentlyContinue)
if ($generated.Count -eq 0) {
  $failures += "SNOTRA_CONFIG_DIR が効いていない: 検証用プロファイルに *.bin が 1 件も生成されていません ($profileFull)"
} else {
  Write-Host "プロファイルへの書き込みを確認: $($generated.Name -join ', ')（SNOTRA_CONFIG_DIR は効いています）"
}

if ($failures.Count -gt 0) {
  Write-Host ""
  Write-Host "egui smoke failed:" -ForegroundColor Red
  foreach ($f in $failures) {
    Write-Host " - $f" -ForegroundColor Red
  }
  # 証拠の出力は throw 経路と同じ関数へ寄せる（片方だけ計装される状態に戻さないため）。
  # ここへ来る時点で finally が既にプロセスを終了させているので、生死は判定材料にならない
  # ——$null を渡してその旨を明示する（誤った手掛かりを出さない）。
  # ここへ来る時点でプロセスは終了済みゆえ事後観測はしない（生存が前提の測定である）。
  #
  # **シナリオ 2 の失敗も含むなら、その trace ログでも証拠を出す**（#904）。
  # シナリオ 2 の高さ断言は throw ではなく $failures を通るため、シナリオ 2 自身の catch
  # （$toastErrPath を渡す）を経由せずここまで来る。ここで $errPath だけを見ると、
  # シナリオ 2 の失敗（本検出器が主眼とする経路）に対して無関係なシナリオ 1 のログを
  # 指してしまう。$scenario2Failed が立っているときは両方の証拠を出す
  # （シナリオ 1 側の既存出力は変えない）。
  if ($scenario2Failed) {
    Show-FailureEvidence -Path $toastErrPath -Proc $null -Context "検査項目の不合格（シナリオ 2: toast あり）" -LaunchedAt $toastLaunchedAt
  }
  Show-FailureEvidence -Path $errPath -Proc $null -Context "検査項目の不合格" -LaunchedAt $launchedAt
  exit 1
}

Write-Host ""
if (-not $resultsChecked) {
  # **到達不能な経路である**（#804）——`$ResultsQuery` は起動前の guard で非空が保証され、
  # 失敗 0 件でここまで来たなら results 検査は走っている。それでも到達したら「検査が走らない
  # まま緑」であり、それは #686 が塞いだ当の黙って失敗する経路なので、黄色い NOTE ではなく赤で落とす。
  Write-Host "egui smoke failed: results 検査が走らないまま合格しかけました（到達不能なはずの経路）。" -ForegroundColor Red
  exit 1
}
Write-Host "egui smoke passed (show/hide + results show/hide observed, Ctrl+H typed no character, key held across focus gain typed no character, SendInput Unicode and posted WM_CHAR each entered once, webview delta 0)." -ForegroundColor Green
