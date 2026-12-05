# Run after cargo build --release --manifest-path native/Cargo.toml.
# No builds, downloads, persistent app state, or unrelated processes are touched.
# Default: six launches and median memory/startup. -Visible keeps memory windows shown.
# -MouseSmoke: one visible launch; real pointer filters/buy/drag/equip/unequip/thumb.
[CmdletBinding()]
param(
    [string]$Executable = '',
    [string]$OutputPath = '',
    [switch]$Visible,
    [switch]$MouseSmoke,
    [switch]$ScrollDiagnostics,
    [switch]$HelpersOnly,
    [ValidateRange(1, 120)][int]$TimeoutSeconds = 30
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '../target/release/swtor-calculator.exe' }
if (-not $OutputPath) {
    $resultFile = if ($ScrollDiagnostics) { '../target/windows-scroll-diagnostics.json' } elseif ($MouseSmoke) { '../target/windows-pointer-smoke.json' } else { '../target/windows-measurements.json' }
    $OutputPath = Join-Path $PSScriptRoot $resultFile
}
if (-not (Test-Path -LiteralPath $Executable -PathType Leaf)) {
    throw "Release application missing: $Executable. Build the actual release app first."
}
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$ExecutableSha256 = (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash
$ExecutableBytes = (Get-Item -LiteralPath $Executable).Length
$bundledCatalog = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot '../data/catalog.json') | ConvertFrom-Json
$shopIds = @(for ($row = 0; $row -lt $bundledCatalog.Count; $row++) {
    if (-not $bundledCatalog[$row].name.StartsWith('Rakata ')) { $row }
})
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class SwtorMeasureWindow {
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll", EntryPoint="SendMessageW")] private static extern IntPtr GetIconMessage(IntPtr window, uint message, IntPtr kind, IntPtr unused);
    public static void CheckAppIcons(IntPtr window) {
        uint dpi = GetDpiForWindow(window);
        for (int kind = 0; kind <= 1; kind++) {
            IntPtr handle = GetIconMessage(window, 0x7f, (IntPtr)kind, IntPtr.Zero); // WM_GETICON
            int size = (int)Math.Round((kind == 0 ? 16 : 32) * dpi / 96.0, MidpointRounding.AwayFromZero);
            if (handle == IntPtr.Zero) throw new Exception("Missing window or taskbar icon");
            using (var icon = Icon.FromHandle(handle)) {
                if (icon.Width != size || icon.Height != size)
                    throw new Exception("Expected a " + size + "px icon at " + dpi + " DPI");
            }
        }
    }
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, IntPtr process);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] private static extern bool AttachThreadInput(uint first, uint second, bool attach);
    [DllImport("user32.dll")] private static extern bool BringWindowToTop(IntPtr window);
    public static void Activate(IntPtr window) {
        uint current = GetCurrentThreadId();
        uint foreground = GetWindowThreadProcessId(GetForegroundWindow(), IntPtr.Zero);
        bool attached = current != foreground && AttachThreadInput(current, foreground, true);
        try {
            BringWindowToTop(window);
            SetForegroundWindow(window);
        } finally {
            if (attached) AttachThreadInput(current, foreground, false);
        }
    }
    [DllImport("user32.dll")] private static extern bool PrintWindow(IntPtr window, IntPtr destination, uint flags);
    [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr window);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr window, IntPtr context);
    [DllImport("gdi32.dll")] private static extern bool BitBlt(IntPtr target, int x, int y, int width, int height, IntPtr source, int sourceX, int sourceY, uint operation);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref Point point);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    public struct Point { public int x, y; }
    public struct Rect { public int left, top, right, bottom; }
    public static void Move(IntPtr window, double x, double y) {
        Rect rect;
        if (!GetClientRect(window, out rect)) throw new Exception("GetClientRect failed");
        Point point = new Point { x = (int)Math.Round(x * rect.right / 1500.0), y = (int)Math.Round(y * rect.bottom / 745.0) };
        if (!ClientToScreen(window, ref point) || !SetCursorPos(point.x, point.y)) throw new Exception("Pointer positioning failed");
    }
    private static Bitmap Crop(Bitmap client, double x, double y) {
        Rectangle region = new Rectangle((int)Math.Round(x * client.Width / 1500.0), (int)Math.Round(y * client.Height / 745.0),
            Math.Max(1, (int)Math.Round(27 * client.Width / 1500.0)), Math.Max(1, (int)Math.Round(27 * client.Height / 745.0)));
        return client.Clone(region, client.PixelFormat);
    }
    private static Bitmap CaptureClient(IntPtr window, out int method) {
        Rect rect;
        if (!GetClientRect(window, out rect)) throw new Exception("GetClientRect failed");
        Bitmap client = new Bitmap(rect.right, rect.bottom);
        method = 1;
        using (Graphics graphics = Graphics.FromImage(client)) {
            graphics.Clear(Color.Black);
            IntPtr target = graphics.GetHdc();
            bool printed;
            try { printed = PrintWindow(window, target, 3); } finally { graphics.ReleaseHdc(target); }
            bool textured = false;
            if (printed) using (Bitmap source = Crop(client, 21, 272)) {
                double[] texture = Texture(source);
                textured = texture[0] >= 16 && texture[1] >= 35;
            }
            if (!textured) {
                method = 2;
                IntPtr source = GetDC(window);
                if (source == IntPtr.Zero) { client.Dispose(); throw new Exception("GetDC(own HWND) failed"); }
                target = graphics.GetHdc();
                bool copied;
                try { copied = BitBlt(target, 0, 0, client.Width, client.Height, source, 0, 0, 0x00CC0020); }
                finally { graphics.ReleaseHdc(target); ReleaseDC(window, source); }
                if (!copied) { client.Dispose(); throw new Exception("Own HWND client capture failed"); }
            }
        }
        return client;
    }
    private static double[] Texture(Bitmap bitmap) {
        HashSet<int> colors = new HashSet<int>();
        int minR = 255, minG = 255, minB = 255, maxR = 0, maxG = 0, maxB = 0;
        for (int y = 0; y < bitmap.Height; ++y) for (int x = 0; x < bitmap.Width; ++x) {
            Color color = bitmap.GetPixel(x, y);
            colors.Add(color.ToArgb());
            minR = Math.Min(minR, color.R); maxR = Math.Max(maxR, color.R);
            minG = Math.Min(minG, color.G); maxG = Math.Max(maxG, color.G);
            minB = Math.Min(minB, color.B); maxB = Math.Max(maxB, color.B);
        }
        return new double[] { colors.Count, Math.Max(maxR - minR, Math.Max(maxG - minG, maxB - minB)) };
    }
    private static double Difference(Bitmap first, Bitmap second) {
        double difference = 0;
        for (int y = 0; y < first.Height; ++y) for (int x = 0; x < first.Width; ++x) {
            Color a = first.GetPixel(x, y), b = second.GetPixel(x, y);
            difference += Math.Abs(a.R - b.R) + Math.Abs(a.G - b.G) + Math.Abs(a.B - b.B);
        }
        return difference / (first.Width * first.Height * 3);
    }
    // Benchmark capture is confined to the launched HWND client, without focus
    // manipulation. The separate pointer smoke verifies actual desktop pixels.
    public static double[] InspectArtwork(IntPtr window, bool firstBag, bool lastBag) {
        int method;
        using (Bitmap client = CaptureClient(window, out method))
        using (Bitmap source = Crop(client, 21, 272)) {
            double[] reference = Texture(source);
            double[] result = new double[] { reference[0], reference[1], 0, 0, 0, 0, 255, method, -1 };
            if (firstBag) using (Bitmap target = Crop(client, 1120, 114)) {
                double[] texture = Texture(target);
                result[2] = texture[0]; result[3] = texture[1];
                result[6] = Difference(source, target);
                if (!lastBag) using (Bitmap empty = Crop(client, 1162, 114)) result[8] = Difference(target, empty);
            }
            if (lastBag) using (Bitmap target = Crop(client, 1456, 576)) {
                double[] texture = Texture(target);
                result[4] = texture[0]; result[5] = texture[1];
            }
            return result;
        }
    }
}
'@
[void][SwtorMeasureWindow]::SetProcessDPIAware()

