BeforeAll {
    $modulePath = Join-Path $PSScriptRoot 'SnotraSmoke.psm1'
    Import-Module $modulePath -Force

    # **偽プロセス（#872）。`Stop-SnotraProcessAndWait` を通る経路すべてが使う。**
    # ヘルパは実プロセスを要求せずメンバだけを見る形にしてあるので、これで全経路を測れる
    # （引数へ `[System.Diagnostics.Process]` を付けると `Id` が ReadOnly ゆえ束縛で落ちる・実測）。
    # `Set-StrictMode -Version Latest` の下では、メンバを持たない偽物はメンバアクセスで落ちる。
    # **ファイル先頭に置くのは、`Resolve-SnotraExistingProcess` の Describe からも使うためである。**
    function New-FakeProcess {
        param(
            [bool]$HasExited = $false,
            [bool]$WaitResult = $true,
            [switch]$WaitThrows,
            [int]$Id = 123
        )
        $fake = [pscustomobject]@{ Id = $Id }
        $fake | Add-Member -MemberType NoteProperty -Name HasExited -Value $HasExited
        $waitResult = $WaitResult
        $throws = [bool]$WaitThrows
        $method = {
            param($ms)
            if ($throws) { throw 'Access is denied' }
            return $waitResult
        }.GetNewClosure()
        $fake | Add-Member -MemberType ScriptMethod -Name WaitForExit -Value $method
        return $fake
    }
}

BeforeDiscovery {
    Import-Module (Join-Path $PSScriptRoot 'SnotraSmoke.psm1') -Force
    # 画面がロックされていると Integration は**環境の都合で**落ちる（前面を奪えず打鍵が届かず、
    # キャプチャはロック画面を返す・#866）。それを「赤」で残すと、実装の欠陥と区別できない。
    # **確定してロック中のときだけ** skip し、判定不能なら従来どおり実行する（fail-open——
    # 判定できないことを理由に検査を止めない）。
    $sessionLocked = $false
    try {
        $lockState = Get-SnotraSessionLockState
        $sessionLocked = $lockState.Locked
        Write-Host "[#866] セッションのロック状態: Locked=$($lockState.Locked) SessionFlags=$($lockState.SessionFlags) SessionId=$($lockState.SessionId)"
    } catch {
        Write-Host "[#866] セッションのロック状態: 判定不能（$($_.Exception.Message)）— Integration は実行する"
    }

    # 既定 ExePath の検査の母集団（#1293）。**discovery 相で作る**——`-ForEach` は discovery で展開されるので、
    # BeforeAll で作った値は届かない。母集団の意味と適用範囲は当該 Describe のヘッダが正本。
    # `-Filter '*.ps1'` は Win32 の照合で `.ps1xml` にも当たりうるので、拡張子で絞る。
    $harnessCodeLines = @{}
    foreach ($script in Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot '..') -File | Where-Object Extension -eq '.ps1') {
        $harnessCodeLines[$script.Name] = @(Get-Content -LiteralPath $script.FullName | Where-Object { $_ -notmatch '^\s*#' })
    }
    $exePathHarnesses = @($harnessCodeLines.Keys | Where-Object { $harnessCodeLines[$_] -match '^\s*\[string\]\s*\$ExePath\s*=' } | Sort-Object)
    $exePathMentions = @($harnessCodeLines.Keys | Where-Object { $harnessCodeLines[$_] -match '\$ExePath\b' } | Sort-Object)

    # PositionalBinding の検査の母集団（#1296）。**`package.json` の scripts から導く**——npm が `--` を
    # 落とす経路を通るのは、npm script の入口だけである。意味と適用範囲は当該 Describe のヘッダが正本。
    $packageJson = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../../package.json') -Raw | ConvertFrom-Json
    $npmEntryScripts = @(
        $packageJson.scripts.PSObject.Properties.Value |
            ForEach-Object { [regex]::Matches($_, '-File\s+scripts/(\S+\.ps1)') } |
            ForEach-Object { $_.Groups[1].Value } |
            Sort-Object -Unique
    )
}

