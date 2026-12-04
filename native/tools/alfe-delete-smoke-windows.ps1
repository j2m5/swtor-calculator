# Confirmed single-chat deletion through real Windows input and read-only inspection.
# Uses only a fresh temporary database and a loopback model; never existing app data.
[CmdletBinding()]
param(
    [string]$Executable = '',
    [string]$OutputPath = '',
    [ValidateRange(1,120)][int]$TimeoutSeconds = 15
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '../target/alfe-preview/release/swtor-calculator.exe' }
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '../target/alfe-delete-smoke.json' }
$OutputPath = [IO.Path]::GetFullPath($OutputPath)
. "$PSScriptRoot/builds-smoke-windows.ps1" -Executable $Executable -OutputPath $OutputPath -TimeoutSeconds $TimeoutSeconds -HelpersOnly

function Read-DeleteState { return Read-Inspection $process $directory }
function Wait-DeleteState([scriptblock]$Condition,[string]$Phase) {
    $script:phase = $Phase
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        $state = Read-DeleteState
        if (& $Condition $state) { return $state }
        if ([DateTime]::UtcNow -gt $deadline) { throw "Timed out during ${Phase}: dialog=$($state.pages.dialog_kind), chats=$(@($state.pages.alfe.chats).Count), selected=$($state.pages.alfe.selected_id), pending=$($state.pages.alfe.pending), revealing=$($state.pages.alfe.revealing), saved=$($state.pages.saved_build_count)." }
        Start-Sleep -Milliseconds 25
    } while ($true)
}
function Press-DeleteKey([uint16]$Key) {
    Invoke-WindowKey $window $Key
    Invoke-WindowKey $window $Key -Up
}
function Set-DeleteDraft([string]$Text) {
    $previous = (Read-DeleteState).pages.alfe.draft
    Invoke-PointerClick $window 660 591
    Invoke-UnicodeText $window $Text $previous.Length
    if ((Read-DeleteState).pages.alfe.draft -cne $Text) { throw 'Real composer did not preserve typed draft.' }
}
function Get-FixtureState { return Invoke-RestMethod -Uri $fixture.state_url -Method Get }
function Find-ChatRow([string]$Id) {
    $chats = @((Read-DeleteState).pages.alfe.chats)
    for ($i=0; $i -lt $chats.Count; $i++) { if ($chats[$i].id -ceq $Id) { return $i } }
    throw "Chat $Id is absent from visible history."
}
function Select-DeleteChat([string]$Id) {
    $row = Find-ChatRow $Id
    Invoke-PointerClick $window 250 (282 + 84 * $row)
    $null = Wait-DeleteState { param($s) $s.pages.alfe.selected_id -ceq $Id } 'select history row'
}
function Open-DeleteDialog([string]$Id) {
    $row = Find-ChatRow $Id
    Invoke-PointerClick $window 355 (270 + 84 * $row)
    $script:phase = 'trash button opens DeleteChat confirmation'
    $state = Read-DeleteState
    if ($state.pages.dialog_kind -ine 'DeleteChat') { throw "Trash button must open DeleteChat confirmation; actual dialog: $($state.pages.dialog_kind)." }
    return $state
}
function Assert-DeleteCharacter($Expected,$Actual,[string]$Phase) {
    foreach ($field in @('bag_catalog_ids','gear_catalog_ids','accuracy')) {
        if ((ConvertTo-Json -Compress $Expected.$field) -cne (ConvertTo-Json -Compress $Actual.$field)) { throw "Character $field changed during $Phase." }
    }
    foreach ($field in @('balance','buffs','saved_builds','saved_build_count')) {
        if ((ConvertTo-Json -Compress $Expected.pages.$field -Depth 8) -cne (ConvertTo-Json -Compress $Actual.pages.$field -Depth 8)) { throw "Character/library $field changed during $Phase." }
    }
}
function Assert-DeleteConversation($Expected,$Actual,[string]$Phase) {
    foreach ($field in @('selected_id','draft','chats','messages')) {
        if ((ConvertTo-Json -Compress $Expected.pages.alfe.$field -Depth 8) -cne (ConvertTo-Json -Compress $Actual.pages.alfe.$field -Depth 8)) { throw "Conversation $field changed during $Phase." }
    }
}
function Save-DeleteCase([string]$Name) {
    [SwtorMeasureWindow]::Move($window,20,720)
    Save-SmokeScreenshot $process ('-' + $Name)
}
function Start-DeleteSession {
    $script:directory = Join-Path $dataDirectory ('measure-' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($directory)
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = $directory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $start.EnvironmentVariables['SWTOR_DATA_DIR'] = $dataDirectory
    $start.EnvironmentVariables['ALFE_BASE_URL'] = $fixture.base_url
    $start.EnvironmentVariables['ALFE_MODEL'] = 'fixture'
    $start.EnvironmentVariables['ALFE_TIMEOUT_MS'] = '10000'
    $start.EnvironmentVariables['SLINT_SCALE_FACTOR'] = '1'
    $script:process = [Diagnostics.Process]::Start($start)
    $null = Wait-Acknowledgement $process $directory 'ready' 0
    $process.Refresh()
    $script:window = $process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Chat-delete smoke has no native window.' }
    [void][SwtorMeasureWindow]::ShowWindow($window,9)
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 300
}

$dataDirectory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-chat-delete-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($dataDirectory)
$fixtureReady = Join-Path $dataDirectory 'fixture-ready.json'
$fixtureLog = Join-Path $dataDirectory 'fixture-requests.jsonl'
$process = $null
$fixtureProcess = $null
$checks = [Collections.Generic.List[string]]::new()
$snapshots = [ordered]@{}
$passed = $false
$failure = $null
$phase = 'start isolated fixture'
try {
    $serverStart = [Diagnostics.ProcessStartInfo]::new((Get-Command node -ErrorAction Stop).Source)
    $serverStart.UseShellExecute = $false
    $serverStart.CreateNoWindow = $true
    $fixtureScript = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot 'alfe-fixture.mjs'))
    $serverStart.Arguments = '"' + $fixtureScript + '" --ready "' + $fixtureReady + '" --log "' + $fixtureLog + '"'
    $fixtureProcess = [Diagnostics.Process]::Start($serverStart)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while (-not (Test-Path -LiteralPath $fixtureReady)) {
        if ($fixtureProcess.HasExited -or [DateTime]::UtcNow -gt $deadline) { throw 'Local model fixture did not become ready.' }
        Start-Sleep -Milliseconds 25
    }
    $fixture = Get-Content -Raw -Encoding UTF8 -LiteralPath $fixtureReady | ConvertFrom-Json
    Start-DeleteSession

    # A real equipped item and a saved library row make accidental data clearing visible.
    Invoke-PointerClick $window 52 207
    Invoke-PointerClick $window 84 244
    Invoke-PointerClick $window 700 210
    Invoke-PointerClick $window 225 207
    Invoke-PointerClick $window 214 244
    Invoke-PointerClick $window 700 210
    Invoke-PointerClick $window 140 280 -Right
    Invoke-PointerClick $window 140 280 -Right
    Invoke-PointerClick $window 1133 127 -Right
    Invoke-PointerClick $window 1215 705
    $null = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'Save' } 'prepare saved build'
    Invoke-PointerClick $window 650 365
    Invoke-UnicodeText $window 'Chat deletion survivor'
    Invoke-PointerClick $window 590 460
    $null = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' } 'saved build dialog closes'
    Invoke-PointerClick $window 850 54
    $prepared = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' -and $s.pages.saved_build_count -eq 1 } 'saved build created'
    if (@($prepared.gear_catalog_ids | Where-Object { $_ -ge 0 }).Count -lt 1) { throw 'Gear fixture did not equip an item.' }
    Invoke-PointerClick $window 485 53

    Invoke-PointerClick $window 145 705
    $null = Wait-DeleteState { param($s) $s.pages.alfe.opened } 'open Alfe'
    Set-DeleteDraft 'Shared conversation title SMOKE_DELETE'
    Press-DeleteKey 0x0D
    $first = Wait-DeleteState { param($s) -not $s.pages.alfe.pending -and @($s.pages.alfe.messages | Where-Object role -eq 'assistant').Count -eq 1 } 'first completed chat'
    $firstId = $first.pages.alfe.selected_id
    # Short reply reveal must finish before comparing full message inspection snapshots.
    $beforeCancel = Wait-DeleteState { param($s) -not $s.pages.alfe.revealing } 'first reply reveal'
    $null = Open-DeleteDialog $firstId
    Save-DeleteCase 'confirmation'
    Invoke-PointerClick $window 745 460
    $cancelled = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' } 'cancel deletion'
    Assert-DeleteConversation $beforeCancel $cancelled 'cancel'
    if (@($cancelled.pages.alfe.chats).Count -ne 1 -or $cancelled.pages.alfe.selected_id -cne $firstId) { throw 'Cancel removed or deselected history.' }
    $null = Open-DeleteDialog $firstId
    Press-DeleteKey 0x1B
    $escaped = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' } 'Escape deletion'
    Assert-DeleteConversation $cancelled $escaped 'Escape'
    if (-not $escaped.pages.alfe.opened) { throw 'Escape from confirmation also closed Alfe.' }
    $checks.Add('trash opens confirmation; Cancel and Escape preserve history and keep Alfe open')

    Invoke-PointerClick $window 255 169
    Set-DeleteDraft 'Shared conversation title SMOKE_DELETE'
    Press-DeleteKey 0x0D
    $second = Wait-DeleteState { param($s) -not $s.pages.alfe.pending -and -not $s.pages.alfe.revealing -and @($s.pages.alfe.chats).Count -eq 2 } 'second similarly titled chat'
    $secondId = $second.pages.alfe.selected_id
    if ($firstId -ceq $secondId -or $second.pages.alfe.chats[0].title -cne $second.pages.alfe.chats[1].title) { throw 'Duplicate-title fixture must contain two distinct IDs with identical visible titles.' }
    Invoke-PointerClick $window 255 169
    Set-DeleteDraft 'Unsent new chat draft'
    Select-DeleteChat $firstId
    Set-DeleteDraft 'Selected conversation draft'
    $beforeOther = Read-DeleteState
    $null = Open-DeleteDialog $secondId
    Invoke-PointerClick $window 590 460
    $afterOther = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' -and @($s.pages.alfe.chats).Count -eq 1 } 'confirm other chat deletion'
    foreach ($field in @('selected_id','draft','messages')) {
        if ((ConvertTo-Json -Compress $beforeOther.pages.alfe.$field -Depth 8) -cne (ConvertTo-Json -Compress $afterOther.pages.alfe.$field -Depth 8)) { throw "Deleting different chat changed selected $field." }
    }
    if ($afterOther.pages.alfe.chats[0].id -cne $firstId) { throw 'Wrong duplicate-title conversation deleted.' }
    Assert-DeleteCharacter $prepared $afterOther 'other chat deletion'
    $checks.Add('deleting another identically titled chat preserves selected ID, messages, draft, gear and saved library')
    $null = Open-DeleteDialog $firstId
    Invoke-PointerClick $window 590 460
    $welcome = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' -and $s.pages.alfe.selected_id -eq '' -and @($s.pages.alfe.chats).Count -eq 0 } 'delete selected last chat'
    if (@($welcome.pages.alfe.messages).Count -ne 0 -or $welcome.pages.alfe.draft -cne 'Unsent new chat draft' -or -not $welcome.pages.alfe.opened) { throw 'Deleting selected chat must return to welcome and restore the unsent new-chat draft.' }
    Assert-DeleteCharacter $prepared $welcome 'last chat deletion'
    $snapshots.welcome = $welcome
    Save-DeleteCase 'welcome-after-delete'
    $checks.Add('confirmed selected last-chat deletion shows welcome and restores unsent new-chat draft')

    Stop-LaunchedTree $process
    $process.Dispose()
    $process = $null
    Start-DeleteSession
    Invoke-PointerClick $window 850 54
    $null = Wait-DeleteState { param($s) $s.pages.saved_build_count -eq 1 } 'reopened library populated'
    Invoke-PointerClick $window 485 53
    Invoke-PointerClick $window 145 705
    $reopened = Wait-DeleteState { param($s) $s.pages.alfe.opened } 'reopen after deleting last chat'
    if (@($reopened.pages.alfe.chats).Count -ne 0 -or @($reopened.pages.alfe.messages).Count -ne 0) { throw 'Deleted chat reappeared after reopening application.' }
    if ($reopened.pages.saved_build_count -ne 1 -or $reopened.pages.saved_builds[0].key -cne $prepared.pages.saved_builds[0].key) { throw 'Chat deletion lost saved library row across restart.' }
    Press-DeleteKey 0x1B
    Invoke-PointerClick $window 850 54
    Invoke-PointerClick $window 1024 260
    $restored = Read-DeleteState
    Assert-DeleteCharacter $prepared $restored 'restore saved gear after restart'
    Invoke-PointerClick $window 145 705
    $null = Wait-DeleteState { param($s) $s.pages.alfe.opened } 'reopen restored gear chat'
    $checks.Add('last chat stays deleted after process restart; saved library restores exact surviving gear')

    # Canceling a delete dialog must allow the existing delayed mutating turn to complete.
    Set-DeleteDraft 'Buy two copies of catalog item 0 SMOKE_DELETEDELAY'
    Press-DeleteKey 0x0D
    $pendingCancel = Wait-DeleteState { param($s) $s.pages.alfe.pending -and (Get-FixtureState).delayed_inflight -gt 0 } 'pending cancel-dialog request reaches fixture'
    $pendingId = $pendingCancel.pages.alfe.selected_id
    $null = Open-DeleteDialog $pendingId
    Invoke-PointerClick $window 745 460
    $continued = Wait-DeleteState { param($s) -not $s.pages.alfe.pending -and @($s.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count -eq @($restored.bag_catalog_ids | Where-Object { $_ -ge 0 }).Count + 2 } 'cancel dialog permits delayed mutating result'
    if ($continued.pages.alfe.selected_id -cne $pendingId -or @($continued.pages.alfe.messages | Where-Object role -eq 'assistant').Count -eq 0) { throw 'Canceling deletion lost the pending conversation reply.' }
    $checks.Add('Cancel on pending chat allows delayed prepare_actions to finish and purchase exactly two copies')
    $null = Wait-DeleteState { param($s) -not $s.pages.alfe.revealing } 'cancelled-dialog reply reveal'
    Invoke-PointerClick $window 255 169
    Set-DeleteDraft 'Buy two copies of catalog item 0 SMOKE_DELETEDELAY'
    Press-DeleteKey 0x0D
    $pendingDelete = Wait-DeleteState { param($s) $s.pages.alfe.pending -and (Get-FixtureState).delayed_inflight -gt 0 } 'pending delete request reaches fixture'
    $deletedPendingId = $pendingDelete.pages.alfe.selected_id
    $beforePendingDelete = Read-DeleteState
    $toolsBeforeDelete = (Get-FixtureState).tool_results
    $null = Open-DeleteDialog $deletedPendingId
    Invoke-PointerClick $window 590 460
    $stopped = Wait-DeleteState { param($s) $s.pages.dialog_kind -ieq 'None' -and -not $s.pages.alfe.pending -and $s.pages.alfe.selected_id -eq '' } 'confirm deletion stops pending job'
    Assert-DeleteCharacter $beforePendingDelete $stopped 'pending deletion'
    # Longer than fixture delay: ensure neither a late tool mutation nor history resurrection.
    Start-Sleep -Milliseconds 3400
    $late = Read-DeleteState
    Assert-DeleteCharacter $beforePendingDelete $late 'late mutating result after deletion'
    if (@($late.pages.alfe.chats | Where-Object id -eq $deletedPendingId).Count -ne 0 -or $late.pages.alfe.pending -or @($late.pages.alfe.messages).Count -ne 0 -or (Get-FixtureState).tool_results -ne $toolsBeforeDelete) { throw 'Deleted pending turn resurrected history or executed a late tool result.' }
    $snapshots.late_deleted_result = $late
    Save-DeleteCase 'pending-deleted-settled'
    $checks.Add('Confirm stops pending job; delayed mutating reply cannot change gear, execute tools or resurrect deleted chat')
    Select-DeleteChat $pendingId
    $survivor = Read-DeleteState
    if (@($survivor.pages.alfe.messages | Where-Object role -eq 'assistant').Count -eq 0) { throw 'Deleting pending chat damaged completed surviving conversation.' }
    $snapshots.completed_survivor = $survivor
    $passed = $true
} catch {
    $failure = $_.Exception.Message
    if ($null -ne $process) { try { Save-DeleteCase 'failed' } catch { Write-Warning "Screenshot unavailable: $_" } }
} finally {
    $fixtureState = $null
    if (Get-Variable fixture -ErrorAction SilentlyContinue) { try { $fixtureState = Get-FixtureState } catch {} }
    $result = [ordered]@{
        passed = $passed; phase = $phase; failure = $failure
        mode = 'real Windows pointer/Unicode keyboard; isolated SQLite; deterministic loopback HTTP model'
        executable = $Executable; executable_sha256 = $ExecutableSha256
        isolated_data_directory = $dataDirectory; measure_directory = $(if (Get-Variable directory -ErrorAction SilentlyContinue) { $directory } else { $null })
        fixture_log = $fixtureLog; fixture_state = $fixtureState; checks = @($checks); snapshots = $snapshots
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    [IO.File]::WriteAllText($OutputPath,(ConvertTo-Json $result -Depth 16))
    if ($null -ne $process) { Stop-LaunchedTree $process; $process.Dispose() }
    if ($null -ne $fixtureProcess) { Stop-LaunchedTree $fixtureProcess; $fixtureProcess.Dispose() }
}
if (-not $passed) { throw "Chat deletion smoke failed during ${phase}: $failure (report: $OutputPath)" }
Write-Output "Chat deletion smoke passed: $OutputPath"