function Set-Command([string]$Directory, [string]$Command) {
    $pending = Join-Path $Directory 'command.tmp'
    [IO.File]::WriteAllText($pending, $Command)
    Move-Item -LiteralPath $pending -Destination (Join-Path $Directory 'command.txt')
}

function Wait-Acknowledgement($Process, [string]$Directory, [string]$Phase, [int]$Occupied, [switch]$UseInstalledCatalog) {
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    $path = Join-Path $Directory "$Phase.json"
    while (-not (Test-Path -LiteralPath $path)) {
        if ($Process.HasExited) { throw "App exited ($($Process.ExitCode)) before $Phase acknowledgement." }
        $errorPath = Join-Path $Directory 'error.json'
        if (Test-Path -LiteralPath $errorPath) { throw "GUI rejected measurement: $(Get-Content -Raw -LiteralPath $errorPath)" }
        if ([DateTime]::UtcNow -gt $deadline) { throw "Timed out waiting for actual GUI $Phase acknowledgement." }
        Start-Sleep -Milliseconds 5
    }
    $ack = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
    $expectedItemCount = if ($UseInstalledCatalog) {
        @((Read-Inspection $Process $Directory).visible_catalog_ids).Count
    } else {
        $shopIds.Count
    }
    if ($expectedItemCount -lt 1 -or $ack.phase -ne $Phase -or $ack.catalog_count -ne $expectedItemCount -or $ack.bag_slots -ne 108 -or $ack.occupied -ne $Occupied) {
        throw "Unexpected displayed GUI model: $(ConvertTo-Json -Compress $ack)"
    }
    if ($ack.unix_micros -le 0) { throw 'Acknowledgement lacks its GUI update timestamp.' }
    return $ack
}