Describe 'New-SnotraVerificationProfile' {
    It '共通セクションと呼び出し側固有の節を持つ seed を作り、古い成果物を除く' {
        $profile = Join-Path $TestDrive 'profile'
        New-Item -ItemType Directory -Force -Path $profile | Out-Null
        Set-Content -Path (Join-Path $profile 'config.toml.bak') -Value 'stale'
        Set-Content -Path (Join-Path $profile 'index.bin') -Value 'stale'

        $created = New-SnotraVerificationProfile -ProfileDir $profile `
            -GeneralSection 'show_on_startup = true' `
            -PathEntries @'
[[paths.scan]]
path = "C:/fixture"
extensions = [".exe"]
include_folders = false
'@

        $toml = Get-Content -Raw $created.ConfigPath
        $toml | Should -Match '(?m)^\[hotkey\]\r?$'
        $toml | Should -Match '(?m)^\[appearance\]\r?$'
        $toml | Should -Match '(?m)^\[general\]\r?$'
        $toml | Should -Match '(?m)^\[paths\]\r?$'
        $toml | Should -Match '(?m)^\[\[paths\.scan\]\]\r?$'
        Test-Path (Join-Path $profile 'config.toml.bak') | Should -BeFalse
        @(Get-ChildItem -Path $profile -Filter '*.bin').Count | Should -Be 0
        [IO.Path]::IsPathRooted($created.FullPath) | Should -BeTrue
    }

    It '既定ホットキーは実プロファイルの既定 Alt+Q と違う Alt+F12 にする（普段使いの Snotra と並走しても登録が衝突しない・#1306）' {
        # 値の正本は snotra-core/src/hotkey.rs の ISOLATED_PROFILE_HOTKEY_*（分離プロファイルの既定）。
        $created = New-SnotraVerificationProfile -ProfileDir (Join-Path $TestDrive 'hotkey-default')

        $toml = Get-Content -Raw $created.ConfigPath
        $toml | Should -Match '(?m)^modifier = "Alt"\r?$'
        $toml | Should -Match '(?m)^key = "F12"\r?$'
    }

    It 'auto_update を既定で disabled にする（省略すると実ネットワークの更新チェックが走る・#755/#801 是正）' {
        # GeneralConfig.auto_update の既定は Full（snotra-core/src/config.rs の #[default]）。
        # 検証用プロファイルがこれを踏まないことをここで固定する。
        $created = New-SnotraVerificationProfile -ProfileDir (Join-Path $TestDrive 'auto-update-default')

        (Get-Content -Raw $created.ConfigPath) | Should -Match '(?m)^auto_update = "disabled"\r?$'
    }

    It 'AdditionalSections に [general] を書くと重複テーブルとして throw する' {
        { New-SnotraVerificationProfile -ProfileDir (Join-Path $TestDrive 'general-conflict') `
            -AdditionalSections "[general]`nshow_on_startup = true" } | Should -Throw '*general*'
    }

    It 'ShowIcons を TOML の真偽値として書く（既定は true・$false で無効化できる）' {
        # このノブが黙って効かなくなると、検査は緑のまま runner への要求だけが戻る（#872）。
        # PowerShell の $true は "True" へ補間されるため、TOML として読めるかを直接見る。
        $on = New-SnotraVerificationProfile -ProfileDir (Join-Path $TestDrive 'icons-on')
        $off = New-SnotraVerificationProfile -ProfileDir (Join-Path $TestDrive 'icons-off') -ShowIcons $false

        (Get-Content -Raw $on.ConfigPath) | Should -Match '(?m)^show_icons = true\r?$'
        (Get-Content -Raw $off.ConfigPath) | Should -Match '(?m)^show_icons = false\r?$'
    }
}

Describe 'Invoke-SnotraEnvironment' {
    It '正常終了後に既存値と未設定状態を復元する' {
        $env:SNOTRA_PESTER_EXISTING = 'before'
        Remove-Item Env:SNOTRA_PESTER_MISSING -ErrorAction SilentlyContinue

        $seen = Invoke-SnotraEnvironment -Variables @{
            SNOTRA_PESTER_EXISTING = 'during'
            SNOTRA_PESTER_MISSING = 'temporary'
        } -ScriptBlock {
            "$env:SNOTRA_PESTER_EXISTING/$env:SNOTRA_PESTER_MISSING"
        }

        $seen | Should -Be 'during/temporary'
        $env:SNOTRA_PESTER_EXISTING | Should -Be 'before'
        Test-Path Env:SNOTRA_PESTER_MISSING | Should -BeFalse
    }

    It '処理が例外でも環境変数を復元する' {
        $env:SNOTRA_PESTER_EXISTING = 'before'

        { Invoke-SnotraEnvironment -Variables @{ SNOTRA_PESTER_EXISTING = 'during' } -ScriptBlock {
            throw 'injected failure'
        } } | Should -Throw '*injected failure*'

        $env:SNOTRA_PESTER_EXISTING | Should -Be 'before'
    }
}

Describe 'Start-SnotraProcess' {
    It '起動自体が失敗しても config/trace 環境変数を元へ戻す' {
        $savedConfigExists = Test-Path Env:SNOTRA_CONFIG_DIR
        $savedTraceExists = Test-Path Env:SNOTRA_TRACE
        $savedConfig = $env:SNOTRA_CONFIG_DIR
        $savedTrace = $env:SNOTRA_TRACE
        try {
            $env:SNOTRA_CONFIG_DIR = 'caller-profile'
            Remove-Item Env:SNOTRA_TRACE -ErrorAction SilentlyContinue
            Mock -ModuleName SnotraSmoke Start-Process { throw 'injected launch failure' }

            { Start-SnotraProcess -ConfigDir 'temporary-profile' -Trace -FilePath 'missing.exe' } |
                Should -Throw '*injected launch failure*'

            $env:SNOTRA_CONFIG_DIR | Should -Be 'caller-profile'
            Test-Path Env:SNOTRA_TRACE | Should -BeFalse
        } finally {
            if ($savedConfigExists) { $env:SNOTRA_CONFIG_DIR = $savedConfig } else { Remove-Item Env:SNOTRA_CONFIG_DIR -ErrorAction SilentlyContinue }
            if ($savedTraceExists) { $env:SNOTRA_TRACE = $savedTrace } else { Remove-Item Env:SNOTRA_TRACE -ErrorAction SilentlyContinue }
        }
    }

    It 'コンソールウィンドウを見せずに起動する（debug ビルドが前面を奪うのを防ぐ）' {
        # 回帰テスト: #872 現れ方 1（機序は `Start-SnotraProcess` のコメントが正本）。
        # **通った実行では発火しない**ため、この不変条件はここでしか観測されない。
        Mock -ModuleName SnotraSmoke Start-Process { }

        Start-SnotraProcess -ConfigDir 'p' -FilePath 'x.exe' -StandardErrorPath 'e.txt'

        Should -Invoke -ModuleName SnotraSmoke Start-Process -Times 1 -ParameterFilter {
            $WindowStyle -eq 'Hidden'
        }
    }

    It 'NoNewWindow のときは WindowStyle を渡さない（Start-Process の排他な引数）' {
        # 回帰テスト: #872（排他の理由は `Start-SnotraProcess` のコメントが正本）。
        Mock -ModuleName SnotraSmoke Start-Process { }

        Start-SnotraProcess -ConfigDir 'p' -FilePath 'x.exe' -NoNewWindow

        Should -Invoke -ModuleName SnotraSmoke Start-Process -Times 1 -ParameterFilter {
            $NoNewWindow -eq $true -and $null -eq $WindowStyle
        }
    }
}

Describe 'Resolve-SnotraCargoExecutable' {
    It 'CARGO_TARGET_DIR を設定したとき metadata の target_directory から debug 本体を導く' {
        $repositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
        $customTarget = Join-Path $TestDrive 'custom-cargo-target'

        $resolved = Invoke-SnotraEnvironment -Variables @{ CARGO_TARGET_DIR = $customTarget } -ScriptBlock {
            Resolve-SnotraCargoExecutable -RepositoryRoot $repositoryRoot
        }

        $resolved | Should -Be (Join-Path $customTarget 'debug/snotra.exe')
    }

    It '相対値の CARGO_TARGET_DIR でも RepositoryRoot を起点に解決する（cwd に依存しない・#1179）' {
        # 上の It は**絶対値**を渡すので cwd の影響を受けない。ここが守るのは相対値の分岐である
        # ——cargo は相対の CARGO_TARGET_DIR を manifest ではなく**自プロセスの cwd** から解決するため、
        # cwd を固定しないと「worktree を指したつもりでメイン作業コピーの target」を返す（#1179 実測）。
        $repositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
        $elsewhere = Join-Path $TestDrive 'elsewhere'
        New-Item -ItemType Directory -Force -Path $elsewhere | Out-Null

        Push-Location -LiteralPath $elsewhere
        try {
            $resolved = Invoke-SnotraEnvironment -Variables @{ CARGO_TARGET_DIR = 'relative-target' } -ScriptBlock {
                Resolve-SnotraCargoExecutable -RepositoryRoot $repositoryRoot
            }
        } finally {
            Pop-Location
        }

        # 期待値は**実装と同じ Join-Path の重ね方**で組む（文字列連結で組むと区切りが静かにずれる）。
        $resolved | Should -Be (Join-Path (Join-Path $repositoryRoot 'relative-target') 'debug/snotra.exe')
    }
}

Describe 'Get-SnotraRecordedExePath（#1293 公開される記録のパス）' {
    BeforeAll {
        $repositoryRoot = Join-Path $TestDrive 'repo'
    }

    It 'リポジトリの下の絶対パスはリポジトリ相対になる' {
        Get-SnotraRecordedExePath -ExePath (Join-Path $repositoryRoot 'target/debug/snotra.exe') -RepositoryRoot $repositoryRoot |
            Should -Be (Join-Path 'target' (Join-Path 'debug' 'snotra.exe'))
    }

    It '前方一致するだけの兄弟ディレクトリはリポジトリの外として扱い、そのまま返す' {
        $sibling = Join-Path "${repositoryRoot}2" 'snotra.exe'
        Get-SnotraRecordedExePath -ExePath $sibling -RepositoryRoot $repositoryRoot | Should -Be $sibling
    }

    It 'リポジトリの外の絶対パスはそのまま返す（明示された値）' {
        $outside = Join-Path $TestDrive 'elsewhere/snotra.exe'
        Get-SnotraRecordedExePath -ExePath $outside -RepositoryRoot $repositoryRoot | Should -Be $outside
    }

    It '相対パスはそのまま返す（明示された値で、cwd 相対の意味を変えない）' {
        Get-SnotraRecordedExePath -ExePath 'target/debug/snotra.exe' -RepositoryRoot $repositoryRoot | Should -Be 'target/debug/snotra.exe'
    }

    It '空なら $null を返す' {
        # `Should -BeNullOrEmpty` は空文字も通すので使わない（空文字をそのまま返す実装で緑になった・実測）。
        $recorded = Get-SnotraRecordedExePath -ExePath '' -RepositoryRoot $repositoryRoot
        $null -eq $recorded | Should -BeTrue -Because "呼び出し側は `$null を見て「未起動」と書く"
    }
}

Describe '起動ハーネスの既定 ExePath はスクリプトの住むコピーから導かれる' {
    # **この性質を守る検査が他に無い**（#1179 で実測）。`$repoRoot` の導出を cwd 起点へ戻すと、
    # Pester も vitest も smoke 自身も**緑のまま** #1179 の欠陥（別の作業コピーを黙って測る）が
    # 復活する。ハーネス自身を起動して確かめるには本体のビルドと実起動が要るので、ここは
    # **ソースの形で縛る**。
    #
    # **守るのは「既定の分岐が導出を通ること」であって、`$ExePath` の最終値ではない。** 入口
    # （`param()` の既定が空リテラル）・導出（`$PSScriptRoot` 起点）・使用点（それを渡す）の 3 点を
    # それぞれ 1 つずつ見る。3 点とも独立に必要であることは、片方だけ壊す変異が検出されないことで測った。
    #
    # **これは下限の主張である——覆うのは各点の代表的な書き方だけで、同義の別構文は対象外。**
    # `Set-Variable` で値を差し替える形、`$ExePath` を導出の**後で**上書きする形は通る（実測）。
    # ソースの形を見る述語の原理的な天井であり、`Should` を足しても「その形以外」が残り続けるので
    # ここで止める。実行時の最終値を追うにはハーネス自身を起動する検査が要り、別の費用の話になる。
    # 導出式の中身とプロファイルの置き場も同じく外。
    #
    # **対象は手で並べず、宣言から導く**（#1293・導出は `BeforeDiscovery`）。かつては resolver の
    # 呼び出し元を手で並べており、直書きの既定を持ち resolver を呼ばないスクリプトは原理的に候補へ
    # 入らなかった——#1292 の `smoke-egui.ps1` がこの形で #1179 の修正から外れた。直し損ねたものを
    # 母集団に入れるには、**直した後の形ではなく、性質を持ちうる側**（既定つきの `$ExePath` の宣言）から取る。
    #
    # **導出と述語 (1) は同じ正規表現なので、盲点を共有する**（型無し・属性の前置・1 行の `param(...)` は
    # どちらにも当たらない）。それを下の補集合の It が受け止める: `$ExePath` を語るスクリプトは、母集団か
    # 理由つきの許可リストのどちらかに入らなければ赤になる（既知の対象を名指すだけのカナリアでは、
    # 名指したもの以外が導出から脱落しても緑のまま）。**導出が 0 件なら Pester がコンテナごと
    # 失敗させる**（空の `-ForEach` は既定で discovery エラー・実測）ので、件数の検査は置かない。
    #
    # **導出を共有 module へ寄せ、`$repoRoot` を module 自身に導かせる形は採らない**（#1371）。複製への
    # 変異注入で測ると、`bench-startup.ps1`（`$ProfileDir`）・`visual-input-metrics.ps1`（`$outDir`）は
    # `$repoRoot` を本体のパス以外にも使うので行が消えず、cwd 起点への変異が害を保ったまま緑になった
    # （`smoke-startup.ps1` もいまは `Resolve-SnotraCargoTargetDirectory` へ渡す）。加えて自己導出は
    # import のパスと起点を結び付けるので、import 行の滑りが、この述語の読まない新しい死角になる。
    #
    # **適用範囲の外**（どれも、この Describe には映らない）:
    # - `scripts/` 直下以外の `.ps1`。再帰にすると、補集合の検査でこのファイル自身が `$ExePath` を語る側に
    #   当たり、許可リストへ自分を足すことになる（実測）。起動ハーネスは `package.json` から呼ばれる直下の入口である
    # - `$ExePath` 以外の名前で本体のパスを持つ形（`-Exe` への改名を含む）。語が消えると補集合の検査にも映らない
    # - `<# #>` のブロックコメント。コメントの除外は行頭の `#` しか見ないので、ヘルプの中に関数名や
    #   行頭の `$repoRoot =` を書くと述語 (2)(3) が数える
    #
    # **`-ForEach` で渡す**（素の `foreach` を使わない）。Pester は discovery と run が別相で、
    # 素のループ変数はテスト**名**には展開されるのに `It` の本体では未設定になる——**壊れているのに
    # 正しくパラメータ化されて見える**（実測: `The variable '$harnessName' cannot be retrieved`）。
    It '<_> の既定 ExePath は param から導出へ通り、repoRoot はスクリプト自身の位置から来る（#1179）' -ForEach $exePathHarnesses {
        # コメント行は除く——除かないと「関数名に触れたコメントを 1 行足す」だけで赤くなり、
        # しかも文言が事実に反する（実測）。
        $harnessLines = @(Get-Content -LiteralPath (Join-Path $PSScriptRoot "../$_") | Where-Object { $_ -notmatch '^\s*#' })

        # (1) 入口——`param()` の既定が空でなければ、導出は一度も走らない。
        # **「空リテラルが在る」ことを見る**（「`=` の右が空」ではない）——後者だと行継続で折って
        # 次行へ直書きする形が検出されず、しかも cwd がスクリプトと同じコピーでも症状が出る（実測）。
        $paramDefaults = @($harnessLines | Where-Object { $_ -match '^\s*\[string\]\s*\$ExePath\s*=' })
        $paramDefaults.Count | Should -Be 1 -Because "param() の ExePath 宣言が 1 行だけ在ること"
        # **末尾のカンマと行末コメントを先に剥がしてから明示比較する**——正規表現へ畳むと
        # PowerShell のバッククォートと正規表現のバックスラッシュが同じ位置で重なり、
        # 将来の編集でエスケープ 1 つの付け忘れが判定を静かに変える。
        $defaultValue = ((($paramDefaults[0] -split '=', 2)[1]) -replace '\s*,?\s*(#.*)?$', '').Trim()
        $defaultValue | Should -BeIn @("''", '""', '$null') -Because "既定を空リテラルにして導出へ委ねること（パスを直書きすると導出が走らず #1179 が復活する）"

        # (2) 導出
        $assignments = @($harnessLines | Where-Object { $_ -match '^\s*\$repoRoot\s*=' })
        $assignments.Count | Should -Be 1 -Because "repoRoot の導出が 2 か所に散ると片方だけ退行する"
        $assignments[0] | Should -Match '\$PSScriptRoot' -Because "導出を 1 行で `$PSScriptRoot から書くこと（cwd 起点にすると #1179 が緑のまま復活する）"

        # (3) 使用点——導出しても渡さなければ意味が無い。**件数を縛らず、全件へ課す**
        # （「ちょうど 1 件」は誤検出を生むだけで、2 件になったとき何が壊れるかを言えない）。
        $calls = @($harnessLines | Where-Object { $_ -match 'Resolve-SnotraCargoExecutable' })
        # この件数検査が受け止めるのは「呼び出しを全部消す」形だけである（消せばハーネス自身が
        # 即赤になるので、実質は `foreach` が空で黙るのを防ぐ保険）。
        $calls.Count | Should -BeGreaterThan 0 -Because "導出の呼び出しが 1 つも無くなっていないこと"
        foreach ($call in $calls) {
            # `-RepositoryRoot:$repoRoot` のコロン記法も正当なので両方受ける。
            $call | Should -Match '-RepositoryRoot[:\s]\s*\$repoRoot' -Because "導出した repoRoot をそのまま渡すこと（別の値を渡すと #1179 が緑のまま復活する）"
        }
    }

    # 上の It の母集団から漏れたものを拾う（#1293）。**同じ導出の結果を受け取る**——ここで正規表現を
    # 書き直すと、片方だけ直したときに食い違う。
    It '$ExePath を語る直下のスクリプトは、上の母集団か理由つきの許可リストに入る（#1293）' -ForEach @(
        @{ Harnesses = $exePathHarnesses; Mentions = $exePathMentions }
    ) {
        $allowed = @{
            'run-pester.ps1' = '既定を持たない明示 override 専用（既定の分岐が無いので導出する対象が無い）'
        }
        $unexplained = @($Mentions | Where-Object { $_ -notin $Harnesses -and -not $allowed.ContainsKey($_) })
        $unexplained | Should -BeNullOrEmpty -Because "既定つきの宣言として母集団に入らないのに `$ExePath を語るスクリプトは、宣言の書き方が導出から漏れたか、直書きの別経路を持つ（許可するなら理由を書く）"
        foreach ($name in $allowed.Keys) {
            $name | Should -BeIn $Mentions -Because "許可した '$name' が `$ExePath を語らなくなったなら、許可を消すこと（古い許可は次の漏れを隠す）"
        }
    }
}

Describe 'npm script の入口は PositionalBinding = $false で位置引数を拒む（#1296）' {
    # **守る退行**: PowerShell で `npm run x -- -Opt v` の `--` が npm.ps1 の経路で消えると、`-Opt` を
    # npm が吸い、値 `v` だけが `param()` の先頭へ**黙って**位置束縛される（#1296 では
    # `smoke:manual -- -Only 1` の `1` が `$ExePath` になった）。`[CmdletBinding(PositionalBinding = $false)]`
    # があれば、PowerShell 自身が束縛の段で止める（`-File` で exit 1・本体は走らない）。
    #
    # **適用範囲の外**: スイッチ単独（`-PostToPr` 等）を npm が吸う形は、値が残らないのでスクリプトからは
    # 見えない——文書の規則（`--` を落とさない呼び方）が残る理由である。母集団は `package.json` の
    # `-File scripts/*.ps1` だけで、workflow や他のスクリプトからだけ呼ばれる `.ps1` は載らない。
    #
    # **形（ソース）と効果（束縛）を分けて見る。** 形の It だけでは、書いた属性が実際に束縛を止めるかを
    # 言えない。効果の It だけでは、位置束縛できる param を 1 つも持たない入口（`[switch]` だけの
    # `prepare-sidecar.ps1`）で `PositionalBinding` だけが消えた形（`[CmdletBinding()]`）が緑になる——
    # advanced script は余った引数を拒むので、今は止まるが、値を取る param を足した瞬間に位置で受ける（実測）。
    # 効果の It はスクリプト本体を走らせない——`param()` を抜き出して空の本体へ移した複製を起動する
    # （本体は snotra を起動しうる）。
    BeforeAll {
        function Get-SnotraEntryParamBlock {
            param([string]$ScriptName)
            $path = Join-Path $PSScriptRoot "../$ScriptName"
            $parseErrors = $null
            $ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$parseErrors)
            $parseErrors | Should -BeNullOrEmpty -Because "$ScriptName が構文として読めること"
            $ast.ParamBlock | Should -Not -BeNullOrEmpty -Because "$ScriptName がスクリプト水準の param() を持つこと"
            return $ast.ParamBlock
        }

        # 抜き出した属性と param() だけを持ち、本体は目印（または `-Body`）だけの複製を作る。
        # `ParamBlockAst.Extent` は属性を含まない（実測）ので、属性を前に足す。
        function New-SnotraParamOnlyCopy {
            param([string]$ScriptName, [string]$Body = "'BODY-RAN'")
            $paramBlock = Get-SnotraEntryParamBlock -ScriptName $ScriptName
            $attributes = @($paramBlock.Attributes | ForEach-Object { $_.Extent.Text })
            $copyPath = Join-Path $TestDrive "param-only-$ScriptName"
            (@($attributes) + $paramBlock.Extent.Text + $Body + 'exit 0') -join "`n" |
                Set-Content -LiteralPath $copyPath -Encoding utf8
            return $copyPath
        }
    }

    It '<_> の param() に [CmdletBinding(PositionalBinding = $false)] があり、Position= を明示した param が無い' -ForEach $npmEntryScripts {
        $paramBlock = Get-SnotraEntryParamBlock -ScriptName $_

        $bindings = @($paramBlock.Attributes | Where-Object { $_.TypeName.Name -eq 'CmdletBinding' })
        $bindings.Count | Should -Be 1 -Because "param() に CmdletBinding が 1 つ付いていること"
        $positional = @($bindings[0].NamedArguments | Where-Object ArgumentName -eq 'PositionalBinding')
        $positional.Count | Should -Be 1 -Because "PositionalBinding を明示すること（既定は位置束縛を許す）"
        $positional[0].Argument.Extent.Text | Should -Be '$false' -Because "位置束縛を切る値は `$false"

        # `Position=` を明示した param は PositionalBinding = $false の下でも位置で束縛される。
        $explicitPositions = @(
            $paramBlock.Parameters | ForEach-Object { $_.Attributes } |
                Where-Object { $_ -is [System.Management.Automation.Language.AttributeAst] -and $_.TypeName.Name -eq 'Parameter' } |
                ForEach-Object { $_.NamedArguments } |
                Where-Object ArgumentName -eq 'Position'
        )
        $explicitPositions | Should -BeNullOrEmpty -Because "Position= は属性の効果を param 単位で打ち消す"
    }

    It '<_> の param() は位置引数を束縛の段で拒み、本体へ進まない' -ForEach $npmEntryScripts {
        $copyPath = New-SnotraParamOnlyCopy -ScriptName $_

        # 理由まで見る（#1319）——本体の例外や別の束縛エラーでも「投げた」にはなる。ErrorId は言語に依らない
        # （メッセージは UI カルチャで訳される・ja-JP で実測）。
        $err = { & $copyPath '1' } | Should -Throw -PassThru
        $err.FullyQualifiedErrorId | Should -BeLike 'PositionalParameterNotFound,*'
    }

    It 'npm の経路（pwsh -File）でも、位置引数は exit 1 で止まり本体の出力が出ない（#1296 の manual-smoke.ps1）' {
        $copyPath = New-SnotraParamOnlyCopy -ScriptName 'manual-smoke.ps1'

        $output = @(& pwsh -NoProfile -File $copyPath '1' 2>&1 | ForEach-Object { "$_" })
        $exitCode = $LASTEXITCODE

        $exitCode | Should -Not -Be 0 -Because "位置引数で黙って先へ進まないこと（出力: $($output -join ' | ')）"
        $output | Should -Not -Contain 'BODY-RAN' -Because "束縛の段で止まり、本体へ進まないこと"
    }

    # **守る退行（#1429）**: `-Only` の束縛から id 列までを npm の経路（`pwsh -File`）で通す。純関数の
    # Describe だけでは、param の型を `[int[]]` に戻しても緑のままになる——化けるのは束縛の段だからである
    # （`'2,5,10'` → `2510`、`'1,3'` → 実在の項目 `13`）。argv は npm が渡す形そのもの: Bash からは
    # カンマのまま、PowerShell からは npm.ps1 を経て空白区切りの 1 文字列で届く（2026-11-15 実測）。
    It 'manual-smoke.ps1 の -Only は npm の経路で argv <Argv> を id 列 <Expected> として受ける（#1429）' -ForEach @(
        @{ Argv = '2,5,10'; Expected = '2,5,10' }
        @{ Argv = '2 5 10'; Expected = '2,5,10' }
        @{ Argv = '1,3'; Expected = '1,3' }
    ) {
        $modulePath = (Join-Path $PSScriptRoot 'SnotraSmoke.psm1').Replace("'", "''")
        $body = "Import-Module '$modulePath' -Force`n`$items = @(1..13 | ForEach-Object { @{ id = `$_ } })`n(Select-SnotraSmokeItems -Items `$items -Only `$Only | ForEach-Object { `$_.id }) -join ','"
        $copyPath = New-SnotraParamOnlyCopy -ScriptName 'manual-smoke.ps1' -Body $body

        $output = @(& pwsh -NoProfile -File $copyPath -Only $Argv 2>&1 | ForEach-Object { "$_" })

        $LASTEXITCODE | Should -Be 0 -Because "束縛と変換が通ること（出力: $($output -join ' | ')）"
        $output | Should -Be @($Expected)
    }
}

