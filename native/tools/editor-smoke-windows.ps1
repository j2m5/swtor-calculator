# Actual shop purchases, native editor and native build save; no migration fixtures.
[CmdletBinding()]
param([string]$Executable = '',[string]$OutputPath = '',[switch]$HelpersOnly,[ValidateRange(1,120)][int]$TimeoutSeconds = 30)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$onlyEditorHelpers = $HelpersOnly.IsPresent
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '../target/windows-editor-smoke.json' }
. "$PSScriptRoot/builds-smoke-windows.ps1" -Executable $Executable -OutputPath $OutputPath -TimeoutSeconds $TimeoutSeconds -HelpersOnly
function Read-EditorState { Read-Inspection $process $directory }
function Submit-EditorText([string]$Value) {
    Invoke-PointerClick $window 650 365
    Invoke-UnicodeText $window $Value (Read-EditorState).pages.dialog_value.Length
    if ((Read-EditorState).pages.dialog_value -cne $Value) { throw 'Keyboard input did not match the requested value.' }
    Invoke-PointerClick $window 590 460
    $state = Read-EditorState
    if ($state.pages.dialog_kind -ne 'None') { throw "Dialog stayed open: $($state.pages.dialog_error)" }
}
function Click-WithKey([uint16]$Key,[int]$X,[int]$Y) {
    Invoke-WindowKey $window $Key
    try { Invoke-PointerClick $window $X $Y } finally { Invoke-WindowKey $window $Key -Up }
}
function Save-EditorCase([string]$Name) {
    [SwtorMeasureWindow]::Move($window,700,239)
    Start-Sleep -Milliseconds 180
    Save-SmokeScreenshot $process ('-'+$Name)
}
if ($onlyEditorHelpers) { return }
$directory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-editor-measure-'+[Guid]::NewGuid().ToString('N'))
$dataDirectory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-editor-data-'+[Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($directory)
[void][IO.Directory]::CreateDirectory($dataDirectory)
$catalog = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot '../data/catalog.json') | ConvertFrom-Json
$helmet = -1
$augment = -1
foreach ($index in 0..($catalog.Count-1)) {
    if ($catalog[$index].name -ceq "Kalikoran Decimator's Headgear") { $helmet = $index }
    if ($catalog[$index].name -ceq 'Advanced Accuracy Augment 74') { $augment = $index }
}
if ($helmet -lt 0 -or $augment -lt 0) { throw 'Reference helmet and Accuracy108 augment are missing from the checked-in catalog.' }
$process = $null
try {
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.WorkingDirectory = $directory
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['SWTOR_DATA_DIR'] = $dataDirectory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $process = [Diagnostics.Process]::Start($start)
    $null = Wait-Acknowledgement $process $directory 'ready' 0
    $process.Refresh()
    $window = $process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Editor smoke app has no native window.' }
    [void][SwtorMeasureWindow]::ShowWindow($window,9)
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 300
    # Helmet +380 filters: ordinary shop interactions with source catalog identity.
    Invoke-PointerClick $window 52 207
    Invoke-PointerClick $window 84 244
    Invoke-PointerClick $window 700 210
    Invoke-PointerClick $window 225 207
    Invoke-PointerClick $window 214 244
    Invoke-PointerClick $window 700 210
    if ((Read-EditorState).visible_catalog_ids[0] -ne $helmet) { throw 'Helmet filters selected the wrong source catalog row.' }
    Invoke-PointerClick $window 140 280 -Right
    if ((Read-EditorState).bag_catalog_ids[0] -ne $helmet) { throw 'Real shop purchase did not place the reference helmet in bag0.' }
    Invoke-PointerClick $window 1133 127 -Right
    $baseline = Read-EditorState
    if ($baseline.gear_catalog_ids[0] -ne $helmet -or $baseline.accuracy -ne 918) { throw 'Actual equipped helmet must contribute Accuracy918.' }
    # Reset all filters, then Augment option index16 (ninth row, left column).
    Invoke-PointerClick $window 275 207
    Invoke-PointerClick $window 52 207
    Invoke-PointerClick $window 84 503
    Invoke-PointerClick $window 700 210
    if ((Read-EditorState).visible_catalog_ids[0] -ne $augment) { throw 'Augment filter did not select Advanced Accuracy Augment74 as the first source row.' }
    Invoke-PointerClick $window 140 280 -Right
    if ((Read-EditorState).bag_catalog_ids[0] -ne $augment) { throw 'Real augment purchase did not reach bag0.' }
    Click-WithKey 0x11 988 398
    Save-EditorCase 'empty-augment-socket'
    Invoke-PointerClick $window 1133 127 -Right
    $installed = Read-EditorState
    if ($installed.accuracy -ne 1026 -or $installed.bag_catalog_ids[0] -ne -1) { throw 'Installing the real Accuracy108 augment must change918 to1026 and consume bag0.' }
    Save-EditorCase 'installed-1026'
    # Kalikoran helmet has one augment socket: panel x608..892,y276..321.
    Invoke-PointerClick $window 650 296 -Right
    $extracted = Read-EditorState
    if ($extracted.accuracy -ne 918 -or $extracted.bag_catalog_ids[0] -ne $augment) { throw 'Extraction must return the actual augment and change1026 to918.' }
    Save-EditorCase 'extracted-918'
    Click-WithKey 0x11 1133 127
    Invoke-PointerClick $window 1133 127 -Right
    $reinstalled = Read-EditorState
    if ($reinstalled.accuracy -ne 1026 -or $reinstalled.bag_catalog_ids[0] -ne -1) { throw 'Ctrl+clicking a loose augment must preserve the open helmet editor target.' }
    Invoke-PointerClick $window 887 208
    Invoke-PointerClick $window 1215 705
    Submit-EditorText 'Modified equipment'
    Invoke-PointerClick $window 1370 705
    Invoke-PointerClick $window 590 460
    $reset = Read-EditorState
    if ($reset.accuracy -ne 0 -or $reset.gear_catalog_ids -contains $helmet) { throw 'Reset did not remove the modified equipment.' }
    Invoke-PointerClick $window 850 53
    $list = Read-EditorState
    if ($list.pages.saved_build_count -ne 1 -or $list.pages.saved_builds[0].name -cne 'Modified equipment') { throw 'Ordinary native Save did not create the expected row.' }
    Invoke-PointerClick $window 1024 260
    $restored = Read-EditorState
    if ($restored.accuracy -ne 1026 -or ($restored.gear_catalog_ids -join ',') -ne ($installed.gear_catalog_ids -join ',')) { throw 'Native save failed to restore modified helmet and Accuracy1026.' }
    Click-WithKey 0x11 988 398
    Invoke-PointerClick $window 650 296 -Right
    $restoredExtracted = Read-EditorState
    if ($restoredExtracted.accuracy -ne 918 -or $restoredExtracted.bag_catalog_ids[0] -ne $augment) { throw 'Restored modification must remain extractable as the original catalog augment.' }
    Invoke-PointerClick $window 887 208
    Click-WithKey 0x12 1133 127
    if ((Read-EditorState).pages.dialog_kind -ne 'DeleteItem') { throw 'Alt+click did not open the ordinary DeleteItem confirmation.' }
    Invoke-PointerClick $window 745 460
    $cancelled = Read-EditorState
    if ($cancelled.bag_catalog_ids[0] -ne $augment -or $cancelled.accuracy -ne 918) { throw 'Cancel Alt deletion lost the augment or changed gear ratings.' }
    Click-WithKey 0x12 1133 127
    Invoke-PointerClick $window 590 460
    $deleted = Read-EditorState
    if ($deleted.bag_catalog_ids[0] -ne -1 -or $deleted.accuracy -ne 918) { throw 'Confirmed Alt deletion must remove only the loose augment.' }
    Save-EditorCase 'alt-deleted'
    Invoke-PointerClick $window 850 53
    Invoke-PointerClick $window 1024 260
    $reloaded = Read-EditorState
    if ($reloaded.accuracy -ne 1026 -or $reloaded.bag_catalog_ids[0] -ne -1) { throw 'Deleting the active loose augment must not mutate the saved modified snapshot.' }
    $result = [ordered]@{
        passed = $true; mode = 'real shop, native editor and native build save'
        executable_sha256 = $ExecutableSha256; isolated_data_directory = $dataDirectory
        helmet_catalog_id = $helmet; augment_catalog_id = $augment
        checks = @('shop filters preserve original catalog identities', 'real helmet Accuracy918', 'real augment install1026 and extract918', 'loose augment preserves editor target', 'native save restores installed modification', 'restored component remains extractable', 'Alt delete cancel and confirm', 'active deletion preserves saved snapshot')
        snapshots = @{baseline=$baseline; installed=$installed; extracted=$extracted; restored=$restored; deleted=$deleted; reloaded=$reloaded}
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    [IO.File]::WriteAllText($OutputPath,(ConvertTo-Json $result -Depth 10))
    Write-Output "Editor smoke passed: $OutputPath"
} catch {
    Save-SmokeScreenshot $process '-failed'
    throw
} finally {
    if ($null -ne $process) { Stop-LaunchedTree $process; $process.Dispose() }
}