function Get-LaunchedTree($Process) {
    if ($Process.HasExited) { throw 'Measured process exited before sampling.' }
    $all = @(Get-CimInstance Win32_Process)
    $ids = [Collections.Generic.HashSet[int]]::new()
    [void]$ids.Add($Process.Id)
    do {
        $added = $false
        foreach ($candidate in $all) {
            if ($ids.Contains([int]$candidate.ParentProcessId) -and
                $candidate.CreationDate.ToUniversalTime() -ge $Process.StartTime.ToUniversalTime()) {
                if ($ids.Add([int]$candidate.ProcessId)) { $added = $true }
            }
        }
    } while ($added)
    return @($all | Where-Object { $ids.Contains([int]$_.ProcessId) })
}

function Get-PrivateWorkingSet($Process) {
    $tree = @(Get-LaunchedTree $Process)
    $counters = @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process)
    [long]$bytes = 0
    foreach ($member in $tree) {
        $counter = @($counters | Where-Object { [int]$_.IDProcess -eq [int]$member.ProcessId })
        if ($counter.Count -ne 1) { throw "Missing/ambiguous WorkingSetPrivate counter for process $($member.ProcessId)." }
        $bytes += [long]$counter[0].WorkingSetPrivate
    }
    if ($bytes -le 0) { throw 'No private resident memory was measured.' }
    return [pscustomobject]@{ bytes = $bytes; process_ids = @($tree | ForEach-Object { [int]$_.ProcessId }) }
}

function Wait-RenderedArtwork($Process, [IntPtr]$Window, [switch]$FirstBag, [switch]$LastBag) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $attempts = 0
    $captureMs = 0.0
    while ($watch.Elapsed.TotalSeconds -le $TimeoutSeconds) {
        if ($Process.HasExited) { throw 'Measured process exited before actual icon pixels were observed.' }
        $captureWatch = [Diagnostics.Stopwatch]::StartNew()
        $scores = [SwtorMeasureWindow]::InspectArtwork($Window, $FirstBag.IsPresent, $LastBag.IsPresent)
        $captureWatch.Stop()
        $captureMs += $captureWatch.Elapsed.TotalMilliseconds
        $attempts++
        $confirmed = $scores[0] -ge 16 -and $scores[1] -ge 35
        if ($FirstBag) { $confirmed = $confirmed -and $scores[2] -ge 16 -and $scores[3] -ge 35 -and $scores[6] -le 30 }
        if ($FirstBag -and -not $LastBag) { $confirmed = $confirmed -and $scores[8] -ge 8 }
        if ($LastBag) { $confirmed = $confirmed -and $scores[4] -ge 16 -and $scores[5] -ge 35 }
        if ($confirmed) {
            return [pscustomobject]@{
                first_observation_since_process_creation_ms = ([DateTime]::UtcNow - $Process.StartTime.ToUniversalTime()).TotalMilliseconds
                poll_count = $attempts; poll_sleep_ms = 5; total_capture_ms = $captureMs
                capture_method = $(if ($scores[7] -eq 1) { 'PrintWindow PW_CLIENTONLY|PW_RENDERFULLCONTENT' } else { 'GetDC(launched HWND client) + BitBlt' })
                last_capture_ms = $captureWatch.Elapsed.TotalMilliseconds; scores = $scores
            }
        }
        Start-Sleep -Milliseconds 5
    }
    throw "Actual icon pixels were not confirmed; catalog/bag texture and matching scores: $($scores -join ',')."
}

function Stop-LaunchedTree($Process) {
    if ($null -eq $Process -or $Process.HasExited) { return }
    # Snapshot identity as well as PID, so PID reuse cannot kill another app.
    try {
        $tree = @(Get-LaunchedTree $Process)
        foreach ($member in @($tree | Where-Object { $_.ProcessId -ne $Process.Id })) {
            $live = Get-CimInstance Win32_Process -Filter "ProcessId = $($member.ProcessId)"
            if ($null -ne $live -and $live.CreationDate -eq $member.CreationDate) {
                Stop-Process -Id $member.ProcessId -Force -ErrorAction SilentlyContinue
            }
        }
    } finally {
        # Retained Process owns the launched process handle, even if CIM fails.
        if (-not $Process.HasExited) { $Process.Kill() }
        [void]$Process.WaitForExit(5000)
    }
}

function Read-Inspection($Process, [string]$Directory) {
    $path = Join-Path $Directory 'inspect.json'
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    Set-Command $Directory 'inspect'
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    while (-not (Test-Path -LiteralPath $path)) {
        if ($Process.HasExited) { throw 'App exited during pointer smoke inspection.' }
        $errorPath = Join-Path $Directory 'error.json'
        if (Test-Path -LiteralPath $errorPath) { throw "GUI rejected inspection: $(Get-Content -Raw -LiteralPath $errorPath)" }
        if ([DateTime]::UtcNow -gt $deadline) { throw 'App did not acknowledge read-only inspect command.' }
        Start-Sleep -Milliseconds 5
    }
    $snapshot = Get-Content -Raw -Encoding UTF8 -LiteralPath $path | ConvertFrom-Json
    if ($snapshot.bag_catalog_ids.Count -lt 108 -or $snapshot.gear_catalog_ids.Count -ne 14) {
        throw 'Inspection is not the complete displayed bag and gear model.'
    }
    return $snapshot
}