Describe 'ConvertTo-SnotraSmokeItemIds（#1429 -Only の番号列）' {
    It '<Value> を id 列 <Expected> に変換する' -ForEach @(
        @{ Value = @('2,5,10'); Expected = '2,5,10' }
        @{ Value = @('2 5 10'); Expected = '2,5,10' }
        @{ Value = @('2', '5', '10'); Expected = '2,5,10' }
        @{ Value = @('1,3'); Expected = '1,3' }
        @{ Value = @('2,,5,'); Expected = '2,5' }
        @{ Value = @(' 2 , 5 '); Expected = '2,5' }
        @{ Value = @('5,2,5'); Expected = '5,2' }
        @{ Value = @('02'); Expected = '2' }
        @{ Value = @('13'); Expected = '13' }
    ) {
        $result = ConvertTo-SnotraSmokeItemIds -Value $Value -ValidIds (1..13)

        $result.GetType().Name | Should -Be 'Int32[]' -Because '1 件でも配列で返すこと（呼び出し側は -contains で読む）'
        ($result -join ',') | Should -Be $Expected
    }

    # **`[int]` キャストに検証を任せない**: `2.5`→2・`0x10`→16・`1e1`→10・`-1`→-1 を黙って通す（2026-11-15 実測）。
    # `\d` は全角数字に当たるので使えない。理由ごとにメッセージまで見る（`.claude/rules/safety-nets.md`）。
    It '<Value> は番号として読めないので throw する' -ForEach @(
        @{ Value = '2.5' }
        @{ Value = '0x10' }
        @{ Value = '1e1' }
        @{ Value = '-1' }
        @{ Value = 'abc' }
        @{ Value = '１' }
    ) {
        { ConvertTo-SnotraSmokeItemIds -Value @("2,$Value") -ValidIds (1..13) } |
            Should -Throw -ExpectedMessage "*'$Value' は番号として読めません*"
    }

    It '桁あふれは throw する' {
        { ConvertTo-SnotraSmokeItemIds -Value @('99999999999') -ValidIds (1..13) } |
            Should -Throw -ExpectedMessage "*'99999999999' は大きすぎます*"
    }

    It '番号が 1 つも無い <Label> は throw する（全件実施と読まない）' -ForEach @(
        @{ Label = '空文字'; Value = @('') }
        @{ Label = '区切りだけ'; Value = @(', ') }
        @{ Label = '空の配列'; Value = @() }
    ) {
        { ConvertTo-SnotraSmokeItemIds -Value $Value -ValidIds (1..13) } |
            Should -Throw -ExpectedMessage '*番号が 1 つもありません*'
    }

    It '有効な id に無い番号が 1 つでもあれば、一致しない番号と有効な id を示して throw する' {
        { ConvertTo-SnotraSmokeItemIds -Value @('2,99') -ValidIds (1..13) } |
            Should -Throw -ExpectedMessage '*99 に一致する項目がありません*1, 2, 3*13*'
    }
}

