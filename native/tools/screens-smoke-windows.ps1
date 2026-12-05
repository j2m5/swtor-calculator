# Real pointer coverage for native pages. Never uses the user's build storage.
# Build first; run in a free desktop session. Artifacts and isolated data are retained.
[CmdletBinding()]
param(
    [string]$Executable = '',
    [string]$OutputPath = '',
    [ValidateRange(1,120)][int]$TimeoutSeconds = 30
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '../target/release/swtor-calculator.exe' }
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '../target/windows-screens-smoke.json' }
$OutputPath = [IO.Path]::GetFullPath($OutputPath)
. "$PSScriptRoot/builds-smoke-windows.ps1" -Executable $Executable -OutputPath $OutputPath -TimeoutSeconds $TimeoutSeconds -HelpersOnly

Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.IO;
using System.Security.Cryptography;
public static class SwtorScreensPixels {
    public static string Digest(string path, double x, double y, double w, double h) {
        using (Bitmap source = new Bitmap(path)) {
            Rectangle rect = new Rectangle((int)Math.Round(x * source.Width / 1500), (int)Math.Round(y * source.Height / 745),
                Math.Max(1, (int)Math.Round(w * source.Width / 1500)), Math.Max(1, (int)Math.Round(h * source.Height / 745)));
            using (Bitmap crop = source.Clone(rect, source.PixelFormat))
            using (MemoryStream stream = new MemoryStream())
            using (SHA256 hash = SHA256.Create()) {
                crop.Save(stream, System.Drawing.Imaging.ImageFormat.Bmp);
                return BitConverter.ToString(hash.ComputeHash(stream.ToArray())).Replace("-", "");
            }
        }
    }
    public static int ChartInk(string path, double x, double y, double w, double h) {
        int[] palette = {0x3366cc,0xdc3912,0xff9900,0x109618,0x990099,0x0099c6,0xdd4477,0x66aa00,0xb82e2e,0x316395};
        int count = 0;
        using (Bitmap image = new Bitmap(path)) {
            int left = (int)Math.Round(x * image.Width / 1500), top = (int)Math.Round(y * image.Height / 745);
            int right = (int)Math.Round((x+w) * image.Width / 1500), bottom = (int)Math.Round((y+h) * image.Height / 745);
            for (int py=top; py<bottom; py++) for (int px=left; px<right; px++) {
                Color c=image.GetPixel(px,py);
                foreach(int rgb in palette) {
                    if (Math.Abs(c.R-((rgb>>16)&255))<18 && Math.Abs(c.G-((rgb>>8)&255))<18 && Math.Abs(c.B-(rgb&255))<18) { count++; break; }
                }
            }
        }
        return count;
    }
}
'@

function Save-ScreenCase([string]$Name) {
    [SwtorMeasureWindow]::Move($window, 20, 720)
    Start-Sleep -Milliseconds 250
    Save-SmokeScreenshot $process ('-' + $Name)
    $path = Join-Path ([IO.Path]::GetDirectoryName($OutputPath)) ([IO.Path]::GetFileNameWithoutExtension($OutputPath) + '-' + $Name + '.png')
    if (-not (Test-Path -LiteralPath $path)) { throw "Screenshot was not captured: $Name" }
    return $path
}
function Assert-SameInventory($Before, $After, [string]$Phase) {
    if (($Before.bag_catalog_ids -join ',') -ne ($After.bag_catalog_ids -join ',') -or
        ($Before.gear_catalog_ids -join ',') -ne ($After.gear_catalog_ids -join ',') -or
        $Before.accuracy -ne $After.accuracy) { throw "Navigation changed character state: $Phase" }
}