function Invoke-PointerClick([IntPtr]$Window, [double]$X, [double]$Y, [switch]$Right) {
    if ([SwtorMeasureWindow]::GetForegroundWindow() -ne $Window) { throw 'Smoke app lost foreground focus; input stopped.' }
    [SwtorMeasureWindow]::Move($Window, $X, $Y)
    Start-Sleep -Milliseconds 80
    $down = if ($Right) { 0x0008 } else { 0x0002 }
    $up = if ($Right) { 0x0010 } else { 0x0004 }
    [SwtorMeasureWindow]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    [SwtorMeasureWindow]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 150
}

function Invoke-PointerDrag([IntPtr]$Window, [double]$X1, [double]$Y1, [double]$X2, [double]$Y2) {
    if ([SwtorMeasureWindow]::GetForegroundWindow() -ne $Window) { throw 'Smoke app lost foreground focus; input stopped.' }
    [SwtorMeasureWindow]::Move($Window, $X1, $Y1)
    Start-Sleep -Milliseconds 80
    [SwtorMeasureWindow]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    try {
        foreach ($step in 1..20) {
            [SwtorMeasureWindow]::Move($Window, ($X1 + ($X2 - $X1) * $step / 20), ($Y1 + ($Y2 - $Y1) * $step / 20))
            Start-Sleep -Milliseconds 20
        }
    } finally { [SwtorMeasureWindow]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 150
}

function Save-SmokeScreenshot($Process, [string]$Suffix = '') {
    if ($null -eq $Process -or $Process.HasExited) { return }
    $Process.Refresh()
    $window = $Process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero -or [SwtorMeasureWindow]::GetForegroundWindow() -ne $window) { return }
    Add-Type -AssemblyName System.Drawing
    $rect = New-Object 'SwtorMeasureWindow+Rect'
    $origin = New-Object 'SwtorMeasureWindow+Point'
    if (-not [SwtorMeasureWindow]::GetClientRect($window, [ref]$rect) -or
        -not [SwtorMeasureWindow]::ClientToScreen($window, [ref]$origin)) { return }
    $basePath = [IO.Path]::GetFullPath($OutputPath)
    $imagePath = Join-Path ([IO.Path]::GetDirectoryName($basePath)) ([IO.Path]::GetFileNameWithoutExtension($basePath) + $Suffix + '.png')
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($imagePath))
    $bitmap = [Drawing.Bitmap]::new($rect.right, $rect.bottom)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try { $graphics.CopyFromScreen($origin.x, $origin.y, 0, 0, $bitmap.Size) } finally { $graphics.Dispose() }
        $bitmap.Save($imagePath, [Drawing.Imaging.ImageFormat]::Png)
        Write-Host "Pointer smoke client screenshot: $imagePath"
    } finally { $bitmap.Dispose() }
}

function Get-BagPixelDigest([IntPtr]$Window,[ValidateRange(0,107)][int]$VisibleCell = 0) {
    # Actual desktop pixels inside a visible bag cell, excluding the slot border.
    Get-ClientPixelDigest $Window (1120 + ($VisibleCell % 9) * 42) (114 + [Math]::Floor($VisibleCell / 9) * 42) 27 27
}

function Get-ClientPixelDigest([IntPtr]$Window,[int]$X,[int]$Y,[int]$Width,[int]$Height) {
    if ([SwtorMeasureWindow]::GetForegroundWindow() -ne $Window) { throw 'Measured window lost foreground before pixel confirmation.' }
    Add-Type -AssemblyName System.Drawing
    $rect = New-Object 'SwtorMeasureWindow+Rect'
    $origin = New-Object 'SwtorMeasureWindow+Point'
    if (-not [SwtorMeasureWindow]::GetClientRect($Window, [ref]$rect)) { throw 'Cannot locate client area.' }
    $origin.x = [int][Math]::Round($X * $rect.right / 1500.0)
    $origin.y = [int][Math]::Round($Y * $rect.bottom / 745.0)
    if (-not [SwtorMeasureWindow]::ClientToScreen($Window, [ref]$origin)) { throw 'Cannot map client pixel region to desktop.' }
    $pixelWidth = [Math]::Max(1, [int][Math]::Round($Width * $rect.right / 1500.0))
    $pixelHeight = [Math]::Max(1, [int][Math]::Round($Height * $rect.bottom / 745.0))
    $bitmap = [Drawing.Bitmap]::new($pixelWidth, $pixelHeight)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try { $graphics.CopyFromScreen($origin.x, $origin.y, 0, 0, $bitmap.Size) } finally { $graphics.Dispose() }
        $stream = [IO.MemoryStream]::new()
        $hash = [Security.Cryptography.SHA256]::Create()
        try {
            $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Bmp)
            return [BitConverter]::ToString($hash.ComputeHash($stream.ToArray())).Replace('-', '')
        } finally { $hash.Dispose(); $stream.Dispose() }
    } finally { $bitmap.Dispose() }
}