Describe 'Select-SnotraSmokeItems（#1429 -Only による項目の絞り込み）' {
    BeforeAll {
        $items = @(1..13 | ForEach-Object { @{ id = $_; title = "item $_" } })
    }

    It '<Only> で指定した項目だけを、項目の順に返す' -ForEach @(
        @{ Only = @('2,5,10'); Expected = '2,5,10' }
        @{ Only = @('2 5 10'); Expected = '2,5,10' }
        @{ Only = @('10,2'); Expected = '2,10' }
        @{ Only = @('13'); Expected = '13' }
    ) {
        $selected = Select-SnotraSmokeItems -Items $items -Only $Only

        ($selected | ForEach-Object { $_.id }) -join ',' | Should -Be $Expected
        $selected[0].title | Should -Be "item $(($Expected -split ',')[0])" -Because '項目そのもの（id 以外のキーを含む）を返すこと'
    }

    It '有効な id は項目から導く（項目に無い番号は throw）' {
        { Select-SnotraSmokeItems -Items $items[0..2] -Only @('4') } |
            Should -Throw -ExpectedMessage '*4 に一致する項目がありません*1, 2, 3*'
    }
}

Describe 'Read-SnotraTraceEvents' {
    It 'trace 以外と壊れた JSON を除き、有効なイベントを順番どおり返す' {
        $tracePath = Join-Path $TestDrive 'trace.log'
        @(
            'noise'
            '[trace] {broken'
            '[trace] {"seq":1,"event":"one","data":{"ok":true}}'
            '[trace] {"seq":2,"event":"two","data":{"value":42}}'
        ) | Set-Content $tracePath

        $events = @(Read-SnotraTraceEvents -Path $tracePath)
        $events.Count | Should -Be 2
        $events[0].event | Should -Be 'one'
        $events[1].data.value | Should -Be 42
    }
}

