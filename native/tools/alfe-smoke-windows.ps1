# Real Windows pointer/Unicode keyboard coverage. Build the actual preview first.
# Uses a deterministic loopback server and isolated SQLite data; never user data.
# Run serially in a free desktop session at -ScaleFactor 1 and -ScaleFactor 1.5.
[CmdletBinding()]
param(
    [string]$Executable = '',
    [string]$OutputPath = '',
    [switch]$BuildChoicesOnly,
    [ValidateScript({ $_ -eq 1 -or $_ -eq 1.5 })][double]$ScaleFactor = 1,
    [ValidateRange(1,120)][int]$TimeoutSeconds = 30
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '../target/release/swtor-calculator.exe' }
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot ('../target/alfe-smoke-' + $ScaleFactor.ToString([Globalization.CultureInfo]::InvariantCulture) + '.json') }
$OutputPath = [IO.Path]::GetFullPath($OutputPath)
. "$PSScriptRoot/builds-smoke-windows.ps1" -Executable $Executable -OutputPath $OutputPath -TimeoutSeconds $TimeoutSeconds -HelpersOnly
if (-not ('SwtorAlfePlacement' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SwtorAlfePlacement {
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window,IntPtr after,int x,int y,int width,int height,uint flags);
}
'@
}

function Read-AlfeInspection {
    $snapshot = Read-Inspection $process $directory
    if (-not $snapshot.pages.PSObject.Properties['alfe']) { throw 'Opted-in probe does not expose pages.alfe.' }
    return $snapshot
}
function Wait-Alfe([scriptblock]$Condition, [string]$Phase) {
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        $snapshot = Read-AlfeInspection
        if (& $Condition $snapshot) { return $snapshot }
        if ([DateTime]::UtcNow -gt $deadline) {
            throw "Timed out during ${Phase}: $(ConvertTo-Json -Compress $snapshot.pages.alfe -Depth 7)"
        }
        Start-Sleep -Milliseconds 25
    } while ($true)
}
function Press-AlfeKey([uint16]$Key) {
    Invoke-WindowKey $window $Key
    Invoke-WindowKey $window $Key -Up
}
function Set-AlfeDraft([string]$Text) {
    $previous = (Read-AlfeInspection).pages.alfe.draft
    Invoke-PointerClick $window 660 591
    Invoke-UnicodeText $window $Text $previous.Length
    $state = Read-AlfeInspection
    if ($state.pages.alfe.draft -cne $Text) { throw 'Native chat TextInput differs from Unicode SendInput text.' }
    return $state
}
function Save-AlfeCase([string]$Name) {
    [SwtorMeasureWindow]::Move($window,20,720)
    Start-Sleep -Milliseconds 100
    Save-SmokeScreenshot $process ('-' + $Name)
}
function Assert-AlfeCharacter($Expected,$Actual,[string]$Phase) {
    if (($Expected.bag_catalog_ids -join ',') -ne ($Actual.bag_catalog_ids -join ',') -or
        ($Expected.gear_catalog_ids -join ',') -ne ($Actual.gear_catalog_ids -join ',') -or
        $Expected.accuracy -ne $Actual.accuracy -or $Expected.pages.balance -cne $Actual.pages.balance -or
        (ConvertTo-Json -Compress @($Expected.pages.buffs)) -cne (ConvertTo-Json -Compress @($Actual.pages.buffs))) {
        throw "Unexpected character mutation during $Phase"
    }
}
function Get-FixtureState { return Invoke-RestMethod -Uri $fixture.state_url -Method Get }
function Show-EndOfReply($State) {
    if ($State.pages.alfe.revealing) {
        Invoke-PointerClick $window 501 534
        $null = Wait-Alfe { param($s) -not $s.pages.alfe.revealing } 'show complete reply'
    }
    Invoke-PointerClick $window 1363 543
}
function Read-StoredAnswer([string]$ChatId) {
    $reader = @'
const db = new (require('node:sqlite').DatabaseSync)(process.argv[1], {readOnly: true});
const row = db.prepare('select answer from alfe_turns where chat_id = ? and status = ? order by rowid desc limit 1').get(process.argv[2], 'done');
console.log(Buffer.from(row.answer, 'utf8').toString('base64'));
db.close();
'@
    $encoded = & node --disable-warning=ExperimentalWarning -e $reader (Join-Path $dataDirectory 'builds.sqlite3') $ChatId
    if ($LASTEXITCODE -ne 0) { throw 'Failed to read the completed test turn.' }
    return [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($encoded))
}
function Measure-AlfeMemory([string]$Phase) {
    # One retained application Process only: fixture/server and other apps excluded.
    $process.Refresh()
    $counter = @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $($process.Id)")
    if ($counter.Count -ne 1 -or [long]$counter[0].WorkingSetPrivate -le 0) { throw 'Cannot obtain the app private working-set counter.' }
    return [ordered]@{
        phase = $Phase; at = [DateTime]::UtcNow.ToString('O'); process_id = $process.Id
        private_bytes = $process.PrivateMemorySize64; private_bytes_mb = [Math]::Round($process.PrivateMemorySize64 / 1MB,3)
        working_set_bytes = $process.WorkingSet64; working_set_mb = [Math]::Round($process.WorkingSet64 / 1MB,3)
        private_working_set_bytes = [long]$counter[0].WorkingSetPrivate
        private_working_set_mb = [Math]::Round([long]$counter[0].WorkingSetPrivate / 1MB,3)
    }
}
function Start-AlfeSession {
    $script:directory = Join-Path $dataDirectory ('measure-' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($directory)
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $directory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $start.EnvironmentVariables['SWTOR_DATA_DIR'] = $dataDirectory
    $start.EnvironmentVariables['ALFE_BASE_URL'] = $fixture.base_url
    $start.EnvironmentVariables['ALFE_MODEL'] = 'fixture'
    $start.EnvironmentVariables['ALFE_TIMEOUT_MS'] = '10000'
    $start.EnvironmentVariables['SLINT_SCALE_FACTOR'] = $ScaleFactor.ToString([Globalization.CultureInfo]::InvariantCulture)
    $script:process = [Diagnostics.Process]::Start($start)
    $null = Wait-Acknowledgement $process $directory 'ready' 0
    $process.Refresh()
    $script:window = $process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Alfe smoke app has no native window.' }
    [void][SwtorMeasureWindow]::ShowWindow($window,9)
    # A previous desktop run may leave Windows placing the large 150% window on
    # the smaller secondary monitor. Keep real pointer targets on the main screen.
    if (-not [SwtorAlfePlacement]::SetWindowPos($window,[IntPtr]::Zero,0,0,0,0,5)) { throw 'Cannot place smoke window on the main desktop.' }
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 300
    $client = New-Object 'SwtorMeasureWindow+Rect'
    if (-not [SwtorMeasureWindow]::GetClientRect($window,[ref]$client)) { throw 'Cannot inspect native client bounds.' }
    if ([Math]::Abs($client.right - 1500 * $ScaleFactor) -gt 1 -or [Math]::Abs($client.bottom - 745 * $ScaleFactor) -gt 1) {
        throw "Scale factor did not preserve the 1500x745 logical workspace: $($client.right)x$($client.bottom)."
    }
    $script:clientSize = @($client.right,$client.bottom)
}

$dataDirectory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-alfe-smoke-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($dataDirectory)
$fixtureReady = Join-Path $dataDirectory 'fixture-ready.json'
$fixtureLog = Join-Path $dataDirectory 'fixture-requests.jsonl'
$process = $null
$fixtureProcess = $null
$snapshots = [ordered]@{}
$memory = [ordered]@{}
$samples = [Collections.Generic.List[object]]::new()
$checks = [Collections.Generic.List[string]]::new()
try {
    $node = (Get-Command node -ErrorAction Stop).Source
    $fixtureScript = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot 'alfe-fixture.mjs'))
    $serverStart = [Diagnostics.ProcessStartInfo]::new($node)
    $serverStart.UseShellExecute = $false
    $serverStart.CreateNoWindow = $true
    $serverStart.Arguments = '"' + $fixtureScript + '" --ready "' + $fixtureReady + '" --log "' + $fixtureLog + '"'
    $fixtureProcess = [Diagnostics.Process]::Start($serverStart)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while (-not (Test-Path -LiteralPath $fixtureReady)) {
        if ($fixtureProcess.HasExited) { throw 'Local deterministic fixture exited before readiness.' }
        if ([DateTime]::UtcNow -gt $deadline) { throw 'Local fixture did not publish readiness.' }
        Start-Sleep -Milliseconds 25
    }
    $fixture = Get-Content -Raw -Encoding UTF8 -LiteralPath $fixtureReady | ConvertFrom-Json
    Start-AlfeSession
    $initial = Read-AlfeInspection
    if (-not $BuildChoicesOnly) {
    $memory.before_open = Measure-AlfeMemory 'calculator before opening Alfe'
    Invoke-PointerClick $window 145 705
    $empty = Wait-Alfe { param($s) $s.pages.alfe.opened } 'open empty chat'
    if (@($empty.pages.alfe.chats).Count -ne 0 -or @($empty.pages.alfe.messages).Count -ne 0 -or $empty.pages.alfe.selected_id -ne '') {
        throw 'Fresh isolated Alfe must show no invented conversation or messages.'
    }
    # Modal background must swallow clicks that would otherwise buy a shop item.
    Invoke-PointerClick $window 75 280 -Right
    Assert-AlfeCharacter $initial (Read-AlfeInspection) 'modal outside click'
    Save-AlfeCase 'empty'
    $memory.empty_modal = Measure-AlfeMemory 'Alfe empty modal'
    $checks.Add('empty state and modal click capture')

    $profiles = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot '../data/disciplines.json') | ConvertFrom-Json
    $disciplines = $profiles.name -split '/'
    Invoke-PointerClick $window 698 474
    $example = Wait-Alfe { param($s) $disciplines -ccontains ($s.pages.alfe.draft -split ' ', 4)[-1] } 'editable build example'
    $buildDraft = $example.pages.alfe.draft
    Invoke-PointerClick $window 1042 474
    $example = Wait-Alfe { param($s) $s.pages.alfe.draft -ne '' -and $s.pages.alfe.draft -cne $buildDraft } 'editable character stats example'
    if ($example.pages.alfe.pending -or @($example.pages.alfe.chats).Count -ne 0) { throw 'Choosing an example must only populate the draft.' }
    $checks.Add('both welcome examples fill the editable input without sending')

    $null = Set-AlfeDraft 'Select this entire draft'
    Invoke-WindowKey $window 0x11
    Press-AlfeKey 0x41
    Invoke-WindowKey $window 0x11 -Up
    Press-AlfeKey 0x08
    if ((Read-AlfeInspection).pages.alfe.draft -cne '') { throw 'Ctrl+A must select the whole draft in the chat composer.' }

    $null = Set-AlfeDraft 'Recommend a Vengeance build'
    Invoke-WindowKey $window 0x10
    Press-AlfeKey 0x0D
    Invoke-WindowKey $window 0x10 -Up
    $constraint = 'with' + [char]0x00A0 + 'Zeal, GCD 1.4, 286 augments, red stim, no reserve, balance, raid mask swap'
    Invoke-UnicodeText $window $constraint
    $draft = Read-AlfeInspection
    $expectedDraft = "Recommend a Vengeance build`n" + $constraint
    if ($draft.pages.alfe.draft -cne $expectedDraft -or $draft.pages.alfe.pending -or @($draft.pages.alfe.chats).Count -ne 0) {
        throw 'Shift+Enter must insert a newline without sending or creating history.'
    }
    $snapshots.draft = $draft
    Save-AlfeCase 'draft-multiline'
    Press-AlfeKey 0x0D
    $revealing = Wait-Alfe { param($s) $s.pages.alfe.revealing -and @($s.pages.alfe.messages | Where-Object role -eq 'assistant').Count -gt 0 } 'first assistant reveal'
    $firstId = $revealing.pages.alfe.selected_id
    $expectedReply = Read-StoredAnswer $firstId
    if ($expectedReply -notmatch 'Vengeance' -or ($expectedReply -split "\n").Count -lt 14) { throw 'Expected a full calculated build preview for the reveal test.' }
    $samplingDeadline = [DateTime]::UtcNow.AddSeconds(4)
    $lastWords = 0
    while ($samples.Count -lt 3) {
        $sample = Read-AlfeInspection
        $assistant = @($sample.pages.alfe.messages | Where-Object role -eq 'assistant')[-1]
        if (-not $sample.pages.alfe.revealing) { throw 'Long assistant response completed before three progressive samples.' }
        if ($assistant.visible_words -gt $lastWords) {
            if (-not $expectedReply.StartsWith($assistant.text,[StringComparison]::Ordinal)) { throw 'Visual reveal is not an exact prefix of the stored reply.' }
            $prefixLength = $assistant.text.Length
            if ($prefixLength -lt $expectedReply.Length -and
                -not [char]::IsWhiteSpace($assistant.text[$prefixLength-1]) -and
                -not [char]::IsWhiteSpace($expectedReply[$prefixLength])) { throw 'Reveal cut through a word.' }
            $samples.Add([ordered]@{ at = [DateTime]::UtcNow.ToString('O'); words = $assistant.visible_words; text = $assistant.text })
            $lastWords = $assistant.visible_words
        }
        if ([DateTime]::UtcNow -gt $samplingDeadline) { throw 'Word reveal did not advance through three distinct visible prefixes.' }
        Start-Sleep -Milliseconds 35
    }
    $editing = Set-AlfeDraft 'Editable while words appear'
    if (-not $editing.pages.alfe.revealing -or $editing.pages.alfe.pending) { throw 'Visual reveal must leave the input available after the request finishes.' }
    Save-AlfeCase 'word-reveal'
    $skipY = 534
    if ($editing.pages.alfe.status -ne '') { $skipY -= 55 }
    Invoke-PointerClick $window 501 $skipY
    $complete = Wait-Alfe { param($s) -not $s.pages.alfe.revealing } 'skip word reveal'
    $fullReply = @($complete.pages.alfe.messages | Where-Object role -eq 'assistant')[-1].text
    if ($fullReply -cne $expectedReply -or $complete.pages.alfe.draft -cne 'Editable while words appear') { throw 'Skip must reveal exact complete Unicode text and retain the editable draft.' }
    Assert-AlfeCharacter $initial $complete 'ordinary text conversation'
    $snapshots.first_complete = $complete
    $memory.loaded_conversation = Measure-AlfeMemory 'Alfe with complete long conversation'
    $checks.Add('Unicode multiline Shift+Enter and Enter send')
    $checks.Add('three increasing word prefixes, active composer during reveal, skip preserves exact text')

    $scrollBottom = 550
    if ($complete.pages.alfe.status -ne '') { $scrollBottom -= 55 }
    Invoke-PointerClick $window 1363 163
    $topDigest = Get-ClientPixelDigest $window 445 171 870 270
    Save-AlfeCase 'long-message-top'
    Invoke-PointerClick $window 1363 ($scrollBottom - 7)
    $bottomDigest = Get-ClientPixelDigest $window 445 171 870 270
    if ($topDigest -eq $bottomDigest) { throw 'Conversation scrollbar did not move the long message pixels.' }
    Save-AlfeCase 'long-message-bottom'
    $checks.Add('long wrapped conversation reaches distinct top and bottom via scrollbar')

    Invoke-PointerClick $window 255 169
    $new = Wait-Alfe { param($s) $s.pages.alfe.selected_id -eq '' -and @($s.pages.alfe.messages).Count -eq 0 } 'new chat'
    if (@($new.pages.alfe.chats).Count -ne 1) { throw 'New chat button must retain history without creating an empty persisted chat.' }
    $null = Set-AlfeDraft 'What can you do?'
    Invoke-PointerClick $window 1266 610
    $second = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object role -eq 'assistant').Count -gt 0 } 'second conversation'
    $secondId = $second.pages.alfe.selected_id
    if ($secondId -eq $firstId -or @($second.pages.alfe.chats).Count -ne 2) { throw 'First send in new chat did not create its own history entry.' }
    $firstIndex = -1
    for ($i=0; $i -lt @($second.pages.alfe.chats).Count; $i++) { if ($second.pages.alfe.chats[$i].id -eq $firstId) { $firstIndex=$i; break } }
    if ($firstIndex -lt 0) { throw 'First chat disappeared from history.' }
    Invoke-PointerClick $window 250 (282 + 84 * $firstIndex)
    $selected = Wait-Alfe { param($s) $s.pages.alfe.selected_id -eq $firstId } 'history selection'
    if ($selected.pages.alfe.revealing -or @($selected.pages.alfe.messages | Where-Object role -eq 'assistant')[-1].text -cne $expectedReply) { throw 'Opening history must show its complete stored response.' }
    Save-AlfeCase 'history-selected'
    Press-AlfeKey 0x1B
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.opened } 'Escape closes chat'
    Invoke-PointerClick $window 145 705
    $reopened = Wait-Alfe { param($s) $s.pages.alfe.opened } 'reopen chat'
    if (@($reopened.pages.alfe.chats).Count -ne 2 -or $reopened.pages.alfe.revealing) { throw 'Reopen lost history or restarted visual reveal.' }
    $checks.Add('new chat, distinct selected history, Escape, reopen without replay')

    Invoke-PointerClick $window 255 169
    $null = Set-AlfeDraft 'Buy two copies of catalog item 0 SMOKE_BUY'
    Invoke-PointerClick $window 1266 610
    $bought = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count -eq 2 } 'real tool purchase'
    if ($bought.bag_catalog_ids[0] -ne 0 -or $bought.bag_catalog_ids[1] -ne 0 -or $bought.pages.balance -ceq $initial.pages.balance) { throw 'Tool purchase did not publish two actual owned copies and debit balance.' }
    if ((Get-FixtureState).tool_results -lt 1) { throw 'Local model did not receive the actual tool result.' }
    $snapshots.bought = $bought
    Save-AlfeCase 'purchased'
    $checks.Add('real prepare_actions purchase: two owned copies, balance debit, tool result')

    $null = Set-AlfeDraft 'Save build SMOKE_SAVE'
    Invoke-PointerClick $window 1266 610
    $savePrompt = Wait-Alfe { param($s) $s.pages.dialog_kind -ieq 'Save' } 'request explicit build name'
    Save-AlfeCase 'save-name-on-top'
    Press-AlfeKey 0x1B
    $saveCancelled = Wait-Alfe { param($s) $s.pages.dialog_kind -ieq 'None' } 'Escape cancels top save dialog'
    if (-not $saveCancelled.pages.alfe.opened -or $saveCancelled.pages.saved_build_count -ne 0) { throw 'Escape must close only the top save prompt and leave unnamed build unsaved.' }
    Assert-AlfeCharacter $bought $saveCancelled 'save prompt cancellation'
    $checks.Add('unnamed save uses existing upper dialog; Escape retains chat and character')

    $null = Set-AlfeDraft 'Buy two copies of catalog item 0 SMOKE_CANCEL'
    Invoke-PointerClick $window 1266 610
    $pending = Wait-Alfe { param($s) $s.pages.alfe.pending -and (Get-FixtureState).delayed_inflight -gt 0 } 'delayed model request'
    $editablePending = Set-AlfeDraft 'Draft survives cancellation'
    if (-not $editablePending.pages.alfe.pending) { throw 'Delayed request ended before pending-input coverage.' }
    Invoke-PointerClick $window 1266 610
    $cancelled = Wait-Alfe { param($s) -not $s.pages.alfe.pending } 'stop delayed request'
    Assert-AlfeCharacter $bought $cancelled 'immediate cancellation'
    $settle = [DateTime]::UtcNow.AddMilliseconds(3300)
    while ([DateTime]::UtcNow -lt $settle) { Start-Sleep -Milliseconds 50 }
    $afterDelay = Read-AlfeInspection
    Assert-AlfeCharacter $bought $afterDelay 'late response after cancellation'
    if ($afterDelay.pages.alfe.draft -cne 'Draft survives cancellation') { throw 'Stop discarded the user draft.' }
    $snapshots.cancelled = $afterDelay
    Save-AlfeCase 'cancelled'
    $checks.Add('pending composer stays editable; Stop and delayed response cannot mutate character')

    # Let the model finish after the player changes the real active character.
    $null = Set-AlfeDraft 'Buy two copies of catalog item 0 SMOKE_RACE'
    Invoke-PointerClick $window 1266 610
    $null = Wait-Alfe { param($s) $s.pages.alfe.pending -and (Get-FixtureState).delayed_inflight -gt 0 } 'race request reaches server'
    Press-AlfeKey 0x1B
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.opened } 'close modal during request'
    Invoke-PointerClick $window 140 344 -Right
    Invoke-PointerClick $window 337 164
    $manual = Read-AlfeInspection
    $manualItem = $manual.visible_catalog_ids[1]
    if ($manualItem -eq 0 -or @($manual.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count -ne 3 -or
        $manual.bag_catalog_ids -notcontains $manualItem -or
        (ConvertTo-Json -Compress @($manual.pages.buffs)) -ceq (ConvertTo-Json -Compress @($bought.pages.buffs))) {
        throw 'Manual race fixture must buy a different item and change a buff through home controls.'
    }
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while ((Get-FixtureState).delayed_finished -lt 1) {
        if ([DateTime]::UtcNow -gt $deadline) { throw 'Delayed race response did not finish.' }
        Start-Sleep -Milliseconds 25
    }
    Start-Sleep -Milliseconds 150
    Invoke-PointerClick $window 145 705
    $stale = Wait-Alfe { param($s) $s.pages.alfe.opened -and -not $s.pages.alfe.pending -and $s.pages.alfe.retryable } 'stale draft rejected'
    Assert-AlfeCharacter $manual $stale 'late draft cannot overwrite manual purchase or buff'
    if (@($stale.pages.alfe.messages | Where-Object role -eq 'error').Count -lt 1) { throw 'Stale turn did not show an error in its chat.' }
    $userCount = @($stale.pages.alfe.messages | Where-Object role -eq 'user').Count
    $snapshots.race_rejected = $stale
    Save-AlfeCase 'stale-character-rejected'
    Invoke-PointerClick $window 1275 526
    $retried = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count -eq 5 } 'retry against current character'
    if (@($retried.bag_catalog_ids | Where-Object { $_ -eq 0 }).Count -ne 4 -or
        @($retried.bag_catalog_ids | Where-Object { $_ -eq $manualItem }).Count -ne 1 -or
        @($retried.pages.alfe.messages | Where-Object role -eq 'user').Count -ne $userCount -or
        (ConvertTo-Json -Compress @($retried.pages.buffs)) -cne (ConvertTo-Json -Compress @($manual.pages.buffs))) {
        throw 'Retry duplicated prior purchases, lost manual changes, or appended a duplicate user turn.'
    }
    $raceRequests = @((Get-FixtureState).requests).Count
    Press-AlfeKey 0x1B
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.opened } 'close successful retry'
    Invoke-PointerClick $window 145 705
    $retryReopened = Wait-Alfe { param($s) $s.pages.alfe.opened } 'reopen successful retry'
    Assert-AlfeCharacter $retried $retryReopened 'successful retry history is not replayed'
    if (@((Get-FixtureState).requests).Count -ne $raceRequests) { throw 'Opening successful retry replayed a model request.' }
    $snapshots.race_retry = $retried
    $checks.Add('late prepare_actions rejected after manual purchase and buff change; Retry applies two copies once without losing manual changes')

    # Full Vengeance build, actual save confirmation, reset and real library restore.
    Invoke-PointerClick $window 255 169
    $null = Set-AlfeDraft 'Build Vengeance with GCD 1.4, 286 augments, Fortune, red stim, no reserve, balance, raid mask swap'
    Invoke-PointerClick $window 1266 610
    $fullBuild = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.gear_catalog_ids | Where-Object { $_ -ge 0 }).Count -eq 14 } 'real full Vengeance build'
    $pieces = @($fullBuild.gear_catalog_ids | ForEach-Object { $bundledCatalog[$_] })
    $converted = @($pieces | Where-Object { $_.name -match '^Kalikoran .+ \((Accuracy|Critical|Alacrity|Shield|Absorb)\)$' })
    if (@($pieces | Where-Object rating -ne 380).Count -ne 0 -or $converted.Count -ne 0) {
        throw 'This balanced Vengeance build can meet both floors with stock rating-380 equipment.'
    }
    $details = @($fullBuild.pages.alfe.displayed_equipment)
    $alacrity = 0
    foreach ($piece in $details) {
        if ($piece.detail -match '(?m)^Alacrity Rating: \+(\d+)') { $alacrity += [int]$Matches[1] }
    }
    if ($fullBuild.accuracy -lt 2862 -or $alacrity -lt 2182 -or $details[0].detail -match '(?m)^Accuracy Rating: \+[1-9]') {
        throw "Balanced raid-mask Vengeance must reach both floors without helmet Accuracy. Got $($fullBuild.accuracy) Accuracy and $alacrity Alacrity."
    }
    if (@($fullBuild.pages.alfe.displayed_equipment | Where-Object { $_.detail -match '(?m)^Augment: .*Augment' }).Count -ne 14 -or
        @($fullBuild.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count -ne 0) { throw 'Default Vengeance must equip all 14 slots with installed augments and leave no purchased leftovers.' }
    $snapshots.full_vengeance = $fullBuild
    Save-AlfeCase 'full-vengeance'
    $null = Set-AlfeDraft 'Save this build'
    Invoke-PointerClick $window 1266 610
    $null = Wait-Alfe { param($s) $s.pages.dialog_kind -ieq 'Save' } 'full build save prompt'
    Invoke-PointerClick $window 650 365
    $savedName = 'Vengeance smoke ' + [char]0x03A9
    Invoke-UnicodeText $window $savedName
    $saveEntered = Read-AlfeInspection
    if ($saveEntered.pages.dialog_value -cne $savedName) { throw 'Confirmed full build save must preserve the entered Unicode name.' }
    Invoke-PointerClick $window 590 460
    $savedFull = Wait-Alfe { param($s) $s.pages.dialog_kind -ieq 'None' -and @($s.pages.alfe.messages | Where-Object { $_.role -eq 'tool' -and $_.text -match '[a-f0-9]{32}' }).Count -gt 0 } 'confirm full build save'
    Assert-AlfeCharacter $fullBuild $savedFull 'save full build'
    Press-AlfeKey 0x1B
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.opened } 'close after save'
    Invoke-PointerClick $window 1370 705
    $null = Wait-Alfe { param($s) $s.pages.dialog_kind -ieq 'ResetCharacter' } 'reset full build confirmation'
    Invoke-PointerClick $window 590 460
    $resetFull = Wait-Alfe { param($s) $s.pages.dialog_kind -ieq 'None' } 'reset full build'
    Assert-AlfeCharacter $initial $resetFull 'reset before library restore'
    Invoke-PointerClick $window 850 54
    $library = Wait-Alfe { param($s) $s.pages.active_page -ieq 'Builds' -and $s.pages.saved_build_count -eq 1 } 'saved build library'
    if ($library.pages.saved_builds[0].name -cne $savedName) { throw 'Saved full build row has the wrong name.' }
    Invoke-PointerClick $window 1024 260
    $restoredFull = Wait-Alfe { param($s) $s.pages.active_page -ieq 'Home' } 'restore saved full build'
    Assert-AlfeCharacter $fullBuild $restoredFull 'library restores full Vengeance'
    if ((ConvertTo-Json -Compress @($fullBuild.pages.alfe.displayed_equipment)) -cne
        (ConvertTo-Json -Compress @($restoredFull.pages.alfe.displayed_equipment))) { throw 'Library restore lost installed modifications or equipment details.' }
    $snapshots.full_vengeance_restored = $restoredFull
    Save-AlfeCase 'full-vengeance-restored'
    $checks.Add('Vengeance 14 equipped slots and 14 augments; Unicode Save confirmation; reset and library restore exact equipment, modifications, stats, balance and buffs')

    # Build empty augment sockets, then purchase two distinct copies and install one.
    Invoke-PointerClick $window 145 705
    $null = Set-AlfeDraft 'Build Vengeance without augments with Zeal, GCD 1.4, red stim, no reserve, balance, raid mask swap'
    Invoke-PointerClick $window 1266 610
    $withoutAugments = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.gear_catalog_ids | Where-Object { $_ -ge 0 }).Count -eq 14 -and
        @($s.pages.alfe.displayed_equipment | Where-Object { $_.detail -match '(?m)^Augment: .*Augment' }).Count -eq 0 } 'full build without augments'
    $null = Set-AlfeDraft 'Buy two Advanced Accuracy Augment 74 and install one in helmet SMOKE_AUGMENTS'
    Invoke-PointerClick $window 1266 610
    $installed = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and $s.pages.alfe.displayed_equipment[0].detail -match '(?m)^Augment: Advanced Accuracy Augment 74' } 'buy two and install one augment'
    $augmentFacts = (Get-FixtureState).augment_result
    if ($null -eq $augmentFacts -or @($augmentFacts.bought_ids).Count -ne 2 -or $augmentFacts.bought_ids[0] -eq $augmentFacts.bought_ids[1] -or
        @($installed.bag_catalog_ids | Where-Object { $_ -eq $augmentFacts.item }).Count -ne 1 -or
        @($installed.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count -ne 1) { throw 'Purchase/install must leave exactly one distinct purchased augment in the bag.' }
    $remainingIds = @($augmentFacts.character.inventory | ForEach-Object { $_.item.id })
    $helmetInstalled = @($augmentFacts.character.equipment[0].item.installed | Where-Object { $null -ne $_ })
    if ($remainingIds -notcontains $augmentFacts.bought_ids[1] -or $remainingIds -contains $augmentFacts.bought_ids[0] -or
        @($helmetInstalled | Where-Object { $_.id -eq $augmentFacts.bought_ids[0] }).Count -ne 1) { throw 'Actual tool result did not preserve distinct owned-copy IDs through installation.' }
    if ($installed.accuracy -le $withoutAugments.accuracy) { throw 'Installed Accuracy augment did not change the displayed computed rating.' }
    $snapshots.two_augments_one_installed = $installed
    Save-AlfeCase 'two-augments-one-installed'
    $checks.Add('full no-augment build; grounded catalog search; two distinct owned augments; one installed in helmet and one retained in bag; live Accuracy change')

    # A fresh application must read stored conversations from SQLite, with complete text.
    $chatCount = @($installed.pages.alfe.chats).Count
    $requestCount = @((Get-FixtureState).requests).Count
    Stop-LaunchedTree $process
    $process.Dispose()
    $process = $null
    Start-AlfeSession
    Invoke-PointerClick $window 145 705
    $persisted = Wait-Alfe { param($s) $s.pages.alfe.opened -and @($s.pages.alfe.chats).Count -eq $chatCount } 'SQLite history after restart'
    $firstIndex = -1
    for ($i=0; $i -lt @($persisted.pages.alfe.chats).Count; $i++) { if ($persisted.pages.alfe.chats[$i].id -eq $firstId) { $firstIndex=$i; break } }
    if ($firstIndex -lt 0 -or $firstIndex -ge 4) { throw 'Expected original chat must remain reachable in the visible history.' }
    Invoke-PointerClick $window 250 (282 + 84 * $firstIndex)
    $restored = Wait-Alfe { param($s) $s.pages.alfe.selected_id -eq $firstId } 'stored full text after restart'
    if ($restored.pages.alfe.revealing -or @($restored.pages.alfe.messages | Where-Object role -eq 'assistant')[-1].text -cne $expectedReply) { throw 'SQLite reopen lost exact complete assistant text.' }
    Assert-AlfeCharacter $initial $restored 'new process defaults and history replay'
    if (@((Get-FixtureState).requests).Count -ne $requestCount) { throw 'Opening stored history unexpectedly called the model or replayed a tool.' }
    $snapshots.persisted = $restored
    Save-AlfeCase 'persisted-complete'
    $checks.Add('fresh-process SQLite history, exact complete text, no model request or tool replay')

    Invoke-PointerClick $window 255 169
    Invoke-PointerClick $window 870 423
    $help = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object role -eq 'assistant').Count -eq 1 } 'capabilities button'
    if ((Read-StoredAnswer $help.pages.alfe.selected_id) -notmatch 'DPS' -or @((Get-FixtureState).requests).Count -ne $requestCount) {
        throw 'Capabilities must explain the combat limit locally.'
    }
    Assert-AlfeCharacter $restored $help 'local capabilities'
    $checks.Add('help button explains capabilities and combat DPS limit locally')

    $null = Set-AlfeDraft 'Build Vengeance with GCD 1.4, 286 augments, Fortune, red stim, no reserve, balance, raid mask swap'
    Invoke-PointerClick $window 1266 610
    $built = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and $s.pages.alfe.undo_id -ne '' } 'applied build has undo'
    Press-AlfeKey 0x1B
    $null = Wait-Alfe { param($s) -not $s.pages.alfe.opened } 'visit current equipment'
    # Choose an equipped accuracy piece from the slots allowed for DPS, in screen coordinates.
    $slotCenters = [ordered]@{'2' = @(988,440); '3' = @(1030,440); '4' = @(946,482); '6' = @(1030,482); '9' = @(946,586)}
    $accuracySlot = -1
    foreach ($slot in $slotCenters.Keys) {
        $piece = $bundledCatalog[$built.gear_catalog_ids[[int]$slot]]
        if ($piece.statmodifiers -match 'Accuracy Rating: [1-9]\d*') { $accuracySlot = [int]$slot; break }
    }
    if ($accuracySlot -lt 0) { throw 'The baseline build has no equipped accuracy piece in the permitted slots.' }
    $center = $slotCenters[[string]$accuracySlot]
    Invoke-PointerClick $window $center[0] $center[1] -Right
    $partial = Wait-Alfe { param($s) $s.gear_catalog_ids[$accuracySlot] -lt 0 -and $s.pages.alfe.undo_id -eq '' } 'manual gear change invalidates old undo'
    if ($partial.accuracy -ge 2862) { throw 'Removing the accuracy piece must put the character below 110%.' }
    Invoke-PointerClick $window 145 705
    $null = Set-AlfeDraft 'Improve my current Vengeance build, keep both implants. What is the cheapest way to reach a 1.4s GCD and the accuracy target?'
    Invoke-PointerClick $window 1266 610
    $preview = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object { $_.choices_active -and $_.options -contains 'Apply changes' }).Count -eq 1 } 'refit offers apply and keep'
    Show-EndOfReply $preview
    Assert-AlfeCharacter $partial $preview 'current gear preview is read only'
    $forecast = Read-StoredAnswer $preview.pages.alfe.selected_id
    if ($forecast -notmatch '0 credits' -or $forecast -notmatch 'Implant 2' -or $forecast -notmatch 'Accuracy' -or $forecast -notmatch '1.4s') { throw 'Missing gear, price or threshold in preview.' }
    Invoke-PointerClick $window 489 503
    $applied = Wait-Alfe { param($s) -not $s.pages.alfe.pending -and $s.gear_catalog_ids[$accuracySlot] -ge 0 -and $s.pages.alfe.undo_id -ne '' } 'apply offered bag item'
    Assert-AlfeCharacter $built $applied 'zero-cost refit closes the actual shortfall'
    if ((Read-StoredAnswer $applied.pages.alfe.selected_id) -notmatch 'applied in the calculator') { throw 'Missing actual application receipt.' }
    Show-EndOfReply $applied
    Save-AlfeCase 'refit-applied'
    Invoke-PointerClick $window 557 503
    $undone = Wait-Alfe { param($s) $s.gear_catalog_ids[$accuracySlot] -lt 0 -and $s.pages.alfe.undo_id -eq '' } 'undo returns the removed accuracy piece to the bag'
    Assert-AlfeCharacter $partial $undone 'undo the refit'
    if ((ConvertTo-Json -Compress @($partial.pages.alfe.displayed_equipment)) -cne (ConvertTo-Json -Compress @($undone.pages.alfe.displayed_equipment))) {
        throw 'Undo did not restore the equipped items and installed modifications.'
    }
    $checks.Add('manual changes invalidate undo; refit locks implants, previews free bag gear, applies on click and rolls back on click')
    }

    . "$PSScriptRoot/alfe-build-choices-cases.ps1"
    Invoke-BuildChoicesAcceptance

    $result = [ordered]@{
        passed = $true; mode = 'real Windows pointer and Unicode keyboard with deterministic local HTTP model'
        executable = $Executable; executable_sha256 = $ExecutableSha256
        scale_factor = $ScaleFactor; client_size = $clientSize
        isolated_data_directory = $dataDirectory; measure_directory = $directory
        fixture_base_url = $fixture.base_url; fixture_log = $fixtureLog; fixture_state = Get-FixtureState
        memory = $memory; memory_units = 'MB fields use 1048576 bytes; one application PID only'
        word_reveal_samples = @($samples); snapshots = $snapshots; checks = @($checks)
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    [IO.File]::WriteAllText($OutputPath,(ConvertTo-Json $result -Depth 14))
    Write-Output "Alfe smoke passed: $OutputPath"
} catch {
    Save-SmokeScreenshot $process '-failed'
    $failure = [ordered]@{ passed = $false; error = $_.Exception.Message; executable = $Executable; executable_sha256 = $ExecutableSha256; scale_factor = $ScaleFactor; isolated_data_directory = $dataDirectory; measure_directory = $directory; checks = @($checks); snapshots = $snapshots }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    [IO.File]::WriteAllText($OutputPath,(ConvertTo-Json $failure -Depth 14))
    throw
} finally {
    if ($null -ne $process) { Stop-LaunchedTree $process; $process.Dispose() }
    if ($null -ne $fixtureProcess) { Stop-LaunchedTree $fixtureProcess; $fixtureProcess.Dispose() }
}
