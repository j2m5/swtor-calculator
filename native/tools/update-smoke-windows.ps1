# Exercise an update between signed consecutive betas through the ordinary pointer UI.
# Only supplied signed ZIPs, isolated synthetic .env/SQLite, and a loopback server are used.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$FromArchive,
    [Parameter(Mandatory)][string]$ToArchive,
    [string]$OutputPath = '',
    [switch]$KeepTemp,
    [ValidateRange(5,120)][int]$TimeoutSeconds = 45
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '../target/windows-update-smoke.json' }
$OutputPath = [IO.Path]::GetFullPath($OutputPath)
$FromArchive = (Resolve-Path -LiteralPath $FromArchive).ProviderPath
$ToArchive = (Resolve-Path -LiteralPath $ToArchive).ProviderPath
Add-Type -AssemblyName System.IO.Compression.FileSystem

# A unique temp root contains every app, helper, model fixture and data profile.
$tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$privateRoot = Join-Path $tempParent ('swtor update ' + [char]0x03A9 + ' ' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($privateRoot)
$installDirectory = Join-Path $privateRoot ('installed ' + [char]0x03B2)
$referenceDirectory = Join-Path $privateRoot 'next archive reference'
$dataDirectory = Join-Path $privateRoot 'isolated data'
$fixtureReady = Join-Path $privateRoot 'fixture-ready.json'
$fixtureLog = Join-Path $privateRoot 'fixture-requests.jsonl'
$process = $null
$fixtureProcess = $null
$ownedProcesses = [Collections.Generic.List[object]]::new()
$checks = [Collections.Generic.List[string]]::new()
$snapshots = [ordered]@{}
$identities = [Collections.Generic.List[object]]::new()
$screenshots = [Collections.Generic.List[string]]::new()
$evidence = [ordered]@{}
$failure = $null
$fixture = $null

function Expand-PrivateArchive([string]$Archive, [string]$Destination) {
    [void][IO.Directory]::CreateDirectory($Destination)
    $zip = [IO.Compression.ZipFile]::OpenRead($Archive)
    try {
        $names = @($zip.Entries | ForEach-Object { $_.FullName })
        $expected = @('swtor-calculator.exe', 'README.txt')
        # Published beta.1–3 carried a blank template. Accept it only in the source archive.
        if ($Archive -ceq $FromArchive -and [IO.Path]::GetFileName($Archive) -cmatch '^swtor-calculator-0\.2\.0-beta\.[1-3]-windows-x64\.zip$') {
            $expected += 'env.example'
        }
        if ($names.Count -ne $expected.Count -or (Compare-Object $expected $names -CaseSensitive)) {
            throw 'Signed archive must contain only the EXE and README.txt at its root.'
        }
        foreach ($entry in $zip.Entries) {
            if ($entry.Length -eq 0) { throw 'Archive contains an empty distribution file.' }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $Destination $entry.FullName))
        }
    } finally { $zip.Dispose() }
}
function Read-UpdateInspection {
    $state = Read-Inspection $process $directory
    if (-not $state.pages.PSObject.Properties['update']) { throw 'App lacks the opted-in update inspection bridge.' }
    return $state
}
function Wait-UpdateState([scriptblock]$Condition, [string]$Phase) {
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        $state = Read-UpdateInspection
        if (& $Condition $state) { return $state }
        if ([DateTime]::UtcNow -gt $deadline) {
            throw "Timed out during ${Phase}: $(ConvertTo-Json -Compress $state.pages.update -Depth 5)"
        }
        Start-Sleep -Milliseconds 50
    } while ($true)
}
function Press-UpdateKey([uint16]$Key) {
    Invoke-WindowKey $window $Key
    Invoke-WindowKey $window $Key -Up
}
function Save-UpdateCase([string]$Name) {
    [SwtorMeasureWindow]::Move($window,20,720)
    Start-Sleep -Milliseconds 100
    Save-SmokeScreenshot $process ('-' + $Name)
    $imagePath = Join-Path ([IO.Path]::GetDirectoryName($OutputPath)) ([IO.Path]::GetFileNameWithoutExtension($OutputPath) + '-' + $Name + '.png')
    if (-not (Test-Path -LiteralPath $imagePath)) { throw "Actual own-window screenshot was not saved: $Name" }
    $screenshots.Add($imagePath)
    if ($Name -in @('before-update-offer','updated-loaded-build')) {
        # Include the actual native version caption for the before/after evidence.
        $rect = New-Object 'SwtorUpdateWindow+Rect'
        if (-not [SwtorUpdateWindow]::GetWindowRect($window,[ref]$rect)) { throw 'Cannot inspect own native window frame.' }
        $frame = [Drawing.Bitmap]::new($rect.right-$rect.left,$rect.bottom-$rect.top)
        try {
            $graphics = [Drawing.Graphics]::FromImage($frame)
            try { $graphics.CopyFromScreen($rect.left,$rect.top,0,0,$frame.Size) } finally { $graphics.Dispose() }
            $framePath = [IO.Path]::ChangeExtension($imagePath,$null) + '-frame.png'
            $frame.Save($framePath,[Drawing.Imaging.ImageFormat]::Png)
            $screenshots.Add($framePath)
        } finally { $frame.Dispose() }
    }
}
function Record-Identity([string]$Phase) {
    $process.Refresh()
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($Executable).ProductVersion
    $title = [SwtorUpdateWindow]::Title($window)
    if (-not $title.Contains($version)) { throw "Window title does not show EXE version $version`: $title" }
    $row = [ordered]@{ phase=$Phase; pid=$process.Id; title=$title; version=$version
        executable=$Executable; sha256=(Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash }
    $identities.Add($row)
    return $row
}
function Start-UpdateSession {
    $script:directory = Join-Path $privateRoot ('measure-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($directory)
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = $installDirectory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $start.EnvironmentVariables['SWTOR_DATA_DIR'] = $dataDirectory
    $start.EnvironmentVariables['SWTOR_UPDATE_TEST_API'] = $fixture.origin
    $start.EnvironmentVariables['ALFE_BASE_URL'] = $fixture.base_url
    $start.EnvironmentVariables['ALFE_MODEL'] = 'fixture'
    $start.EnvironmentVariables['ALFE_TIMEOUT_MS'] = '10000'
    $start.EnvironmentVariables.Remove('AI_API_KEY')
    $start.EnvironmentVariables['SLINT_SCALE_FACTOR'] = '1'
    $script:process = [Diagnostics.Process]::Start($start)
    $ownedProcesses.Add($process)
    $null = Wait-Acknowledgement $process $directory 'ready' 0 -UseInstalledCatalog
    Activate-UpdateWindow
}
function Activate-UpdateWindow {
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($Executable).ProductVersion
    do {
        $process.Refresh()
        $script:window = [SwtorUpdateWindow]::FindCalculatorWindow($process.Id, $version)
        if ($window -ne [IntPtr]::Zero) { break }
        if ($process.HasExited) { throw 'Owned app exited before its native window appeared.' }
        if ([DateTime]::UtcNow -gt $deadline) { throw 'Owned app has no native window.' }
        Start-Sleep -Milliseconds 50
    } while ($true)
    [void][SwtorMeasureWindow]::ShowWindow($window,9)
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 250
}
function Get-FixtureState { return Invoke-RestMethod -Uri $fixture.state_url -Method Get }
function Set-DownloadMode([string]$Mode) {
    $null = Invoke-RestMethod -Uri $fixture.mode_url -Method Post -ContentType 'application/json' -Body (ConvertTo-Json @{mode=$Mode})
}
function Assert-UnchangedInstall([string]$Phase) {
    if ((Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash -cne $fromHash) { throw "Old EXE changed during $Phase" }
    Assert-EnvBytes $Phase
    if ((Get-PersistenceFingerprint).sha256 -cne $stored.sha256) { throw "Stored build/chat rows changed during $Phase" }
}
function Assert-EnvBytes([string]$Phase) {
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($envPath)) -cne $envBase64) { throw "Synthetic .env bytes changed during $Phase" }
}
function Get-PersistenceFingerprint {
    $reader = @'
const {DatabaseSync} = require('node:sqlite');
const {createHash} = require('node:crypto');
const db = new DatabaseSync(process.argv[1], {readOnly: true});
const rows = {
 builds: db.prepare('select * from builds order by key').all(),
 chats: db.prepare('select * from alfe_chats order by id').all(),
 turns: db.prepare('select * from alfe_turns order by rowid').all()
};
db.close();
console.log(JSON.stringify({sha256:createHash('sha256').update(JSON.stringify(rows)).digest('hex'),builds:rows.builds.length,chats:rows.chats.length,turns:rows.turns.length}));
'@
    $result = & node --disable-warning=ExperimentalWarning -e $reader (Join-Path $dataDirectory 'builds.sqlite3')
    if ($LASTEXITCODE -ne 0) { throw 'Cannot inspect actual isolated app SQLite rows.' }
    return $result | ConvertFrom-Json
}
function Assert-SavedCharacter($Actual, [string]$Phase) {
    if (($prepared.bag_catalog_ids -join ',') -cne ($Actual.bag_catalog_ids -join ',') -or
        ($prepared.gear_catalog_ids -join ',') -cne ($Actual.gear_catalog_ids -join ',') -or
        $prepared.accuracy -ne $Actual.accuracy -or $prepared.pages.balance -cne $Actual.pages.balance -or
        (ConvertTo-Json -Compress @($prepared.pages.buffs)) -cne (ConvertTo-Json -Compress @($Actual.pages.buffs))) {
        throw "Saved build content was not restored during $Phase"
    }
}
function Open-PersistedContent([string]$Phase) {
    Invoke-PointerClick $window 850 54
    $list = Read-UpdateInspection
    if ($list.pages.saved_build_count -ne 1 -or $list.pages.saved_builds[0].key -cne $buildKey -or $list.pages.saved_builds[0].name -cne $buildName) {
        throw "Saved Unicode build row was not retained during $Phase"
    }
    Invoke-PointerClick $window 1024 260
    Assert-SavedCharacter (Read-UpdateInspection) $Phase
    Save-UpdateCase ($Phase + '-loaded-build')
    Invoke-PointerClick $window 145 705
    $history = Wait-UpdateState { param($s) $s.pages.alfe.opened -and @($s.pages.alfe.chats).Count -eq 1 } ($Phase + ' chat list')
    if ($history.pages.alfe.chats[0].id -cne $chatId) { throw 'Stored chat ID changed.' }
    Invoke-PointerClick $window 250 282
    $history = Wait-UpdateState { param($s) $s.pages.alfe.selected_id -eq $chatId -and -not $s.pages.alfe.revealing } ($Phase + ' open stored chat')
    $answers = @($history.pages.alfe.messages | Where-Object role -eq 'assistant')
    if ($answers.Count -ne 1 -or $answers[0].text -cne $chatAnswer) { throw "Stored full chat answer was not restored during $Phase" }
    Save-UpdateCase ($Phase + '-opened-chat')
    Press-UpdateKey 0x1B
    $null = Wait-UpdateState { param($s) -not $s.pages.alfe.opened } 'close stored chat'
    return $history
}
function Open-UpdateOffer {
    $available = Wait-UpdateState { param($s) $s.pages.update.state -eq 'available' -and $s.pages.update.visible } 'real available update chip'
    if ($available.pages.update.current_version -cne $fromVersion -or $available.pages.update.target_version -cne $toVersion) { throw 'Actual update offer has incorrect versions.' }
    Invoke-PointerClick $window 1305 41
    return Wait-UpdateState { param($s) $s.pages.update.expanded } 'open update confirmation'
}
function Install-ExpectedFailure([string]$Mode, [string]$Phase) {
    Set-DownloadMode $Mode
    Invoke-PointerClick $window 674 466
    $failed = Wait-UpdateState { param($s) $s.pages.update.state -eq 'failed' -and -not $s.pages.update.busy } $Phase
    if ([string]::IsNullOrWhiteSpace($failed.pages.update.error)) { throw 'Failed update has no visible error.' }
    if ($Mode -eq 'tampered' -and $failed.pages.update.error -notmatch 'signature|signed|verification|trusted|\u043f\u043e\u0434\u043f\u0438\u0441') {
        throw "Tampered package failed without a signature-specific error: $($failed.pages.update.error)"
    }
    if ($process.HasExited) { throw 'Failed update exited the old app.' }
    Assert-UnchangedInstall $Phase
    $snapshots[$Phase] = $failed.pages.update
    $null = Record-Identity $Phase
    Save-UpdateCase $Phase
    Invoke-PointerClick $window 977 466
    $null = Wait-UpdateState { param($s) -not $s.pages.update.expanded } 'Later after failure'
}

try {
    Expand-PrivateArchive $FromArchive $installDirectory
    Expand-PrivateArchive $ToArchive $referenceDirectory
    $Executable = Join-Path $installDirectory 'swtor-calculator.exe'
    $referenceExecutable = Join-Path $referenceDirectory 'swtor-calculator.exe'
    $fromVersion = [Diagnostics.FileVersionInfo]::GetVersionInfo($Executable).ProductVersion
    $toVersion = [Diagnostics.FileVersionInfo]::GetVersionInfo($referenceExecutable).ProductVersion
    $fromMatch = [regex]::Match($fromVersion,'^(\d+\.\d+\.\d+)-beta\.(\d+)$')
    $toMatch = [regex]::Match($toVersion,'^(\d+\.\d+\.\d+)-beta\.(\d+)$')
    if (-not $fromMatch.Success -or -not $toMatch.Success -or
        $fromMatch.Groups[1].Value -cne $toMatch.Groups[1].Value -or
        [int]$toMatch.Groups[2].Value -ne ([int]$fromMatch.Groups[2].Value + 1)) {
        throw 'Supply real compiled signed consecutive beta.N and beta.N+1 Windows archives.'
    }
    if ([IO.Path]::GetFileName($ToArchive) -cne "swtor-calculator-$toVersion-windows-x64.zip") { throw 'Target archive name must match its compiled version.' }
    $fromHash = (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash
    $toHash = (Get-FileHash -LiteralPath $referenceExecutable -Algorithm SHA256).Hash
    if ($fromHash -ceq $toHash) { throw 'Source and target EXEs have identical bytes.' }
    $evidence.source_exe_sha256 = $fromHash
    $evidence.target_exe_sha256 = $toHash
    $evidence.source_archive_sha256 = (Get-FileHash -LiteralPath $FromArchive -Algorithm SHA256).Hash
    $evidence.target_archive_sha256 = (Get-FileHash -LiteralPath $ToArchive -Algorithm SHA256).Hash
    . "$PSScriptRoot/builds-smoke-windows.ps1" -Executable $Executable -OutputPath $OutputPath -TimeoutSeconds $TimeoutSeconds -HelpersOnly
    if (-not ('SwtorUpdateWindow' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class SwtorUpdateWindow {
    public struct Rect { public int left,top,right,bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window,out Rect rect);
    private delegate bool WindowVisitor(IntPtr window, IntPtr context);
    [DllImport("user32.dll")] private static extern bool EnumWindows(WindowVisitor visitor, IntPtr context);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder text, int length);
    public static string Title(IntPtr window) {
        var title = new StringBuilder(512);
        GetWindowText(window, title, title.Capacity);
        return title.ToString();
    }
    public static IntPtr FindCalculatorWindow(int pid, string version) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr window, IntPtr unused) {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner != pid || !IsWindowVisible(window) || !Title(window).Contains(version)) return true;
            found = window;
            return false;
        }, IntPtr.Zero);
        return found;
    }
}
'@
    }
    [void][IO.Directory]::CreateDirectory($dataDirectory)
    $envPath = Join-Path $installDirectory '.env'
    # This file is created from literal synthetic values; no real .env is read.
    $envText = "# synthetic update smoke `r`nAI_API_KEY='synthetic-update-smoke-key-never-valid'`r`nOTHER_SENTINEL=`"preserve spaces and = signs`"`r`n# " + [char]0x03A9 + " end`r`n"
    $envBytes = [Text.UTF8Encoding]::new($true).GetPreamble() + [Text.Encoding]::UTF8.GetBytes($envText)
    [IO.File]::WriteAllBytes($envPath,$envBytes)
    $envBase64 = [Convert]::ToBase64String($envBytes)
    $evidence.env_before_sha256 = (Get-FileHash -LiteralPath $envPath -Algorithm SHA256).Hash
    $node = (Get-Command node -ErrorAction Stop).Source
    $serverStart = [Diagnostics.ProcessStartInfo]::new($node)
    $serverStart.UseShellExecute = $false
    $serverStart.CreateNoWindow = $true
    $fixtureScript = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot 'update-fixture.mjs'))
    $serverStart.Arguments = '"' + $fixtureScript + '" --archive "' + $ToArchive + '" --version "' + $toVersion + '" --ready "' + $fixtureReady + '" --log "' + $fixtureLog + '"'
    $fixtureProcess = [Diagnostics.Process]::Start($serverStart)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while (-not (Test-Path -LiteralPath $fixtureReady)) {
        if ($fixtureProcess.HasExited) { throw 'Update fixture exited before readiness.' }
        if ([DateTime]::UtcNow -gt $deadline) { throw 'Update fixture did not become ready.' }
        Start-Sleep -Milliseconds 50
    }
    $fixture = Get-Content -Raw -Encoding UTF8 -LiteralPath $fixtureReady | ConvertFrom-Json
    Start-UpdateSession
    $null = Record-Identity 'before-update'
    $initial = Read-UpdateInspection
    if ($initial.pages.saved_build_count -ne 0) { throw 'Isolated app did not start with an empty saved-build list.' }
    $null = Open-UpdateOffer
    Invoke-PointerClick $window 977 466
    $null = Wait-UpdateState { param($s) -not $s.pages.update.expanded -and $s.pages.update.visible } 'postpone before saving'
    if (@((Get-FixtureState).downloads).Count -ne 0) { throw 'Postponing the offer started a download.' }
    $checks.Add('Later dismisses the prompt before downloading and the player can save a build')
    # Buy a real catalog item and toggle a real buff before saving through the UI.
    Invoke-PointerClick $window 75 280 -Right
    Invoke-PointerClick $window 337 164
    $prepared = Read-UpdateInspection
    if (($prepared.bag_catalog_ids -join ',') -ceq ($initial.bag_catalog_ids -join ',')) { throw 'Normal shop pointer action did not seed a non-default character.' }
    $buildName = 'Update ' + [char]0x03A9 + ' ' + [char]0x0411 + [char]0x0438 + [char]0x043B + [char]0x0434
    Invoke-PointerClick $window 1215 705
    $dialog = Read-UpdateInspection
    if ($dialog.pages.dialog_kind -ine 'Save') { throw 'Normal Save dialog did not open.' }
    Invoke-PointerClick $window 650 365
    Invoke-UnicodeText $window $buildName $dialog.pages.dialog_value.Length
    Invoke-PointerClick $window 590 460
    Invoke-PointerClick $window 850 54
    $saved = Read-UpdateInspection
    if ($saved.pages.saved_build_count -ne 1 -or $saved.pages.saved_builds[0].name -cne $buildName) { throw 'Normal Save dialog did not persist the Unicode build.' }
    $buildKey = $saved.pages.saved_builds[0].key
    Invoke-PointerClick $window 485 53
    Invoke-PointerClick $window 145 705
    $null = Wait-UpdateState { param($s) $s.pages.alfe.opened } 'open new chat'
    Invoke-PointerClick $window 660 591
    Invoke-UnicodeText $window 'ping'
    Press-UpdateKey 0x0D
    $chat = Wait-UpdateState { param($s) -not $s.pages.alfe.pending -and -not $s.pages.alfe.revealing -and @($s.pages.alfe.messages | Where-Object role -eq 'assistant').Count -eq 1 } 'normal completed chat persistence'
    $chatId = $chat.pages.alfe.selected_id
    $chatAnswer = @($chat.pages.alfe.messages | Where-Object role -eq 'assistant')[0].text
    if ([string]::IsNullOrWhiteSpace($chatAnswer) -or (Get-FixtureState).model_requests -ne 1) {
        throw 'Normal completed chat must contain a real loopback-model-backed answer.'
    }
    Save-UpdateCase 'before-update-chat'
    Press-UpdateKey 0x1B
    $stored = Get-PersistenceFingerprint
    $evidence.persistence_before = $stored
    $evidence.saved_build_name = $buildName
    $evidence.saved_build_key = $buildKey
    $evidence.chat_id = $chatId
    if ($stored.builds -ne 1 -or $stored.chats -ne 1 -or $stored.turns -ne 1) { throw 'The real SQLite database lacks the seeded build and complete chat turn.' }
    $checks.Add('non-default Unicode saved build and completed model conversation created through normal UI')
    $snapshots.before = (Open-UpdateOffer).pages.update
    Save-UpdateCase 'before-update-offer'
    Install-ExpectedFailure 'cut' 'interrupted-download'
    $null = Open-PersistedContent 'after-cut'
    $checks.Add('interrupted HTTP download: visible error, same old PID/EXE/env/SQLite, usable saved build and chat')
    # Explicitly relaunch the original EXE after interruption, then reopen both records.
    Stop-LaunchedTree $process
    Start-UpdateSession
    $null = Record-Identity 'old-version-relaunched'
    $null = Open-PersistedContent 'old-relaunched'
    Assert-UnchangedInstall 'old-version relaunch'
    $checks.Add("old $fromVersion relaunch after interruption loads the original saved build and full chat")
    $null = Open-UpdateOffer
    Install-ExpectedFailure 'tampered' 'signature-rejected'
    $null = Open-PersistedContent 'after-signature-rejection'
    $checks.Add('complete same-size archive with tampered EXE payload is rejected; old app and persisted content remain usable')
    $modelCallsBeforeUpdate = (Get-FixtureState).model_requests
    Set-DownloadMode 'good'
    # The failed offer remains available; retry it through the ordinary update button.
    Invoke-PointerClick $window 1305 41
    $null = Wait-UpdateState { param($s) $s.pages.update.expanded } 'reopen failed update for successful retry'
    $oldPid = $process.Id
    $restartAfter = [DateTime]::UtcNow
    Invoke-PointerClick $window 674 466
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    $replacement = $null
    do {
        foreach ($candidate in @(Get-CimInstance Win32_Process -Filter "Name = 'swtor-calculator.exe'")) {
            if ($candidate.ProcessId -ne $oldPid -and $candidate.ExecutablePath -ieq $Executable -and $candidate.CreationDate.ToUniversalTime() -ge $restartAfter) {
                $replacement = [Diagnostics.Process]::GetProcessById([int]$candidate.ProcessId)
                break
            }
        }
        if ($null -ne $replacement -and $process.HasExited) { break }
        if ([DateTime]::UtcNow -gt $deadline) { throw 'Successful retry did not exit old app and launch the installed new EXE.' }
        Start-Sleep -Milliseconds 100
    } while ($true)
    $script:process = $replacement
    $ownedProcesses.Add($process)
    Activate-UpdateWindow
    $new = Wait-UpdateState { param($s) $s.pages.update.current_version -eq $toVersion } 'new compiled version in restarted GUI'
    $snapshots.after = $new.pages.update
    $null = Record-Identity 'updated-restarted'
    if ((Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash -cne $toHash) { throw 'Installed EXE SHA256 differs from the signed target archive EXE.' }
    Assert-EnvBytes 'successful retry'
    if ((Get-PersistenceFingerprint).sha256 -cne $stored.sha256) { throw 'SQLite build/chat row content changed across update.' }
    $null = Open-PersistedContent 'updated'
    $evidence.env_after_sha256 = (Get-FileHash -LiteralPath $envPath -Algorithm SHA256).Hash
    $evidence.persistence_after = Get-PersistenceFingerprint
    $finalFixture = Get-FixtureState
    if ($finalFixture.model_requests -ne $modelCallsBeforeUpdate) { throw 'Opening persisted chat unexpectedly called the model again.' }
    $downloads = @($finalFixture.downloads)
    if ($downloads.Count -ne 3 -or $downloads[0].mode -ne 'cut' -or $downloads[0].sent_bytes -ge $downloads[0].advertised_bytes -or
        $downloads[1].mode -ne 'tampered' -or -not $downloads[1].finished -or $downloads[2].mode -ne 'good' -or -not $downloads[2].finished) {
        throw 'Fixture did not observe exactly one truncated download, one full tampered package, and one complete signed retry.'
    }
    if (@($finalFixture.requests | Where-Object event -eq 'unexpected').Count -gt 0) { throw 'App made an unexpected fixture request.' }
    if ((Get-FileHash -LiteralPath $FromArchive -Algorithm SHA256).Hash -cne $evidence.source_archive_sha256 -or
        (Get-FileHash -LiteralPath $ToArchive -Algorithm SHA256).Hash -cne $evidence.target_archive_sha256) { throw 'Supplied archive bytes changed during the smoke.' }
    $checks.Add("retry installs exact $toVersion EXE, exits $fromVersion PID, automatically restarts a new $toVersion window")
    $checks.Add("new $toVersion actually opens original build and full chat; byte-identical synthetic .env and exact persisted SQLite rows; no model replay")
} catch {
    $failure = $_.Exception.Message
    if ($null -ne $process -and -not $process.HasExited -and ('SwtorMeasureWindow' -as [type])) {
        try { Save-SmokeScreenshot $process '-failure' } catch { }
    }
} finally {
    $fixtureState = $null
    if ($null -ne $fixture) { try { $fixtureState = Get-FixtureState } catch { } }
    foreach ($owned in $ownedProcesses) {
        try { Stop-LaunchedTree $owned } catch { if (-not $owned.HasExited) { $owned.Kill() } }
        $owned.Dispose()
    }
    if ($null -ne $fixtureProcess) {
        if (-not $fixtureProcess.HasExited) { $fixtureProcess.Kill(); [void]$fixtureProcess.WaitForExit(5000) }
        $fixtureProcess.Dispose()
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    $report = [ordered]@{ status=$(if ($null -eq $failure) {'passed'} else {'failed'}); error=$failure
        from_archive=$FromArchive; to_archive=$ToArchive; checks=@($checks); windows=@($identities)
        update=$snapshots; evidence=$evidence; screenshots=@($screenshots); fixture=$fixtureState
        isolated_temp=$privateRoot; kept_temp=$KeepTemp.IsPresent }
    [IO.File]::WriteAllText($OutputPath,(ConvertTo-Json -InputObject $report -Depth 15),[Text.UTF8Encoding]::new($false))
    # Delete only the exact unique root we created, after all owned processes stop.
    $resolvedRoot = [IO.Path]::GetFullPath($privateRoot)
    if (-not $KeepTemp -and $resolvedRoot.StartsWith($tempParent,[StringComparison]::OrdinalIgnoreCase) -and
        [IO.Path]::GetFileName($resolvedRoot).StartsWith('swtor update ') -and $resolvedRoot -ne $tempParent) {
        Remove-Item -LiteralPath $resolvedRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if ($null -ne $failure) { throw "Windows update smoke failed: $failure. Report: $OutputPath" }
Write-Host "Windows update smoke passed. Report: $OutputPath"