Describe 'Wait-SnotraTraceCondition（#872 観測側の 2 つの穴）' {
    BeforeAll {
        function New-SnotraTestTraceFile {
            param([string]$Path, [string[]]$Json)
            $Json | ForEach-Object { "[trace] $_" } | Set-Content -LiteralPath $Path
            $Path
        }
    }

    It '予算が尽きていても条件を必ず 1 度は評価する（停止が期限を跨いでも取りこぼさない）' {
        # 旧実装は `while (now -lt deadline)` ゆえ、期限切れ後は**一度も読まずに** $null を返した。
        # 停止が最後の sleep を跨ぐと、既に成立していた条件を見ないまま諦める（#872 run 1306:
        # 期待した事象は 39.354 に出ていて期限は 42.57 以降だったのに観測されなかった）。
        $path = New-SnotraTestTraceFile -Path (Join-Path $TestDrive 'ready.log') `
            -Json @('{"seq":1,"event":"target","data":{"ok":true}}')

        # **警告を抑える**（#872）。この It は `-TimeoutMs 0` ゆえ必ず「予算を過ぎた評価で
        # 成立しました」を出す。それは `SnotraSmoke.psm1` が**本物の遅着**に出すのと同一文言で、
        # 全実行に 1 件混ざると grep で本物と区別できなくなる（実測: 30 反復すべてに出ていた）。
        # 抑止の形は同じファイルの `:206` / `:224` と揃える。
        $found = Wait-SnotraTraceCondition -Path $path -TimeoutMs 0 -Predicate { $_.event -eq 'target' } `
            -WarningAction SilentlyContinue

        $found | Should -Not -BeNullOrEmpty
        $found.seq | Should -Be 1
    }

    It '読み取りに失敗した周回を「まだ出ていない」と同じ見逃しへ潰さない' {
        # ディレクトリは Test-Path が真で Get-Content が落ちる（実測）。`-ErrorAction SilentlyContinue` は
        # 空を返すので、**読めなかったと未発生が同じ $null になる**。
        $dir = Join-Path $TestDrive 'unreadable'
        New-Item -ItemType Directory -Force -Path $dir | Out-Null

        $found = Wait-SnotraTraceCondition -Path $dir -TimeoutMs 0 -Predicate { $true } `
            -WarningVariable warnings -WarningAction SilentlyContinue

        $found | Should -BeNullOrEmpty
        ($warnings -join ' ') | Should -Match '読み取り'
    }

    It '本体が終了していれば予算を待たずに諦める（AbortIfExited）' {
        # **通った実行では発火しないので、ここでしか観測されない。** 諦める条件を scriptblock で
        # 受け取っていた版は、Pester の `It` の中で `.GetNewClosure()` が親スコープの変数を
        # 検出できず、**発火しないまま予算いっぱい待つ**退化が黙って入っていた（実測: 予算
        # 4000ms に対し 4031ms）。プロセスを型付きで受け取る形はその間違いを書けなくする。
        $path = New-SnotraTestTraceFile -Path (Join-Path $TestDrive 'never.log') `
            -Json @('{"seq":1,"event":"other","data":{}}')
        $dead = Start-Process -FilePath 'cmd.exe' -ArgumentList '/c exit 0' -PassThru -WindowStyle Hidden
        $dead.WaitForExit()

        $sw = [Diagnostics.Stopwatch]::StartNew()
        $found = Wait-SnotraTraceCondition -Path $path -TimeoutMs 4000 -PollMs 50 `
            -Predicate { $_.event -eq 'target' } -AbortIfExited $dead -WarningAction SilentlyContinue
        $sw.Stop()

        $found | Should -BeNullOrEmpty
        # 諦め損ねていれば予算 4000ms を使い切る。
        $sw.Elapsed.TotalMilliseconds | Should -BeLessThan 2000
    }
}

Describe 'Stop-SnotraProcessAndWait（#872 単一インスタンス衝突）' {
    It '$null は何もせず $true を返す' {
        Stop-SnotraProcessAndWait -Process $null | Should -BeTrue
    }

    It '既に終了しているプロセスは kill しない' {
        Mock -ModuleName SnotraSmoke Stop-Process {}

        Stop-SnotraProcessAndWait -Process (New-FakeProcess -HasExited $true) | Should -BeTrue

        Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 0
    }

    It '生存しているプロセスを kill して終了を待つ' {
        Mock -ModuleName SnotraSmoke Stop-Process {}

        Stop-SnotraProcessAndWait -Process (New-FakeProcess) | Should -BeTrue

        Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 1 -ParameterFilter { $Id -eq 123 -and $Force }
    }

    It '期限内に終了しなければ throw せず $false を返す（finally から呼ぶため）' {
        Mock -ModuleName SnotraSmoke Stop-Process {}

        $result = $null
        {
            $result = Stop-SnotraProcessAndWait -Process (New-FakeProcess -WaitResult $false) `
                -TimeoutMs 10 -WarningAction SilentlyContinue
        } | Should -Not -Throw
        $result | Should -BeFalse
    }

    It 'WaitForExit が例外を投げても throw せず $false を返す（他人のプロセスのアクセス拒否）' {
        Mock -ModuleName SnotraSmoke Stop-Process {}

        $result = $null
        {
            $result = Stop-SnotraProcessAndWait -Process (New-FakeProcess -WaitThrows -Id 456) `
                -WarningAction SilentlyContinue
        } | Should -Not -Throw
        $result | Should -BeFalse
    }

    It '-Quiet でも終了待ちの警告は黙らない（黙らせるのは Stop-Process のエラーだけ）' {
        # 実機配管の `AfterAll` と各 It の `finally` は `-Quiet` 付きで呼んでおり、その
        # コメントが「`-Quiet` はこの警告を黙らせない」に荷重をかけている。**`Write-Warning` を
        # `if ($Quiet)` の内側へ動かすリファクタは、この It が無いとテストを 1 本も落とさずに
        # 通り、コメントだけが静かに嘘になる。**
        #
        # **「期限内に終了しなければ throw せず $false を返す」とは意図的に分けてある。**
        # セットアップはほぼ同一（差は `-Quiet` と警告の断言だけ）だが、固定している契約が
        # 違う——あちらは「`finally` から呼べる」、こちらは「`-Quiet` が警告を消さない」。
        # 束ねると、落ちたときにどちらの契約が壊れたのかテスト名が言わなくなる。
        # 検出を担っているのは警告の断言だけである（`$result` は変異の前後とも `$false`・実測）。
        Mock -ModuleName SnotraSmoke Stop-Process {}

        $warnings = @()
        $result = Stop-SnotraProcessAndWait -Process (New-FakeProcess -WaitResult $false) `
            -TimeoutMs 10 -Quiet -WarningVariable warnings -WarningAction SilentlyContinue
        $result | Should -BeFalse
        ($warnings -join "`n") | Should -BeLike '*single-instance*'
    }
}

