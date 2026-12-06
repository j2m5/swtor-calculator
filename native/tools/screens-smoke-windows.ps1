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
function Assert-GeneratedPylon([string]$Picture, [string]$Phase) {
    # Read the selected border above each icon before sending any input.
    $colors = @()
    $bitmap = [Drawing.Bitmap]::new($Picture)
    try {
        foreach ($row in 0..3) {
            foreach ($firstX in 195,1075) {
                $selected = @(foreach ($color in 0..5) {
                    $x = [int][Math]::Floor(($firstX + 46 * $color) * $bitmap.Width / 1500)
                    $y = [int][Math]::Floor((240 + 100 * $row) * $bitmap.Height / 745)
                    $border = $bitmap.GetPixel($x,$y)
                    if ($border.R -gt 190 -and $border.G -gt 150 -and $border.B -lt 165) { $color }
                })
                if ($selected.Count -ne 1) { throw "Expected one selected color at row $row, palette $firstX on $Phase." }
                $colors += $selected[0]
            }
        }
    } finally { $bitmap.Dispose() }
    foreach ($row in 0..3) {
        Invoke-PointerClick $window (195 + 46 * $colors[2*$row]) (261 + 100*$row)
        Invoke-PointerClick $window (1075 + 46 * $colors[2*$row+1]) (261 + 100*$row)
    }
    $reselected = Save-ScreenCase ("pylons-$Phase-reselected")
    if ([SwtorScreensPixels]::Digest($Picture,150,215,1200,392) -ne [SwtorScreensPixels]::Digest($reselected,150,215,1200,392)) {
        throw "The generated symbols, selections or turn counts on $Phase needed extra clicks."
    }
    $colors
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
    $pylons = Save-ScreenCase 'pylons-initial'
    if ([SwtorScreensPixels]::Digest($operations,30,85,1400,600) -eq [SwtorScreensPixels]::Digest($pylons,30,85,1400,600)) { throw 'Operations link did not open the pylon screen.' }
    foreach ($x in 247,456,926,1128) {
        if ([SwtorScreensPixels]::Digest($pylons,$x,180,118,30) -eq [SwtorScreensPixels]::Digest($operations,$x,180,118,30)) { throw "Missing palette or direction heading above the pylon board at x=$x." }
    }
    $initialColors = @(Assert-GeneratedPylon $pylons 'open')
    $differentEdge = ($initialColors[0] + 1) % 6
    Invoke-PointerClick $window (195 + 46 * $differentEdge) 261
    $partial = Save-ScreenCase 'pylons-one-color'
    foreach ($x in 626,818) {
        if ([SwtorScreensPixels]::Digest($partial,$x,228,56,56) -eq [SwtorScreensPixels]::Digest($pylons,$x,228,56,56)) { throw 'One edges selection must change both outer symbols.' }
    }
    if ([SwtorScreensPixels]::Digest($partial,722,228,56,56) -ne [SwtorScreensPixels]::Digest($pylons,722,228,56,56)) { throw 'Selecting the edges changed the center symbol.' }
    foreach ($x in 456,926) {
        if ([SwtorScreensPixels]::Digest($partial,$x,240,118,40) -eq [SwtorScreensPixels]::Digest($pylons,$x,240,118,40)) { throw 'Changing just the edges must update both counts using the generated center.' }
    }

    # Enter a known board in eight clicks to check the visible directions, tie and match.
    Invoke-PointerClick $window 195 261   # red edges
    Invoke-PointerClick $window 1305 261  # red edges, green center: right 1
    Invoke-PointerClick $window 1259 561  # blue center first
    Invoke-PointerClick $window 425 361   # green edges
    Invoke-PointerClick $window 1305 461  # green center first
    Invoke-PointerClick $window 379 561   # blue edges: match
    Invoke-PointerClick $window 1075 361  # red center: left 1
    Invoke-PointerClick $window 287 461   # white edges: either 3
    $complete = Save-ScreenCase 'pylons-eight-clicks'
    # Sample the interior of each count's background, away from text and borders.
    $accent = [SwtorScreensPixels]::Digest($complete,938,250,6,6)
    $plain = [SwtorScreensPixels]::Digest($complete,468,250,6,6)
    if ($accent -eq $plain -or [SwtorScreensPixels]::Digest($complete,468,350,6,6) -ne $accent -or
        [SwtorScreensPixels]::Digest($complete,938,350,6,6) -ne $plain -or
        [SwtorScreensPixels]::Digest($complete,468,450,6,6) -ne $accent -or
        [SwtorScreensPixels]::Digest($complete,938,450,6,6) -ne $accent) { throw 'Shorter turns and both equal three-turn routes must be highlighted.' }
    if ([SwtorScreensPixels]::Digest($complete,690,593,120,11) -ne [SwtorScreensPixels]::Digest($complete,470,593,120,11)) { throw 'The area below three matching pylon symbols should be blank.' }

    Invoke-PointerClick $window 1075 261  # correct the first center to red: match
    $corrected = Save-ScreenCase 'pylons-corrected'
    if ([SwtorScreensPixels]::Digest($corrected,456,240,118,40) -ne [SwtorScreensPixels]::Digest($complete,456,540,118,40) -or
        [SwtorScreensPixels]::Digest($corrected,926,240,118,40) -ne [SwtorScreensPixels]::Digest($complete,926,540,118,40) -or
        [SwtorScreensPixels]::Digest($corrected,150,315,1200,300) -ne [SwtorScreensPixels]::Digest($complete,150,315,1200,300)) { throw 'A one-click correction must update only its row.' }
    Invoke-PointerClick $window 750 642
    $reset = Save-ScreenCase 'pylons-reset'
    $null = Assert-GeneratedPylon $reset 'reset'
    # The edited board has two red centers. A freshly shuffled board has unique centers.
    if ([SwtorScreensPixels]::Digest($reset,150,215,1200,392) -eq [SwtorScreensPixels]::Digest($corrected,150,215,1200,392)) { throw 'Reset kept the edited board.' }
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
        checks = @('Details pie at defaults', 'empty equipment zero columns', 'real purchase/equip Accuracy918', 'live pie and column refresh', 'pie legend selection', 'column legend selection', 'generated pylon selections and hints on open and reset', 'shortest turns, ties and color matches', 'one-click correction', 'pylon back', 'home retains bag, gear, stats and pixels')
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