function Invoke-MouseSmoke {
    [void][SwtorMeasureWindow]::SetProcessDPIAware()
    $directory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-native-measure-' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($directory)
    $process = $null
    try {
        Set-Command $directory 'ready'
        $start = [Diagnostics.ProcessStartInfo]::new($Executable)
        $start.UseShellExecute = $false
        $start.WorkingDirectory = $directory
        $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
        $process = [Diagnostics.Process]::Start($start)
        $null = Wait-Acknowledgement $process $directory 'ready' 0
        $process.Refresh()
        $window = $process.MainWindowHandle
        if ($window -eq [IntPtr]::Zero) { throw 'Smoke app has no native GUI window.' }
        [void][SwtorMeasureWindow]::ShowWindow($window, 9)
        [SwtorMeasureWindow]::Activate($window)
        Start-Sleep -Milliseconds 300
        if ($ScrollDiagnostics) {
            $initial = Read-Inspection $process $directory
            [SwtorMeasureWindow]::Move($window, 140, 280)
            [SwtorMeasureWindow]::mouse_event(0x0800, 0, 0, 4294967176, [UIntPtr]::Zero)
            Start-Sleep -Milliseconds 300
            $wheel = Read-Inspection $process $directory
            Invoke-PointerClick $window 275 207
            $afterWheelReset = Read-Inspection $process $directory
            Invoke-PointerClick $window 282 500
            $track = Read-Inspection $process $directory
            Invoke-PointerClick $window 275 207
            $beforeThumb = Read-Inspection $process $directory
            Invoke-PointerDrag $window 282 269 282 600
            $thumb = Read-Inspection $process $directory
            $diagnostic = [ordered]@{
                initial = $initial.shop_scroll_y; wheel_down = $wheel.shop_scroll_y
                after_wheel_reset = $afterWheelReset.shop_scroll_y; track_click = $track.shop_scroll_y
                before_thumb = $beforeThumb.shop_scroll_y; after_thumb = $thumb.shop_scroll_y
            }
            $outputFullPath = [IO.Path]::GetFullPath($OutputPath)
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($outputFullPath))
            $json = ConvertTo-Json $diagnostic
            [IO.File]::WriteAllText($outputFullPath, $json)
            $json
            return
        }
        $catalog = $bundledCatalog
        $commentsPath = Join-Path $PSScriptRoot '../data/vendor-comments.json'
        $comments = Get-Content -Raw -Encoding UTF8 -LiteralPath $commentsPath | ConvertFrom-Json
        if (@($comments.onLoad).Count -eq 0 -or @($comments.onBuy).Count -lt 2) { throw 'Vendor comment data requires greetings and at least two purchase comments.' }
        $greeting = Read-Inspection $process $directory
        if ($comments.onLoad -cnotcontains $greeting.vendor_comment) { throw 'Initial displayed vendor comment is not an onLoad greeting.' }
        $helmetId = -1
        foreach ($index in 0..($catalog.Count - 1)) {
            if ($catalog[$index].name -eq "Kalikoran Decimator's Headgear") { $helmetId = $index; break }
        }
        if ($helmetId -lt 0) { throw 'Reference Kalikoran helmet is absent from bundled catalog.' }
        # These are logical client coordinates from native/ui/main.slint.
        Invoke-PointerClick $window 52 207
        Invoke-PointerClick $window 84 244
        Invoke-PointerClick $window 700 210
        Invoke-PointerClick $window 225 207
        Invoke-PointerClick $window 214 244
        Invoke-PointerClick $window 700 210
        $filtered = Read-Inspection $process $directory
        if ($filtered.vendor_comment -cne $greeting.vendor_comment) { throw 'Pointer filters changed the displayed greeting without a purchase.' }
        if ($filtered.visible_catalog_ids.Count -ge $shopIds.Count -or $filtered.visible_catalog_ids.Count -eq 0) { throw 'Pointer filters did not narrow the real catalog.' }
        if ($filtered.visible_catalog_ids[0] -ne $helmetId) { throw "Filtered first row is $($filtered.visible_catalog_ids[0]), expected original catalog id $helmetId." }
        $emptyBagPixels = Get-BagPixelDigest $window
        Invoke-PointerClick $window 140 280 -Right
        $bought = Read-Inspection $process $directory
        if ($bought.bag_catalog_ids[0] -ne $helmetId) { throw 'Pointer purchase did not reach displayed bag slot0.' }
        if ($comments.onBuy -cnotcontains $bought.vendor_comment) { throw 'Successful pointer purchase did not display an onBuy comment.' }
        Start-Sleep -Milliseconds 300
        $purchasedBagPixels = Get-BagPixelDigest $window
        if ($emptyBagPixels -eq $purchasedBagPixels) { throw 'GUI model changed but actual displayed bag0 interior pixels did not change after purchase.' }
        # Purchase's right-down hides the tooltip: leave and reenter deliberately.
        [SwtorMeasureWindow]::Move($window, 700, 210)
        Start-Sleep -Milliseconds 80
        [SwtorMeasureWindow]::Move($window, 140, 280)
        Start-Sleep -Milliseconds 300
        Save-SmokeScreenshot $process '-tooltip'
        Invoke-PointerDrag $window 1133 127 1175 127
        $moved = Read-Inspection $process $directory
        if ($moved.bag_catalog_ids[0] -ne -1 -or $moved.bag_catalog_ids[1] -ne $helmetId) { throw 'Pointer drag did not move bag0 to bag1.' }
        if ($moved.vendor_comment -cne $bought.vendor_comment) { throw 'Moving an item changed the displayed vendor comment.' }
        Invoke-PointerClick $window 140 280 -Right
        $beforeRejected = Read-Inspection $process $directory
        if ($beforeRejected.bag_catalog_ids[0] -ne $helmetId -or $beforeRejected.bag_catalog_ids[1] -ne $helmetId) { throw 'Second pointer purchase did not reach the displayed free bag slot.' }
        if ($comments.onBuy -cnotcontains $beforeRejected.vendor_comment -or $beforeRejected.vendor_comment -ceq $bought.vendor_comment) { throw 'Second successful pointer purchase did not choose a different onBuy comment.' }
        Invoke-PointerDrag $window 1133 127 1175 127
        $rejected = Read-Inspection $process $directory
        if (($beforeRejected.bag_catalog_ids -join ',') -ne ($rejected.bag_catalog_ids -join ',')) { throw 'Dragging into an occupied slot mutated the displayed bag.' }
        if ($rejected.vendor_comment -cne $beforeRejected.vendor_comment) { throw 'Rejected occupied drop changed the displayed vendor comment.' }
        Invoke-PointerClick $window 1175 127 -Right
        $equipped = Read-Inspection $process $directory
        if ($equipped.bag_catalog_ids[1] -ne -1 -or $equipped.gear_catalog_ids -notcontains $helmetId -or $equipped.accuracy -ne 918) { throw 'Pointer equip did not update displayed gear and Accuracy918.' }
        if ($equipped.vendor_comment -cne $beforeRejected.vendor_comment) { throw 'Equipping an item changed the displayed vendor comment.' }
        Invoke-PointerClick $window 988 398 -Right
        $unequipped = Read-Inspection $process $directory
        if ($unequipped.gear_catalog_ids -contains $helmetId -or $unequipped.bag_catalog_ids[1] -ne $helmetId -or $unequipped.accuracy -ne 0) { throw 'Pointer unequip did not restore displayed bag and Accuracy0.' }
        if ($unequipped.vendor_comment -cne $beforeRejected.vendor_comment) { throw 'Unequipping an item changed the displayed vendor comment.' }
        Invoke-PointerClick $window 275 207
        $reset = Read-Inspection $process $directory
        if (($reset.visible_catalog_ids -join ',') -ne ($shopIds -join ',')) { throw 'Pointer reset did not restore the active shop in catalog order.' }
        Invoke-PointerDrag $window 282 269 282 600
        $scrolled = Read-Inspection $process $directory
        if ($scrolled.shop_scroll_y -eq $reset.shop_scroll_y) { throw "Dragging custom scrollbar thumb did not change actual shop offset ($($reset.shop_scroll_y) -> $($scrolled.shop_scroll_y))." }
        [SwtorMeasureWindow]::Move($window, 140, 280)
        [SwtorMeasureWindow]::mouse_event(0x0800, 0, 0, 120, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 150
        $wheeled = Read-Inspection $process $directory
        if ($wheeled.shop_scroll_y -eq $scrolled.shop_scroll_y) { throw 'Real mouse wheel did not change actual shop offset.' }
        $longest = $comments.onBuy | Sort-Object -Property Length -Descending | Select-Object -First 1
        for ($attempt=0; $attempt -lt 40; $attempt++) {
            Invoke-PointerClick $window 140 280 -Right
            $quoteState = Read-Inspection $process $directory
            if ($quoteState.vendor_comment -ceq $longest) { break }
        }
        if ($quoteState.vendor_comment -cne $longest) { throw 'The longest purchase line was never shown.' }
        [SwtorMeasureWindow]::Move($window,110,130)
        Start-Sleep -Milliseconds 150
        $quoteTop = Get-ClientPixelDigest $window 25 88 250 96
        [SwtorMeasureWindow]::mouse_event(0x0800,0,0,4294966816,[UIntPtr]::Zero)
        Start-Sleep -Milliseconds 180
        if ((Get-ClientPixelDigest $window 25 88 250 96) -eq $quoteTop) { throw 'The end of the longest purchase line is unreachable by scrolling.' }
        if ((Read-Inspection $process $directory).shop_scroll_y -ne $quoteState.shop_scroll_y) { throw 'Scrolling the quote moved the shop catalog.' }
        [SwtorMeasureWindow]::mouse_event(0x0800,0,0,480,[UIntPtr]::Zero)
        Start-Sleep -Milliseconds 180
        if ((Get-ClientPixelDigest $window 25 88 250 96) -ne $quoteTop) { throw 'Scrolling back did not restore the beginning of the line.' }
        Invoke-PointerClick $window 600 53
        $details = Read-Inspection $process $directory
        if ($details.pages.active_page -ne 'Dashboard') { throw 'Could not leave the home screen.' }
        Invoke-PointerClick $window 485 53
        $back = Read-Inspection $process $directory
        if ($back.pages.active_page -ne 'Home' -or $comments.onLoad -cnotcontains $back.vendor_comment) { throw 'Returning to the main screen did not select an original opening line.' }
        $result = [ordered]@{
            mode = 'real Windows pointer smoke'; passed = $true; original_helmet_catalog_id = $helmetId
            executable = $Executable; executable_sha256 = $ExecutableSha256; executable_bytes = $ExecutableBytes
            purchase_pixel_confirmation = @{ empty_bag0_sha256 = $emptyBagPixels; purchased_bag0_sha256 = $purchasedBagPixels; wait_after_model_update_ms = 300 }
            timing_limit = 'Pixel confirmation is a separate smoke assertion after real filtered input and a render pause; benchmark startup measures process creation to GUI model update.'
            checks = @('onLoad greeting survives filters', 'category and rating filters', 'purchase displayed original catalog item and onBuy comment', 'next successful purchase changes onBuy comment', 'drag to free cell preserves comment', 'occupied drop rejected and preserves comment', 'equip Accuracy918 preserves comment', 'unequip Accuracy0 preserves comment', 'reset restores full catalog', 'custom thumb drag', 'mouse wheel', 'long original vendor line scrolls independently in both directions', 'return home selects an original greeting')
            snapshots = @{ greeting = $greeting; filtered = $filtered; bought = $bought; moved = $moved; second_purchase = $beforeRejected; occupied_drop = $rejected; equipped = $equipped; unequipped = $unequipped; reset = $reset; scrolled = $scrolled; wheeled = $wheeled }
        }
        $outputFullPath = [IO.Path]::GetFullPath($OutputPath)
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($outputFullPath))
        $json = ConvertTo-Json -Depth 6 $result
        [IO.File]::WriteAllText($outputFullPath, $json)
        [pscustomobject]@{ passed = $true; checks = $result.checks; result_path = $outputFullPath; executable_sha256 = $ExecutableSha256 } | ConvertTo-Json
    } finally {
        try { Save-SmokeScreenshot $process } catch { Write-Warning "Smoke screenshot unavailable: $_" }
        try { Stop-LaunchedTree $process } finally {
            $resolved = [IO.Path]::GetFullPath($directory)
            $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
            if (-not $resolved.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
                -not ([IO.Path]::GetFileName($resolved)).StartsWith('swtor-native-measure-')) { throw "Refusing cleanup outside measurement temp directory: $resolved" }
            Remove-Item -LiteralPath $resolved -Recurse -Force
            if ($null -ne $process) { $process.Dispose() }
        }
    }
}