Describe 'Resolve-SnotraExistingProcess' {
    It 'Reject 方針では既存プロセスを終了せず例外にする' {
        Mock -ModuleName SnotraSmoke Get-Process { @([pscustomobject]@{ Id = 123 }) }
        Mock -ModuleName SnotraSmoke Stop-Process {}

        { Resolve-SnotraExistingProcess -Policy Reject } | Should -Throw '*pid=123*'
        Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 0
    }

    It 'Stop 方針では列挙した既存プロセスだけを停止し、終了を待つ' {
        # `Stop` 分岐は `Stop-SnotraProcessAndWait` を通るので、偽物にもメンバが要る
        # （生成はファイル先頭の `New-FakeProcess` が正本）。
        $fake = New-FakeProcess
        Mock -ModuleName SnotraSmoke Get-Process { @($fake) }.GetNewClosure()
        Mock -ModuleName SnotraSmoke Stop-Process {}

        Resolve-SnotraExistingProcess -Policy Stop

        Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 1 -ParameterFilter { $Id -eq 123 -and $Force }
    }

    # -BuildRoot（#1306）: 落とすのはビルド成果物の配下から起動した残留だけで、普段使いの Snotra は落とさない。
    Context '-BuildRoot で絞る' {
        BeforeAll {
            function New-FakeProcessAt {
                param([int]$Id, [AllowNull()][string]$Path)
                $fake = New-FakeProcess -Id $Id
                $fake | Add-Member -MemberType NoteProperty -Name Path -Value $Path
                return $fake
            }
        }

        It '配下の残留だけを落とし、普段使いの Snotra・区切りの無い兄弟ディレクトリは落とさない' {
            $inside = New-FakeProcessAt -Id 1 -Path 'C:\repo\target\debug\snotra.exe'
            $otherBuild = New-FakeProcessAt -Id 2 -Path 'C:\Repo\TARGET\release\snotra.exe'
            $installed = New-FakeProcessAt -Id 3 -Path 'C:\toolbox\Snotra\snotra.exe'
            $sibling = New-FakeProcessAt -Id 4 -Path 'C:\repo\target2\debug\snotra.exe'
            Mock -ModuleName SnotraSmoke Get-Process { @($inside, $otherBuild, $installed, $sibling) }.GetNewClosure()
            Mock -ModuleName SnotraSmoke Stop-Process {}

            Resolve-SnotraExistingProcess -Policy Stop -BuildRoot 'C:\repo\target'

            Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 2 -Exactly
            Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 1 -Exactly -ParameterFilter { $Id -eq 1 }
            Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 1 -Exactly -ParameterFilter { $Id -eq 2 }
        }

        It '実行ファイルを読めないプロセスは候補に残し、警告する（黙って外すと後発が沈黙する）' {
            $unreadable = New-FakeProcessAt -Id 5 -Path $null
            Mock -ModuleName SnotraSmoke Get-Process { @($unreadable) }.GetNewClosure()
            Mock -ModuleName SnotraSmoke Stop-Process {}
            Mock -ModuleName SnotraSmoke Write-Warning {}

            Resolve-SnotraExistingProcess -Policy Stop -BuildRoot 'C:\repo\target'

            Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 1 -Exactly -ParameterFilter { $Id -eq 5 }
            Should -Invoke -ModuleName SnotraSmoke Write-Warning -ParameterFilter { $Message -like '*pid=5*読めません*' }
        }

        It '.Path が例外を投げるプロセスも候補に残し、関数自体は落ちない' {
            $denied = New-FakeProcess -Id 6
            $denied | Add-Member -MemberType ScriptProperty -Name Path -Value { throw 'Access is denied' }
            Mock -ModuleName SnotraSmoke Get-Process { @($denied) }.GetNewClosure()
            Mock -ModuleName SnotraSmoke Stop-Process {}
            Mock -ModuleName SnotraSmoke Write-Warning {}

            Resolve-SnotraExistingProcess -Policy Stop -BuildRoot 'C:\repo\target'

            Should -Invoke -ModuleName SnotraSmoke Stop-Process -Times 1 -Exactly -ParameterFilter { $Id -eq 6 }
        }

        It 'Reject でも、配下に残留が無ければ普段使いの Snotra が動いていても拒まない' {
            $installed = New-FakeProcessAt -Id 3 -Path 'C:\toolbox\Snotra\snotra.exe'
            Mock -ModuleName SnotraSmoke Get-Process { @($installed) }.GetNewClosure()

            { Resolve-SnotraExistingProcess -Policy Reject -BuildRoot 'C:\repo\target' } | Should -Not -Throw
        }
    }
}

Describe 'ConvertFrom-SnotraWtsInfoEx（#866 ロック検出の解釈）' {
    # **実際のセッション状態に依存させない。** このファイルは CI（GitHub Actions の Windows
    # runner）でも走るため、「いまロックされているか」を assert すると実行環境で結果が変わる。
    # 純関数へ合成バイト列を渡し、解釈だけを固定する。
    #
    # ヘルパは BeforeAll に置く——Describe 直下の関数定義は discovery スコープに属し、
    # It の実行時には見えない（Pester 5 以降のスコープ分離・実測で CommandNotFound）。
    BeforeAll {
        function New-WtsInfoExBuffer {
            param([int]$Level = 1, [int]$SessionId = 7, [int]$SessionState = 0, [int]$SessionFlags = 1, [int]$Size = 40)
            $b = New-Object byte[] $Size
            [BitConverter]::GetBytes($Level).CopyTo($b, 0)
            [BitConverter]::GetBytes($SessionId).CopyTo($b, 8)
            [BitConverter]::GetBytes($SessionState).CopyTo($b, 12)
            [BitConverter]::GetBytes($SessionFlags).CopyTo($b, 16)
            $b
        }
    }

    It 'SessionFlags=0（WTS_SESSIONSTATE_LOCK）をロックと読む' {
        $r = ConvertFrom-SnotraWtsInfoEx -Buffer (New-WtsInfoExBuffer -SessionFlags 0) -ExpectedSessionId 7
        $r.Locked | Should -BeTrue
        $r.SessionId | Should -Be 7
    }

    It 'SessionFlags=1（WTS_SESSIONSTATE_UNLOCK）を非ロックと読む' {
        (ConvertFrom-SnotraWtsInfoEx -Buffer (New-WtsInfoExBuffer -SessionFlags 1) -ExpectedSessionId 7).Locked | Should -BeFalse
    }

    It 'SessionId が呼び出し元と食い違えば「読めた」と言わない（オフセット仮定の検算）' {
        # オフセットが 1 つずれると、無関係な 0 が「ロック中」と読まれる。SessionId の一致が
        # その黙って失敗する経路に対する唯一の検知点である
        { ConvertFrom-SnotraWtsInfoEx -Buffer (New-WtsInfoExBuffer -SessionId 3) -ExpectedSessionId 7 } |
            Should -Throw '*SessionId が呼び出し元と一致しません*'
    }

    It 'Level が 1 でなければ SessionFlags の位置を仮定しない' {
        { ConvertFrom-SnotraWtsInfoEx -Buffer (New-WtsInfoExBuffer -Level 2) -ExpectedSessionId 7 } |
            Should -Throw '*Level が 1 ではありません*'
    }

    It 'LOCK/UNLOCK 以外の SessionFlags を非ロックにしない（未知値は判定不能）' {
        { ConvertFrom-SnotraWtsInfoEx -Buffer (New-WtsInfoExBuffer -SessionFlags -1) -ExpectedSessionId 7 } |
            Should -Throw '*ロック状態を判定できません*'
    }

    It 'バッファが短ければ範囲外を読まない' {
        { ConvertFrom-SnotraWtsInfoEx -Buffer (New-Object byte[] 12) -ExpectedSessionId 7 } |
            Should -Throw '*短すぎます*'
    }
}

Describe 'Assert-SnotraSessionUnlocked（#866 寄せる向きの非対称）' {
    It 'ロックと判定できたら止める' {
        Mock -ModuleName SnotraSmoke Get-SnotraSessionLockState { [pscustomobject]@{ Locked = $true } }
        { Assert-SnotraSessionUnlocked -Operation 'ウィンドウのキャプチャ' } | Should -Throw '*画面がロックされている*'
    }

    It '非ロックなら検出されない' {
        Mock -ModuleName SnotraSmoke Get-SnotraSessionLockState { [pscustomobject]@{ Locked = $false } }
        { Assert-SnotraSessionUnlocked } | Should -Not -Throw
    }

    It '判定不能は警告のみで続行する（未知ホスト・CI runner でツールを失わないため）' {
        Mock -ModuleName SnotraSmoke Get-SnotraSessionLockState { throw 'WTSQuerySessionInformationW に失敗しました（Win32 error 87）。' }
        { Assert-SnotraSessionUnlocked -WarningAction SilentlyContinue } | Should -Not -Throw
    }
}

