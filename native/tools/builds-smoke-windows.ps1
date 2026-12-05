# Isolated real-pointer build lifecycle. -HelpersOnly defines input helpers without launching.
[CmdletBinding()]
param(
    [string]$Executable = '',
    [string]$OutputPath = '',
    [switch]$HelpersOnly,
    [ValidateRange(1,120)][int]$TimeoutSeconds = 30
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$onlyInputHelpers = $HelpersOnly.IsPresent
if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '../target/release/swtor-calculator.exe' }
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '../target/windows-builds-smoke.json' }
$OutputPath = [IO.Path]::GetFullPath($OutputPath)
if (-not ('SwtorMeasureWindow' -as [type])) {
    . "$PSScriptRoot/measure-windows.ps1" -Executable $Executable -OutputPath $OutputPath -TimeoutSeconds $TimeoutSeconds -HelpersOnly
} else {
    $Executable = (Resolve-Path -LiteralPath $Executable).Path
    $ExecutableSha256 = (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash
}
if (-not ('SwtorBuildInput' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SwtorBuildInput {
    [StructLayout(LayoutKind.Sequential)] struct Mouse { public int x,y; public uint data,flags,time; public UIntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct Keyboard { public ushort vk,scan; public uint flags,time; public UIntPtr extra; }
    [StructLayout(LayoutKind.Explicit)] struct Union { [FieldOffset(0)] public Mouse mouse; [FieldOffset(0)] public Keyboard keyboard; }
    [StructLayout(LayoutKind.Sequential)] struct Input { public uint type; public Union value; }
    [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint count, Input[] input, int size);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint kind);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    static void Send(IntPtr window, Input[] input) {
        if (GetForegroundWindow()!=window) throw new Exception("Builds smoke lost foreground; keyboard input stopped.");
        if (SendInput((uint)input.Length,input,Marshal.SizeOf(typeof(Input)))!=input.Length)
            throw new Exception("SendInput failed: "+Marshal.GetLastWin32Error());
    }
    static Input Event(ushort vk, ushort scan, uint flags) {
        return new Input {type=1,value=new Union {keyboard=new Keyboard {vk=vk,scan=scan,flags=flags}}};
    }
    public static void Key(IntPtr window, ushort vk, bool up) {
        Send(window,new[] {Event(vk,(ushort)MapVirtualKey(vk,0),up?2u:0u)});
    }
    public static void Type(IntPtr window, string text) {
        foreach(char c in text) Send(window,new[] {Event(0,c,4),Event(0,c,6)});
    }
}
'@
}
function Invoke-UnicodeText([IntPtr]$Window,[string]$Text,[int]$ReplaceLength = 0) {
    if ($ReplaceLength -gt 0) {
        [SwtorBuildInput]::Key($Window,0x23,$false)
        [SwtorBuildInput]::Key($Window,0x23,$true)
        for ($i=0; $i -lt $ReplaceLength; $i++) {
            [SwtorBuildInput]::Key($Window,0x08,$false)
            [SwtorBuildInput]::Key($Window,0x08,$true)
        }
    }
    [SwtorBuildInput]::Type($Window,$Text)
    Start-Sleep -Milliseconds 150
}
function Invoke-WindowKey([IntPtr]$Window,[uint16]$VirtualKey,[switch]$Up) {
    [SwtorBuildInput]::Key($Window,$VirtualKey,$Up.IsPresent)
}
if ($onlyInputHelpers) { return }

function Read-BuildInspection {
    $state = Read-Inspection $process $directory
    if (-not $state.PSObject.Properties['pages']) { throw 'Application does not expose the real page/dialog state after the pointer action.' }
    return $state
}
function Assert-Dialog([string]$Kind) {
    $state = Read-BuildInspection
    if ($state.pages.dialog_kind -ine $Kind) { throw "Expected dialog $Kind, displayed $($state.pages.dialog_kind)." }
    return $state
}
function Assert-Character($Expected,$Actual,[string]$Phase) {
    if (($Expected.bag_catalog_ids -join ',') -ne ($Actual.bag_catalog_ids -join ',') -or
        ($Expected.gear_catalog_ids -join ',') -ne ($Actual.gear_catalog_ids -join ',') -or
        $Expected.accuracy -ne $Actual.accuracy -or $Expected.pages.balance -cne $Actual.pages.balance -or
        (ConvertTo-Json -Compress @($Expected.pages.buffs)) -cne (ConvertTo-Json -Compress @($Actual.pages.buffs))) {
        throw "Character content changed unexpectedly: $Phase"
    }
}
function Save-BuildCase([string]$Name) {
    [SwtorMeasureWindow]::Move($window,20,720)
    Start-Sleep -Milliseconds 180
    Save-SmokeScreenshot $process ('-'+$Name)
}
function Enter-DialogText([string]$Text) {
    Invoke-PointerClick $window 650 365
    Invoke-UnicodeText $window $Text (Read-BuildInspection).pages.dialog_value.Length
    $state = Read-BuildInspection
    if ($state.pages.dialog_value -cne $Text) { throw 'Actual TextInput differs from Unicode SendInput text.' }
}
function Start-BuildSession {
    $script:directory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-build-measure-'+[Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($directory)
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $directory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $start.EnvironmentVariables['SWTOR_DATA_DIR'] = $dataDirectory
    $script:process = [Diagnostics.Process]::Start($start)
    $null = Wait-Acknowledgement $process $directory 'ready' 0
    $process.Refresh()
    $script:window = $process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Builds smoke app has no native window.' }
    [void][SwtorMeasureWindow]::ShowWindow($window,9)
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 300
    [SwtorMeasureWindow]::CheckAppIcons($window)
}

$dataDirectory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-build-data-'+[Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($dataDirectory)
$process = $null
$buildName = -join (@(0x0411,0x0438,0x043B,0x0434,0x0020,0x03A9,0x0020,0x2014,0x0020,0x0442,0x0435,0x0441,0x0442) | ForEach-Object {[char]$_})
$snapshots = [ordered]@{}
try {
    Start-BuildSession
    # Regression: former Electron import area must be inert on a fresh native list.
    Invoke-PointerClick $window 850 54
    $emptyList = Assert-Dialog 'None'
    if ($emptyList.pages.active_page -ine 'Builds' -or $emptyList.pages.saved_build_count -ne 0) { throw 'Isolated native build list must start empty.' }
    Invoke-PointerClick $window 740 153
    $formerImport = Assert-Dialog 'None'
    if ($formerImport.pages.saved_build_count -ne 0) { throw 'Former import region changed the empty build list.' }
    Save-BuildCase 'native-list-no-import'
    Invoke-PointerClick $window 485 53
    Invoke-PointerClick $window 1215 705
    $null = Assert-Dialog 'Save'
    Invoke-PointerClick $window 745 460
    $null = Assert-Dialog 'None'
    $initial = Read-BuildInspection
    $snapshots.initial = $initial
    # Stable real-pointer helmet + 380 filters, two buys, one equip and one bonus.
    Invoke-PointerClick $window 52 207
    Invoke-PointerClick $window 84 244
    Invoke-PointerClick $window 700 210
    Invoke-PointerClick $window 225 207
    Invoke-PointerClick $window 214 244
    Invoke-PointerClick $window 700 210
    $helmet = (Read-BuildInspection).visible_catalog_ids[0]
    Invoke-PointerClick $window 140 280 -Right
    Invoke-PointerClick $window 140 280 -Right
    Invoke-PointerClick $window 1133 127 -Right
    Invoke-PointerClick $window 337 164
    $prepared = Read-BuildInspection
    if ($prepared.bag_catalog_ids[1] -ne $helmet -or $prepared.gear_catalog_ids -notcontains $helmet -or $prepared.accuracy -ne 918) { throw 'Prepare fixture failed: expected equipped Accuracy918 helmet plus owned bag copy.' }
    $snapshots.prepared = $prepared
    Invoke-PointerClick $window 1215 705
    $null = Assert-Dialog 'Save'
    Enter-DialogText $buildName
    Save-BuildCase 'save-unicode-name'
    Invoke-PointerClick $window 590 460
    $saved = Assert-Dialog 'None'
    Assert-Character $prepared $saved 'save'
    Invoke-PointerClick $window 1370 705
    $null = Assert-Dialog 'ResetCharacter'
    Invoke-PointerClick $window 745 460
    Assert-Character $prepared (Assert-Dialog 'None') 'cancel reset'
    Invoke-PointerClick $window 1370 705
    $null = Assert-Dialog 'ResetCharacter'
    Invoke-PointerClick $window 590 460
    $reset = Assert-Dialog 'None'
    Assert-Character $initial $reset 'confirmed reset returns defaults'
    $snapshots.reset = $reset
    Invoke-PointerClick $window 850 54
    $list = Read-BuildInspection
    if ($list.pages.active_page -ine 'Builds' -or $list.pages.saved_build_count -ne 1) { throw 'Builds navigation did not display saved row.' }
    if ($list.pages.saved_builds[0].name -cne $buildName) { throw 'Saved row did not preserve the exact Unicode build name.' }
    $key = $list.pages.saved_builds[0].key
    if ([string]::IsNullOrWhiteSpace($key)) { throw 'Saved row has no key.' }
    Save-BuildCase 'saved-row'
    Invoke-PointerClick $window 1024 260
    $restored = Read-BuildInspection
    Assert-Character $prepared $restored 'row load restores saved content'
    $snapshots.restored = $restored
    Save-BuildCase 'loaded-content'

    # A new process must start with defaults, then load the same persistent SQLite row.
    Stop-LaunchedTree $process
    $process.Dispose()
    $process = $null
    Start-BuildSession
    $reopened = Read-BuildInspection
    Assert-Character $initial $reopened 'new process does not auto-load active character'
    Invoke-PointerClick $window 850 54
    $reopenedList = Read-BuildInspection
    if ($reopenedList.pages.saved_build_count -ne 1 -or $reopenedList.pages.saved_builds[0].key -cne $key -or $reopenedList.pages.saved_builds[0].name -cne $buildName) { throw 'Saved row did not survive process restart.' }
    Invoke-PointerClick $window 1024 260
    Assert-Character $prepared (Read-BuildInspection) 'reload after process restart'
    Invoke-PointerClick $window 850 54
    Invoke-PointerClick $window 540 153
    $null = Assert-Dialog 'Load'
    Enter-DialogText 'missing-smoke-key'
    Invoke-PointerClick $window 590 460
    $invalidKey = Assert-Dialog 'Load'
    if ([string]::IsNullOrWhiteSpace($invalidKey.pages.dialog_error)) { throw 'Invalid key did not display an error in the open dialog.' }
    Assert-Character $prepared $invalidKey 'invalid key'
    Save-BuildCase 'invalid-key'
    Enter-DialogText $key
    Invoke-PointerClick $window 590 460
    Assert-Character $prepared (Assert-Dialog 'None') 'valid key after invalid attempt'
    Invoke-PointerClick $window 850 54
    Invoke-PointerClick $window 1140 260
    $null = Assert-Dialog 'DeleteBuild'
    Invoke-PointerClick $window 745 460
    $cancelDelete = Assert-Dialog 'None'
    if ($cancelDelete.pages.saved_build_count -ne 1 -or $cancelDelete.pages.saved_builds[0].key -cne $key) { throw 'Cancel delete did not retain the saved build.' }
    Invoke-PointerClick $window 1140 260
    $null = Assert-Dialog 'DeleteBuild'
    Invoke-PointerClick $window 590 460
    $deleted = Assert-Dialog 'None'
    if ($deleted.pages.saved_build_count -ne 0) { throw 'Confirmed deletion did not remove the actual saved row.' }
    Assert-Character $prepared $deleted 'deleting snapshot retains current character'
    $snapshots.deleted = $deleted
    Save-BuildCase 'deleted-row'
    # Populate the real list exclusively through the ordinary Save dialog.
    foreach ($index in 1..9) {
        Invoke-PointerClick $window 350 153
        $null = Assert-Dialog 'Save'
        Enter-DialogText ('Scroll '+$index)
        Invoke-PointerClick $window 590 460
        $null = Assert-Dialog 'None'
    }
    Invoke-PointerClick $window 485 53
    Invoke-PointerClick $window 140 280 -Right
    $lastExpected = Read-BuildInspection
    if (($lastExpected.bag_catalog_ids -join ',') -eq ($prepared.bag_catalog_ids -join ',')) { throw 'Tenth saved build must have distinct owned content.' }
    Invoke-PointerClick $window 850 54
    Invoke-PointerClick $window 350 153
    Enter-DialogText 'Scroll 10'
    Invoke-PointerClick $window 590 460
    $manyState = Assert-Dialog 'None'
    if ($manyState.pages.saved_build_count -ne 10 -or $manyState.pages.saved_builds[9].name -cne 'Scroll 10') { throw 'Ten real saves did not populate the list in creation order.' }
    Invoke-PointerClick $window 485 53
    Invoke-PointerClick $window 1370 705
    Invoke-PointerClick $window 590 460
    Assert-Character $initial (Assert-Dialog 'None') 'reset before scrolled load'
    Invoke-PointerClick $window 850 54
    Invoke-PointerDrag $window 1240 255 1240 625
    Save-BuildCase 'scrolled-list'
    Invoke-PointerClick $window 1024 608
    $lastRow = Read-BuildInspection
    if ($lastRow.pages.active_page -ne 'Home') { throw 'Loading the scrolled final row did not return Home.' }
    Assert-Character $lastExpected $lastRow 'scroll reaches tenth build with distinct inventory'
    $snapshots.scrolled_tenth_build = $lastRow
    $result = [ordered]@{
        passed = $true; mode = 'real Windows Unicode keyboard and pointer build lifecycle'
        executable = $Executable; executable_sha256 = $ExecutableSha256
        isolated_data_directory = $dataDirectory; last_measure_directory = $directory
        saved_key = $key; exact_unicode_name = $buildName; snapshots = $snapshots
        checks = @('former import region is inert on empty native list', 'home save dialog', 'Unicode SendInput TextInput and saved row', 'reset cancel and confirm', 'row load restores bag gear balance bonuses and Accuracy918', 'SQLite row persists across fresh process', 'invalid key retains dialog and character', 'valid key loads after rejected key', 'delete cancel and confirm retain current character', 'ten ordinary saves and custom scrollbar restore distinct tenth build')
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    [IO.File]::WriteAllText($OutputPath,(ConvertTo-Json $result -Depth 10))
    Write-Output "Builds smoke passed: $OutputPath"
} catch {
    Save-SmokeScreenshot $process '-failed'
    throw
} finally {
    if ($null -ne $process) { Stop-LaunchedTree $process; $process.Dispose() }
}