$directory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-screen-measure-' + [Guid]::NewGuid().ToString('N'))
$dataDirectory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-screen-data-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($directory)
[void][IO.Directory]::CreateDirectory($dataDirectory)
$process = $null
try {
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $directory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $start.EnvironmentVariables['SWTOR_DATA_DIR'] = $dataDirectory
    $process = [Diagnostics.Process]::Start($start)
    $null = Wait-Acknowledgement $process $directory 'ready' 0
    $process.Refresh()
    $window = $process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Screens smoke app has no native window.' }
    [void][SwtorMeasureWindow]::ShowWindow($window, 9)
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 300
    $initial = Read-Inspection $process $directory

    Invoke-PointerClick $window 600 53
    $emptyChart = Save-ScreenCase 'charts-empty'
    $emptyPieInk = [SwtorScreensPixels]::ChartInk($emptyChart,42,160,440,440)
    $emptyColumnInk = [SwtorScreensPixels]::ChartInk($emptyChart,800,185,605,385)
    if ($emptyPieInk -lt 40000) { throw 'Details navigation did not draw the initial Mastery/Endurance vector pie.' }
    if ($emptyColumnInk -gt 100) { throw 'Empty equipment unexpectedly drew tertiary bars.' }

    Invoke-PointerClick $window 485 53
    Assert-SameInventory $initial (Read-Inspection $process $directory) 'details -> home'
    Invoke-PointerClick $window 282 610
    Invoke-PointerClick $window 90 237
    Invoke-UnicodeText $window ' dReAdFuL MaSk '
    $byName = Read-Inspection $process $directory
    if ($byName.visible_catalog_ids.Count -ne 1 -or $byName.shop_scroll_y -ne 0) { throw 'Typing a partial or alternate item name must filter immediately and return to the top.' }
    Invoke-PointerClick $window 225 207
    Invoke-PointerClick $window 214 244
    Invoke-PointerClick $window 700 210
    if ((Read-Inspection $process $directory).visible_catalog_ids.Count -ne 0) { throw 'Name search must combine with the selected item rating.' }
    Invoke-PointerClick $window 275 207
    if (((Read-Inspection $process $directory).visible_catalog_ids -join ',') -cne ($initial.visible_catalog_ids -join ',')) { throw 'Reset must clear the search and restore the active catalog.' }
    # Same stable shop filter coordinates as measure-windows.ps1: helmet + 380.
    Invoke-PointerClick $window 52 207
    Invoke-PointerClick $window 84 244
    Invoke-PointerClick $window 700 210
    Invoke-PointerClick $window 225 207
    Invoke-PointerClick $window 214 244
    Invoke-PointerClick $window 700 210
    $filtered = Read-Inspection $process $directory
    if ($filtered.visible_catalog_ids.Count -ge $initial.visible_catalog_ids.Count -or $filtered.visible_catalog_ids.Count -eq 0) { throw 'Shop filters did not narrow the catalog.' }
    Invoke-PointerClick $window 90 237
    Invoke-UnicodeText $window "e'S HeLmEt (aCcUrAcY)"
    $namedHelmet = Read-Inspection $process $directory
    if ($namedHelmet.visible_catalog_ids.Count -ne 1 -or $namedHelmet.visible_catalog_ids[0] -eq $filtered.visible_catalog_ids[0]) { throw 'Expected the Quickstrike accuracy variant when searching its displayed name.' }
    $helmet = $namedHelmet.visible_catalog_ids[0]
    $queryEnd = Save-ScreenCase 'shop-name-filter'
    Invoke-WindowKey $window 0x24
    Invoke-WindowKey $window 0x24 -Up
    $queryStart = Save-ScreenCase 'shop-name-start'
    if ([SwtorScreensPixels]::Digest($queryStart,42,229,85,18) -eq [SwtorScreensPixels]::Digest($queryEnd,42,229,85,18)) { throw 'A long shop query must scroll horizontally to keep the caret visible.' }
    Invoke-PointerClick $window 140 280 -Right
    $bought = Read-Inspection $process $directory
    if ($bought.bag_catalog_ids[0] -ne $helmet) { throw 'Pointer purchase did not reach bag0.' }
    # Leave a second owned copy in the bag to verify inventory retention on every page.
    Invoke-PointerClick $window 140 280 -Right
    Invoke-PointerClick $window 1133 127 -Right
    $equipped = Read-Inspection $process $directory
    if ($equipped.gear_catalog_ids -notcontains $helmet -or $equipped.bag_catalog_ids[1] -ne $helmet -or $equipped.accuracy -ne 918) { throw 'Pointer equip did not show Accuracy918 and retain the second helmet.' }
    [SwtorMeasureWindow]::Move($window, 20, 720)
    Start-Sleep -Milliseconds 180
    $homeBagDigest = Get-BagPixelDigest $window 1

    Invoke-PointerClick $window 600 53
    $equippedChart = Save-ScreenCase 'charts-equipped'
    $pieInk = [SwtorScreensPixels]::ChartInk($equippedChart,42,160,440,440)
    $columnInk = [SwtorScreensPixels]::ChartInk($equippedChart,800,185,605,385)
    if ($pieInk -lt 40000 -or $columnInk -lt 500) { throw 'Equipped details must render both actual pie wedges and nonzero tertiary columns.' }
    if ([SwtorScreensPixels]::Digest($emptyChart,42,160,440,440) -eq [SwtorScreensPixels]::Digest($equippedChart,42,160,440,440)) { throw 'Pie did not refresh after equipment changed.' }
    Assert-SameInventory $equipped (Read-Inspection $process $directory) 'equipped details'
    # Verify both legend interactions change visible ink, with pointer outside before capture.
    Invoke-PointerClick $window 550 273
    $pieSelected = Save-ScreenCase 'pie-selected'
    if ([SwtorScreensPixels]::Digest($pieSelected,42,160,440,440) -eq [SwtorScreensPixels]::Digest($equippedChart,42,160,440,440)) { throw 'Pie legend selection did not affect vector wedge stroke.' }
    Invoke-PointerClick $window 850 145
    $seriesSelected = Save-ScreenCase 'series-selected'
    if ([SwtorScreensPixels]::Digest($seriesSelected,800,185,605,385) -eq [SwtorScreensPixels]::Digest($pieSelected,800,185,605,385)) { throw 'Column legend selection did not affect column appearance.' }

    Invoke-PointerClick $window 715 53
    $operations = Save-ScreenCase 'operations-list'
    Invoke-PointerClick $window 160 108
    $pylons = Save-ScreenCase 'pylons-calibration'
    if ([SwtorScreensPixels]::Digest($operations,30,85,1400,600) -eq [SwtorScreensPixels]::Digest($pylons,30,85,1400,600)) { throw 'Operations link did not open the pylon screen.' }
    Invoke-PointerClick $window 1150 507
    $rotation = Save-ScreenCase 'pylons-rotation'
    if ([SwtorScreensPixels]::Digest($pylons,726,119,574,480) -eq [SwtorScreensPixels]::Digest($rotation,726,119,574,480)) { throw 'Pylon rotation mode did not change visible controls.' }
    Invoke-PointerClick $window 1125 557
    $turned = Save-ScreenCase 'pylons-turned'
    if ([SwtorScreensPixels]::Digest($rotation,969,383,88,88) -eq [SwtorScreensPixels]::Digest($turned,969,383,88,88)) { throw 'Pylon right turn did not change current row center symbol.' }
    Invoke-PointerClick $window 90 101
    $back = Save-ScreenCase 'operations-back'
    if ([SwtorScreensPixels]::Digest($operations,30,85,1400,600) -ne [SwtorScreensPixels]::Digest($back,30,85,1400,600)) { throw 'Pylon back did not restore operations list.' }
    Invoke-PointerClick $window 485 53
    $returned = Read-Inspection $process $directory
    Assert-SameInventory $equipped $returned 'operations -> home'
    [SwtorMeasureWindow]::Move($window, 20, 720)
    Start-Sleep -Milliseconds 180
    if ((Get-BagPixelDigest $window 1) -ne $homeBagDigest) { throw 'Home return did not restore actual bag item pixels.' }
    $null = Save-ScreenCase 'home-returned'
    $result = [ordered]@{
        passed = $true; mode = 'real Windows pointer screens smoke'
        executable = $Executable; executable_sha256 = $ExecutableSha256
        measure_directory = $directory; isolated_data_directory = $dataDirectory
        ink = @{ initial_pie = $emptyPieInk; initial_bars = $emptyColumnInk; equipped_pie = $pieInk; equipped_bars = $columnInk }
        snapshots = @{ initial = $initial; equipped = $equipped; returned = $returned }
        checks = @('Details pie at defaults', 'empty equipment zero columns', 'real purchase/equip Accuracy918', 'live pie and column refresh', 'pie legend selection', 'column legend selection', 'operations and pylons open', 'pylon rotation mode and right turn', 'pylon back', 'home retains bag, gear, stats and pixels')
    }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($OutputPath))
    [IO.File]::WriteAllText($OutputPath, (ConvertTo-Json $result -Depth 8))
    Write-Output "Screens smoke passed: $OutputPath"
} catch {
    Save-SmokeScreenshot $process '-failed'
    throw
} finally {
    if ($null -ne $process) { Stop-LaunchedTree $process; $process.Dispose() }
}