Describe 'Set-SnotraForegroundWindow（#1280 前面化の判定）' {
    # 前面を奪えない状況は runner でしか起きないため、**ここでしか通らない経路**を実ハンドルで踏む。
    # 実機配管側は成功パスしか通らず、この分岐を検査しない。
    It '前面になれないウィンドウは、API の戻り値ではなく実際の前面状態で false になる' {
        $warnings = @()
        Set-SnotraForegroundWindow -Handle ([IntPtr]::new(-1)) -TimeoutMs 200 -PollMs 50 `
            -WarningVariable warnings -WarningAction SilentlyContinue | Should -BeFalse
        ($warnings -join "`n") | Should -BeLike '*前面*'
    }

    It '既に前面であるウィンドウは true になる（SetForegroundWindow が FALSE を返しても）' {
        $current = Get-SnotraForegroundWindow
        if ($current -eq [IntPtr]::Zero) {
            Set-ItResult -Skipped -Because '前面ウィンドウが無い環境では一致を確かめられない'
        }
        Set-SnotraForegroundWindow -Handle $current -TimeoutMs 1000 -PollMs 50 | Should -BeTrue
    }

    It 'ハンドルが Zero なら「前面ウィンドウなし」と一致させずに落とす' {
        { Set-SnotraForegroundWindow -Handle ([IntPtr]::Zero) } | Should -Throw '*Zero*'
    }
}