if ($HelpersOnly) { return }
if ($MouseSmoke -or $ScrollDiagnostics) { Invoke-MouseSmoke; return }

$runs = @()
foreach ($run in 1..3) {
    foreach ($state in @('empty', 'filled')) {
        $directory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-native-measure-' + [Guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($directory)
        $process = $null
        try {
            $initialCommand = if ($state -eq 'empty') { 'ready' } else { 'purchase' }
            Set-Command $directory $initialCommand
            $start = [Diagnostics.ProcessStartInfo]::new($Executable)
            $start.UseShellExecute = $false
            $start.WorkingDirectory = $directory
            $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
            $process = [Diagnostics.Process]::Start($start)
            $expected = if ($state -eq 'empty') { 0 } else { 1 }
            $first = Wait-Acknowledgement $process $directory $initialCommand $expected
            $startupMs = $null
            $firstRenderedIcon = $null
            $process.Refresh()
            $window = $process.MainWindowHandle
            if ($window -eq [IntPtr]::Zero) { throw 'Acknowledged app has no native GUI window.' }
            if ($state -eq 'filled') {
                $epochTicks = [DateTime]::new(1970, 1, 1, 0, 0, 0, [DateTimeKind]::Utc).Ticks
                $createdMicros = ($process.StartTime.ToUniversalTime().Ticks - $epochTicks) / 10.0
                $startupMs = ([double]$first.unix_micros - $createdMicros) / 1000.0
                if ($startupMs -lt 0) { throw 'GUI update precedes process creation; timestamps are invalid.' }
                $firstRenderedIcon = Wait-RenderedArtwork $process $window -FirstBag
                Set-Command $directory 'fill'
                $null = Wait-Acknowledgement $process $directory 'fill' 108
                $renderedState = Wait-RenderedArtwork $process $window -FirstBag -LastBag
            } else {
                $renderedState = Wait-RenderedArtwork $process $window
            }
            if (-not $Visible) { [void][SwtorMeasureWindow]::ShowWindow($window, 0) }
            Start-Sleep -Seconds 9
            $memory = Get-PrivateWorkingSet $process
            $row = [pscustomobject]@{
                run = $run; state = $state; private_working_set_bytes = $memory.bytes
                private_working_set_mib = $memory.bytes / 1MB; startup_to_purchase_ms = $startupMs
                first_observed_rendered_client_icon = $firstRenderedIcon; rendered_state_confirmation = $renderedState
                process_ids = $memory.process_ids
            }
            $runs += $row
            Write-Host ("Run {0} {1}: {2:N2} MiB; purchase {3} ms" -f $run, $state, $row.private_working_set_mib, $startupMs)
        } finally {
            try { Stop-LaunchedTree $process } finally {
                # The absolute random directory is created here, never supplied by the app.
                $resolved = [IO.Path]::GetFullPath($directory)
                $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
                if (-not $resolved.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
                    -not ([IO.Path]::GetFileName($resolved)).StartsWith('swtor-native-measure-')) {
                    throw "Refusing cleanup outside measurement temp directory: $resolved"
                }
                Remove-Item -LiteralPath $resolved -Recurse -Force
                if ($null -ne $process) { $process.Dispose() }
            }
        }
    }
}
$empty = @($runs | Where-Object state -eq 'empty' | ForEach-Object private_working_set_mib | Sort-Object)
$filled = @($runs | Where-Object state -eq 'filled' | ForEach-Object private_working_set_mib | Sort-Object)
$startup = @($runs | Where-Object state -eq 'filled' | ForEach-Object startup_to_purchase_ms | Sort-Object)
$renderedIcon = @($runs | Where-Object state -eq 'filled' | ForEach-Object { $_.first_observed_rendered_client_icon.first_observation_since_process_creation_ms } | Sort-Object)
$result = [ordered]@{
    executable = $Executable; measured_at_utc = [DateTime]::UtcNow.ToString('o')
    executable_sha256 = $ExecutableSha256; executable_bytes = $ExecutableBytes
    operating_system = [Environment]::OSVersion.VersionString; logical_client_size = @(1500, 745)
    wait_seconds_after_state = 9; runs_per_state = 3; catalog_count = $shopIds.Count; bag_slots = 108
    filled_purchase_sequence = 'Original catalog indices 0 through 107, dispatched through ordinary GUI buy callbacks.'
    startup_event = 'OS process creation timestamp to app-side verification that the first normal buy callback updated the displayed Slint bag model.'
    artwork_score_fields = @('shop0_unique_colors', 'shop0_spatial_channel_range', 'bag0_unique_colors', 'bag0_spatial_channel_range', 'bag107_unique_colors', 'bag107_spatial_channel_range', 'shop0_to_bag0_mean_absolute_rgb_difference', 'capture_method_1_PrintWindow_2_GetDC', 'bag0_to_adjacent_empty_mean_absolute_rgb_difference')
    memory_window_visibility = $(if ($Visible) { 'visible' } else { 'hidden after GUI model and rendered client icon confirmation' })
    medians = @{ empty_mib = $empty[1]; filled_mib = $filled[1]; startup_to_purchase_ms = $startup[1]; first_observed_rendered_client_icon_ms = $renderedIcon[1] }
    electron_reference = @{ empty_mib = 75.6; filled_mib = 92.2; startup_to_purchase_ms = 1076 }
    limits = @(
        'Comparable startup_to_purchase_ms uses GUI callback and displayed Slint model acknowledgement.'
        'first_observed_rendered_client_icon_ms is a separate upper bound: first own-HWND client capture with textured bag0 artwork matching shop0 (mean RGB difference <=30), after model acknowledgement.'
        'Texture requires at least16 colors and a spatial per-channel range >=35; first-purchase bag0 must also differ from adjacent empty bag1 by mean RGB >=8.'
        'Client capture uses PrintWindow(client only, render full content), falling back to GetDC(launched HWND)+BitBlt; it does not establish compositor presentation. Real pointer smoke separately verifies visible screen pixels.'
        'Rendered-client icon observation includes 5ms polling sleeps, capture/inspection cost, and OS scheduling; per-run capture overhead and API are recorded. No thread input attachment or forced focus is used.'
        'Before hiding, empty runs verify textured catalog artwork; filled runs also verify textured artwork in last bag cell107 and matching artwork in bag0.'
        'Startup uses OS process creation to app-side GUI model update, including window setup and callback dispatch.'
        'WorkingSetPrivate is summed over the live descendant tree; it is not private committed bytes.'
        'Default memory sampling hides the native window after model and rendered icon verification, as in the hidden Electron reference; -Visible changes this condition.'
        'Six independent release launches: three empty and three first-purchase-then-filled states.'
    )
    runs = $runs
}
$json = ConvertTo-Json -Depth 6 $result
$outputFullPath = [IO.Path]::GetFullPath($OutputPath)
[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($outputFullPath))
[IO.File]::WriteAllText($outputFullPath, $json)
$json