Describe '実機配管' -Tag Integration -Skip:$sessionLocked {
    BeforeAll {
        # 各 It 冒頭の `Reject` が拒むのは、このリポジトリのビルド成果物から起動した残留だけである。
        # 検証用プロファイルは分離プロファイルなので、開発者が普段使いで起動している実インスタンスとは
        # 単一インスタンスが別で、並走しても検査は空振りしない（#1306）。
        $script:integrationBuildRoot = Resolve-SnotraCargoTargetDirectory `
            -RepositoryRoot (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
    }

    It '生成した seed を本体が parse して同じプロファイルへ書き込み、キャプチャ寸法がウィンドウ矩形と一致する' {
        $profile = Join-Path $TestDrive 'integration-profile'
        $stderr = Join-Path $TestDrive 'integration.err'
        $created = New-SnotraVerificationProfile -ProfileDir $profile -GeneralSection @'
show_on_startup = true
auto_hide_on_focus_lost = false
'@
        $proc = $null
        $capture = $null
        try {
            Resolve-SnotraExistingProcess -Policy Reject -BuildRoot $script:integrationBuildRoot
            $proc = Start-SnotraProcess -ConfigDir $created.FullPath `
                -FilePath $env:SNOTRA_PESTER_EXE -StandardErrorPath $stderr
            $hwnd = Wait-SnotraWindow -Title 'Snotra' -Process $proc -TimeoutMs 30000
            Start-Sleep -Milliseconds 500
            $capture = Get-SnotraWindowCapture -Handle $hwnd

            $rectWidth = $capture.Rect.Right - $capture.Rect.Left
            $rectHeight = $capture.Rect.Bottom - $capture.Rect.Top
            $capture.Bitmap.Width | Should -Be $rectWidth
            $capture.Bitmap.Height | Should -Be $rectHeight
            @(Select-String -Path $stderr -SimpleMatch '[config] ').Count | Should -Be 0

            # `[config]` 不在だけでは、実ユーザー側の別の有効 config を読んでも合格する。
            # profile 作成時に古い *.bin は消しているため、ここでの生成は意図した
            # SNOTRA_CONFIG_DIR を本体が実際に使った肯定的証拠になる。
            $indexPath = Join-Path $created.FullPath 'index.bin'
            $indexDeadline = [DateTime]::UtcNow.AddSeconds(10)
            while (-not (Test-Path -LiteralPath $indexPath) -and [DateTime]::UtcNow -lt $indexDeadline) {
                if ($proc.HasExited) { break }
                Start-Sleep -Milliseconds 100
            }
            Test-Path -LiteralPath $indexPath | Should -BeTrue
        } finally {
            if ($null -ne $capture) { $capture.Bitmap.Dispose() }
            # **終了を待つ**（#872）。待たずに次の It へ進むと、その It の
            # `Resolve-SnotraExistingProcess -Policy Reject` がこのプロセスを掴んで throw する
            # （実測 3/30）。ここは `finally` なので throw せず、警告と戻り値だけを残す。
            [void](Stop-SnotraProcessAndWait -Process $proc -Quiet)
        }
    }

    It '起動後の最初のフレームで入力欄が打鍵を受け取れる状態になっている' {
        # **この It が守るのは L3（実プロセス層）だけである。** キャレットの断言は
        # `src-tauri/src/egui_shell/view.rs` の kittest が**実コードの並びごと**縛る
        # （#872 の機序再設計・設計書は
        # docs/superpowers/specs/2026-08-05-caret-test-mechanism-design.md（docs/superpowers/ は削除済み。aa370a74 の版で読める））。
        #
        # **打鍵を注入しないのは、注入と 3 段の待ちが 7 か月の間欠失敗の構造的前提
        # そのものだったからである**（#872 本文の要素 1 = 前面ウィンドウ依存・要素 2 = 実時間
        # ポーリング）。OS の打鍵がアプリへ届く配線は `smoke-egui.ps1` が見ている
        # （CI では release ビルド。hotkey VK 列 → `egui_show:done` → 1 文字クエリ →
        # `egui_results:show`）。
        #
        # `egui_input:focus_state` は #938 が**この回帰の検出器として**置いたもので、
        # 偽に戻れば起動直後の打鍵が再び捨てられている（機序の正本は `view.rs` の
        # 当該コメント）。**前面化は残す**——focus 要求は `pre.focused`（ウィンドウの OS focus）に
        # 条件づけられており、前面を奪えなければ `has_focus` は真にならない。
        $profile = Join-Path $TestDrive 'caret-profile'
        $stderr = Join-Path $TestDrive 'caret.err'
        # この検査はアイコンを一切見ない。runner ではシェルのアイコン問い合わせが恒久的に
        # 失敗し続け（#872 / #887）、その再要求が起動を押し広げる。要求そのものを外す。
        $created = New-SnotraVerificationProfile -ProfileDir $profile -ShowIcons $false `
            -GeneralSection @'
show_on_startup = true
auto_hide_on_focus_lost = false
'@
        $proc = $null
        try {
            Resolve-SnotraExistingProcess -Policy Reject -BuildRoot $script:integrationBuildRoot
            $proc = Start-SnotraProcess -ConfigDir $created.FullPath -Trace `
                -FilePath $env:SNOTRA_PESTER_EXE -StandardErrorPath $stderr
            $hwnd = Wait-SnotraWindow -Title 'Snotra' -Process $proc -TimeoutMs 30000
            Set-SnotraForegroundWindow -Handle $hwnd | Should -BeTrue

            # **予算は 30,000ms** ——待ちは 1 つだけで順序依存が無く、この待ちは
            # 「フレームが 1 度でも回ったか」しか見ないので、遅さそのものは判定に混ざらない。
            # ゆえに広げても隠れる退行が無い（実測でフレーム不回転は 24.3 秒まで観測されている）。
            $seen = Wait-SnotraTraceCondition -Path $stderr -TimeoutMs 30000 -PollMs 100 `
                -AbortIfExited $proc -Description 'egui_input:focus_state（最初のフレーム）' `
                -Predicate { $_.event -eq 'egui_input:focus_state' }
            $seen | Should -Not -BeNullOrEmpty

            # **最初の行に断言する。`Wait-SnotraTraceCondition` の戻り値を使ってはならない。**
            # あれは一致の**最後**を返す（`SnotraSmoke.psm1` の `Select-Object -Last 1`）。
            # #938 の回帰は「frame 1 だけ偽・frame 2 以降は真」という形で現れ（機序の正本は
            # `view.rs` の当該コメント）、`focus_state` は show ごとに 5 行出る。ゆえに最後の行を
            # 見ると**回帰した実装でも真を読んで PASS する**（合成 trace で実測: seq=3 / true）。
            $snapshot = Read-SnotraTraceSnapshot -Path $stderr
            $focusRows = @($snapshot.Events | Where-Object {
                    $_.event -eq 'egui_input:focus_state' -and $_.data.window_focused
                })
            # **部分集合が空でないことを別に断言する。** 省くと主語ゼロで自明に緑になる——
            # `focus_state` は show ごと 5 フレームで尽き、show の外では再武装しない。
            $focusRows.Count | Should -BeGreaterThan 0
            # ウィンドウが focus を持つ最初のフレームで、入力欄もフォーカスを持っていなければならない。
            $focusRows[0].data.has_focus | Should -BeTrue
        } catch {
            Write-Host '--- caret integration stderr trace ---'
            if (Test-Path -LiteralPath $stderr) {
                $stderrLines = @(Get-Content -LiteralPath $stderr)
                if ($stderrLines.Count -eq 0) {
                    Write-Host '(stderr is empty)'
                } else {
                    $stderrLines | ForEach-Object { Write-Host $_ }
                }
            } else {
                Write-Host "(stderr file not found: $stderr)"
            }
            Write-Host '--- end caret integration stderr trace ---'
            throw
        } finally {
            [void](Stop-SnotraProcessAndWait -Process $proc -Quiet)
        }
    }

    It '違う分離プロファイルは並んで常駐し、同じプロファイルの別の綴りは 1 本目へ転送して終わる（#1306）' {
        # 守るもの（SPEC.md §13）: (1) single-instance の identifier をプロファイルごとに差し替える
        # 結線（`main.rs`。外すと 2 本目が 1 本目へ転送されて終わる）、(2) 同じディレクトリの別の綴りが
        # 同じ鍵になること、(3) env から既定値（Alt+F12）へ渡る結線（`Config::load_reporting`）。
        # (3) は B の config.toml を壊しておき、復旧の腕が使う既定値のホットキーで確かめる
        # （first-run にすると設定アプリが開くので避ける）。A は F11 にして B の F12 と衝突させない。
        $profileA = Join-Path $TestDrive 'isolated-a'
        $profileB = Join-Path $TestDrive 'isolated-b'
        $stderrA = Join-Path $TestDrive 'isolated-a.err'
        $stderrB = Join-Path $TestDrive 'isolated-b.err'
        $createdA = New-SnotraVerificationProfile -ProfileDir $profileA -ShowIcons $false -HotkeyKey 'F11'
        $createdB = New-SnotraVerificationProfile -ProfileDir $profileB -ShowIcons $false
        Set-Content -LiteralPath $createdB.ConfigPath -Value '{{{ not valid toml'
        $procA = $null
        $procB = $null
        $procC = $null
        try {
            Resolve-SnotraExistingProcess -Policy Reject -BuildRoot $script:integrationBuildRoot
            $procA = Start-SnotraProcess -ConfigDir $createdA.FullPath -Trace `
                -FilePath $env:SNOTRA_PESTER_EXE -StandardErrorPath $stderrA
            $registeredA = Wait-SnotraTraceCondition -Path $stderrA -TimeoutMs 30000 -PollMs 100 `
                -AbortIfExited $procA -Description 'A の hotkey:registered' `
                -Predicate { $_.event -eq 'hotkey:registered' }
            $registeredA | Should -Not -BeNullOrEmpty -Because 'A は普段使いの Snotra へ転送されずに常駐する'
            $registeredA.data.key | Should -Be 'F11'

            # B は壊れた config から復旧するので auto_update が既定（Full）に戻る。実リリースへの
            # 更新チェックを走らせないよう、判定より前で return する視覚スモークのハッチを立てる
            # （`New-SnotraVerificationProfile` が auto_update を disabled にする理由と同じ・#755/#801）。
            $procB = Start-SnotraProcess -ConfigDir $createdB.FullPath -Trace `
                -FilePath $env:SNOTRA_PESTER_EXE -StandardErrorPath $stderrB `
                -ExtraVariables @{ SNOTRA_EGUI_FAKE_UPDATE_FAILED = '1' }
            $registeredB = Wait-SnotraTraceCondition -Path $stderrB -TimeoutMs 30000 -PollMs 100 `
                -AbortIfExited $procB -Description 'B の hotkey:registered（A へ転送されずに起動したか）' `
                -Predicate { $_.event -eq 'hotkey:registered' }
            $registeredB | Should -Not -BeNullOrEmpty -Because 'B は A へ転送されずに常駐する'
            $registeredB.data.ok | Should -BeTrue
            $registeredB.data.modifier | Should -Be 'Alt'
            $registeredB.data.key | Should -Be 'F12'
            $procA.HasExited | Should -BeFalse

            # A と同じディレクトリを、大文字・`/` 区切り・末尾の区切りで指す。
            $spelling = $createdA.FullPath.ToUpperInvariant().Replace('\', '/') + '/'
            $procC = Start-SnotraProcess -ConfigDir $spelling -FilePath $env:SNOTRA_PESTER_EXE
            $procC.WaitForExit(30000) | Should -BeTrue -Because '同じプロファイルの 2 本目は 1 本目へ転送して終わる'
            $procC.ExitCode | Should -Be 0 -Because '転送による正常終了で、起動失敗ではない'
            $procA.HasExited | Should -BeFalse
            $procB.HasExited | Should -BeFalse
        } finally {
            foreach ($p in @($procC, $procB, $procA)) {
                if ($null -ne $p) { [void](Stop-SnotraProcessAndWait -Process $p -Quiet) }
            }
        }
    }

    # **待ちきれなかった生き残りを、ここで赤にする**（#872）。各 It の `finally` は
    # `Write-Warning` しか出せない（`finally` からの throw は元の例外を覆い隠すため）ので、
    # 検出点を置かないと Pester 実行全体から生きた snotra.exe が漏れても誰も見ない
    # ——**`Write-Warning` は `run-pester.ps1` の合否（`FailedCount`）に一切影響しない**。
    # `AfterAll` からの throw は It の例外を覆い隠さないため、ここが正しい層である
    # （規則を守らせる強さを 1 段上げた形。`docs/development-principles.md`「規則を守らせる強さ」）。
    AfterAll {
        # **検査が起動した本体だけに絞る。** `Get-Process -Name 'snotra'` はグローバルで、
        # 開発者が普段使いで起動している実インスタンスも掴む。絞らないと (1) それを予告なく
        # Force kill し、(2)「終了待ちが効いていません」という**誤った診断**で赤くする
        # （その場合の実態は先行インスタンスである。ビルド成果物の残留なら各 It 冒頭の `Reject` が先に
        # throw し、普段使いの Snotra なら単一インスタンスが別なので検査を邪魔しない・#1306）。
        #
        # **絞る材料が無ければ落とす（fail-closed）。** 空の `$expected` で絞ると一致が常に
        # 空になり、**検出器は主語ゼロで自明に緑を返す**——「効いていない」と「漏れが無い」が
        # 同じ緑になる。これは #872 で塞いだ空文字 env（`snotra-egui-runtime/src/env.rs`）と
        # 同じ形の欠陥であり、検出器の側に開けてはならない。
        $expected = $env:SNOTRA_PESTER_EXE
        if ([string]::IsNullOrWhiteSpace($expected)) {
            throw '実機配管の後始末で SNOTRA_PESTER_EXE が空でした。検査対象を絞れないため、漏れの有無を判定できません。'
        }
        # `.Path` は権限の無いプロセスで例外を投げうるので個別に握りつぶす。
        $leaked = @(Get-Process -Name 'snotra' -ErrorAction SilentlyContinue | Where-Object {
                $path = try { $_.Path } catch { $null }
                $path -and $path -eq $expected
            })
        if ($leaked.Count -gt 0) {
            $ids = $leaked.Id -join ', '
            # **後続の検査を巻き添えにしないよう掃除してから落とす。** ここも待つ——
            # `Stop-Process -Force` は終了を待たない（snotra.exe では実測 3/30 で It の後まで
            # 生き残った・上の実機配管 1 つ目の It の `finally` のコメント）。
            # 待たなければ「掃除できた」と「殺せなかった」が同じ throw になる
            # （`Stop-SnotraProcessAndWait` の 5 秒待ちと `Write-Warning` だけが後者を分ける。
            # `-Quiet` はその警告を黙らせない——It「-Quiet でも終了待ちの警告は黙らない」が
            # 固定する）。合否はどちらも赤である。この分岐は必ず throw で終わるので、
            # 緑の run はこの待ちを 1ms も払わない。
            $leaked | ForEach-Object { [void](Stop-SnotraProcessAndWait -Process $_ -Quiet) }
            throw "実機配管の後に検査対象の snotra が残っています（pid=$ids）。終了待ちが効いていません。"
        }
    }
}
