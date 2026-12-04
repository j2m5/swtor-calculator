# Real Windows cursor and visible-pixel regression. No builds or persistent state.
# Normal runs fail on a regression. Use -ReportOnly to measure an old binary.
# Successful runs retain JSON and screenshots of the first screen and tooltips.
[CmdletBinding()]
param(
    [string]$Executable = '',
    [string]$OutputPath = '',
    # Inspect an already captured client PNG without launching or touching input.
    [string]$ScreenshotPath = '',
    [switch]$ReportOnly,
    [ValidateRange(0.5, 2)][double]$ScaleFactor = 1
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $Executable) { $Executable = Join-Path $PSScriptRoot '../target/release/swtor-calculator.exe' }
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '../target/visual-refresh/current.json' }
if (-not $ScreenshotPath) {
    . "$PSScriptRoot/measure-windows.ps1" -Executable $Executable -OutputPath $OutputPath -HelpersOnly
}

Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;

public sealed class SwtorCursorSample {
    public int HotspotX, HotspotY, Width, Height;
    public int ExpectedSize;
    public bool Visible;
    public string BitmapSha256;
    public double OpaqueCoreError, TransparentExteriorError;
    public double CoreTolerance, ExteriorTolerance;
    public bool MatchesSource {
        get {
            return Width == ExpectedSize && Height == ExpectedSize &&
                OpaqueCoreError <= CoreTolerance && TransparentExteriorError <= ExteriorTolerance;
        }
    }
}
public sealed class SwtorInkBounds {
    public double Left, Top, Right, Bottom, PhysicalCenterY;
    public int PixelCount;
    public double CenterY { get { return (Top + Bottom) / 2; } }
}
public sealed class SwtorCurrencySample {
    public SwtorInkBounds Glyph, Digits;
    public double CenterDeltaY { get { return Glyph.CenterY - Digits.CenterY; } }
    public double CenterDeltaPixels { get { return Glyph.PhysicalCenterY - Digits.PhysicalCenterY; } }
}
public sealed class SwtorTextSample {
    public double FirstLineHeight, DenseFraction;
    public int InkPixels, DensePixels, FirstPhysicalRow, LastPhysicalRow;
}
public static class SwtorVisualProbe {
    [StructLayout(LayoutKind.Sequential)]
    private struct CursorInfo {
        public int Size, Flags;
        public IntPtr Cursor;
        public int X, Y;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct IconInfo {
        public bool IsIcon;
        public uint HotspotX, HotspotY;
        public IntPtr Mask, Color;
    }
    public struct Point { public int X, Y; }
    [DllImport("user32.dll")] private static extern bool GetCursorInfo(ref CursorInfo info);
    [DllImport("user32.dll")] private static extern bool GetIconInfo(IntPtr cursor, out IconInfo info);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr bitmap);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")]
    private static extern bool DrawIconEx(IntPtr dc, int x, int y, IntPtr icon,
        int width, int height, uint step, IntPtr brush, uint flags);

    private static Bitmap ScaleReference(Bitmap original, int size) {
        if (original.Width == size) return new Bitmap(original);
        var result = new Bitmap(size, size);
        using (Graphics graphics = Graphics.FromImage(result))
        using (var attributes = new System.Drawing.Imaging.ImageAttributes()) {
            // Both the app's triangle sampler and this independent reference
            // use linear filtering. A small tolerance permits subpixel rounding.
            graphics.CompositingMode = System.Drawing.Drawing2D.CompositingMode.SourceCopy;
            graphics.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBilinear;
            graphics.PixelOffsetMode = System.Drawing.Drawing2D.PixelOffsetMode.Half;
            attributes.SetWrapMode(System.Drawing.Drawing2D.WrapMode.TileFlipXY);
            graphics.DrawImage(original, new Rectangle(0, 0, size, size), 0, 0,
                original.Width, original.Height, GraphicsUnit.Pixel, attributes);
        }
        return result;
    }
    public static SwtorCursorSample Cursor(string expectedPath, int expectedSize, string failureImagePath) {
        var cursor = new CursorInfo { Size = Marshal.SizeOf(typeof(CursorInfo)) };
        IconInfo icon;
        if (!GetCursorInfo(ref cursor) || !GetIconInfo(cursor.Cursor, out icon))
            throw new Exception("Cannot inspect actual OS cursor");
        try {
            using (Bitmap native = Image.FromHbitmap(icon.Color != IntPtr.Zero ? icon.Color : icon.Mask))
            using (Bitmap original = new Bitmap(expectedPath))
            using (Bitmap expected = ScaleReference(original, expectedSize)) {
                var result = new SwtorCursorSample {
                    HotspotX = (int)icon.HotspotX, HotspotY = (int)icon.HotspotY,
                    Width = native.Width, Height = native.Height, Visible = cursor.Flags == 1,
                    ExpectedSize = expectedSize,
                    OpaqueCoreError = 255, TransparentExteriorError = 255,
                    CoreTolerance = expectedSize == 32 ? 1 : 4,
                    ExteriorTolerance = expectedSize == 32 ? 1 : 2
                };
                using (var stream = new MemoryStream())
                using (var sha = SHA256.Create()) {
                    native.Save(stream, System.Drawing.Imaging.ImageFormat.Bmp);
                    result.BitmapSha256 = BitConverter.ToString(sha.ComputeHash(stream.ToArray())).Replace("-", "");
                }
                if (expected.Size == native.Size) {
                    double coreError = 0, exteriorError = 0;
                    int coreSamples = 0, exteriorSamples = 0;
                    // winit's Windows device bitmap and 1bpp mask handle partial
                    // alpha differently from ideal PNG blending. Exact opaque
                    // artwork and clear exterior still verify the original shape.
                    foreach (Color background in new [] { Color.Black, Color.White })
                    using (var actual = new Bitmap(native.Width, native.Height)) {
                        using (Graphics graphics = Graphics.FromImage(actual)) {
                            graphics.Clear(background);
                            IntPtr dc = graphics.GetHdc();
                            try {
                                if (!DrawIconEx(dc, 0, 0, cursor.Cursor, actual.Width, actual.Height, 0, IntPtr.Zero, 3))
                                    throw new Exception("Cannot render actual OS cursor");
                            } finally { graphics.ReleaseHdc(dc); }
                        }
                        for (int y = 0; y < actual.Height; y++)
                        for (int x = 0; x < actual.Width; x++) {
                            Color source = expected.GetPixel(x, y), rendered = actual.GetPixel(x, y);
                            if (source.A == 255) {
                                coreError += RgbDifference(rendered, source);
                                coreSamples += 3;
                            }
                            if (source.A == 0) {
                                exteriorError += RgbDifference(rendered, background);
                                exteriorSamples += 3;
                            }
                        }
                    }
                    result.OpaqueCoreError = coreSamples > 0 ? coreError / coreSamples : 255;
                    result.TransparentExteriorError = exteriorSamples > 0 ? exteriorError / exteriorSamples : 255;
                }
                if (!result.MatchesSource) native.Save(failureImagePath);
                return result;
            }
        } finally {
            if (icon.Color != IntPtr.Zero) DeleteObject(icon.Color);
            if (icon.Mask != IntPtr.Zero) DeleteObject(icon.Mask);
        }
    }
    private static int RgbDifference(Color a, Color b) {
        return Math.Abs(a.R - b.R) + Math.Abs(a.G - b.G) + Math.Abs(a.B - b.B);
    }
    private static bool IsGreen(Color c) {
        return c.G > 100 && c.G > c.R * 1.3 && c.G > c.B * 1.2;
    }
    public static SwtorTextSample Text(string path, Rectangle region, bool gold) {
        using (var image = new Bitmap(path)) {
            double sx = image.Width / 1500.0, sy = image.Height / 745.0;
            int left = (int)Math.Round(region.Left * sx), top = (int)Math.Round(region.Top * sy);
            int right = (int)Math.Round(region.Right * sx), bottom = (int)Math.Round(region.Bottom * sy);
            Color background = image.GetPixel(Math.Max(0, left - 1), top);
            Color foreground = gold ? Color.FromArgb(233, 189, 84) : Color.FromArgb(212, 209, 203);
            double dr = foreground.R - background.R, dg = foreground.G - background.G;
            double db = foreground.B - background.B, norm = dr * dr + dg * dg + db * db;
            var sample = new SwtorTextSample { FirstPhysicalRow = -1, LastPhysicalRow = -1 };
            // Measure the first actual line, so wrapping cannot disguise tiny letters
            // by increasing the total name bounding box. Keep antialias coverage and
            // dense strokes separate; raw bright-pixel counts favor larger DPI.
            for (int y = top; y < bottom; y++) {
                int ink = 0, dense = 0;
                for (int x = left; x < right; x++) {
                    Color c = image.GetPixel(x, y);
                    if (gold && c.G - background.G > c.R - background.R) continue;
                    double coverage = ((c.R - background.R) * dr + (c.G - background.G) * dg +
                        (c.B - background.B) * db) / norm;
                    if (coverage >= 0.20) ink++;
                    if (coverage >= 0.75) dense++;
                }
                if (ink == 0) {
                    if (sample.FirstPhysicalRow >= 0) break;
                    continue;
                }
                if (sample.FirstPhysicalRow < 0) sample.FirstPhysicalRow = y;
                sample.LastPhysicalRow = y;
                sample.InkPixels += ink; sample.DensePixels += dense;
            }
            sample.FirstLineHeight = sample.InkPixels == 0 ? 0 :
                (sample.LastPhysicalRow - sample.FirstPhysicalRow + 1) / sy;
            sample.DenseFraction = sample.InkPixels == 0 ? 0 : sample.DensePixels / (double)sample.InkPixels;
            return sample;
        }
    }
    public static SwtorInkBounds Ink(string path, Rectangle logicalRegion, bool gold) {
        using (var image = new Bitmap(path)) {
            double sx = image.Width / 1500.0, sy = image.Height / 745.0;
            int left = (int)Math.Round(logicalRegion.Left * sx);
            int top = (int)Math.Round(logicalRegion.Top * sy);
            int right = (int)Math.Round(logicalRegion.Right * sx);
            int bottom = (int)Math.Round(logicalRegion.Bottom * sy);
            int minX = right, minY = bottom, maxX = -1, maxY = -1, count = 0;
            for (int y = top; y < bottom; y++)
            for (int x = left; x < right; x++) {
                Color c = image.GetPixel(x, y);
                bool ink = gold ? c.R > 140 && c.G > 100 && c.R > c.G && c.B < c.R * 0.5 : IsGreen(c);
                if (!ink) continue;
                minX = Math.Min(minX, x); minY = Math.Min(minY, y);
                maxX = Math.Max(maxX, x); maxY = Math.Max(maxY, y); count++;
            }
            if (count == 0) throw new Exception("No colored ink in expected screenshot region");
            return new SwtorInkBounds {
                Left = minX / sx, Top = minY / sy, Right = maxX / sx,
                Bottom = maxY / sy, PhysicalCenterY = (minY + maxY) / 2.0, PixelCount = count
            };
        }
    }
    public static SwtorCurrencySample Currency(string path, Rectangle region) {
        using (var image = new Bitmap(path)) {
            double sx = image.Width / 1500.0, sy = image.Height / 745.0;
            bool started = false;
            int gap = 0, split = -1;
            // Locate the first gap between the symbol and digits, allowing the
            // centered balance row to change its position when its amount changes.
            for (int x = (int)Math.Round(region.Left * sx); x < (int)Math.Round(region.Right * sx); x++) {
                bool ink = false;
                for (int y = (int)Math.Round(region.Top * sy); y < (int)Math.Round(region.Bottom * sy); y++) {
                    if (IsGreen(image.GetPixel(x, y))) { ink = true; break; }
                }
                if (ink) {
                    if (started && gap >= 1) { split = x - gap; break; }
                    started = true; gap = 0;
                } else if (started) gap++;
            }
            if (split < 0) throw new Exception("Cannot separate currency symbol and digits");
            int boundary = (int)Math.Round(split / sx);
            return new SwtorCurrencySample {
                Glyph = Ink(path, Rectangle.FromLTRB(region.Left, region.Top, boundary, region.Bottom), false),
                Digits = Ink(path, Rectangle.FromLTRB(boundary, region.Top, region.Right, region.Bottom), false)
            };
        }
    }
    public static double Difference(string first, string second, Rectangle region) {
        using (var a = new Bitmap(first))
        using (var b = new Bitmap(second)) {
            double sx = a.Width / 1500.0, sy = a.Height / 745.0, sum = 0;
            int count = 0;
            for (int y = (int)Math.Round(region.Top * sy); y < (int)Math.Round(region.Bottom * sy); y++)
            for (int x = (int)Math.Round(region.Left * sx); x < (int)Math.Round(region.Right * sx); x++) {
                sum += RgbDifference(a.GetPixel(x, y), b.GetPixel(x, y)); count += 3;
            }
            return sum / count;
        }
    }
}
'@

function Measure-TextReadability([string]$Path) {
    $mastery = [SwtorVisualProbe]::Text($Path, [Drawing.Rectangle]::new(350, 295, 140, 25), $false)
    $name = [SwtorVisualProbe]::Text($Path, [Drawing.Rectangle]::new(62, 255, 207, 32), $true)
    $qualityFilter = [SwtorVisualProbe]::Text($Path, [Drawing.Rectangle]::new(98, 196, 80, 23), $false)
    $vendorRole = [SwtorVisualProbe]::Text($Path, [Drawing.Rectangle]::new(74, 62, 120, 21), $true)
    # Intelligence Agent's Breastplate wraps in the third shop row.
    $thirdRow = [Drawing.Rectangle]::new(61, 382, 207, 63)
    $wrapped = [SwtorVisualProbe]::Ink($Path, $thirdRow, $true)
    $price = [SwtorVisualProbe]::Ink($Path, $thirdRow, $false)
    $image = [Drawing.Bitmap]::new($Path)
    try { $scale = $image.Height / 745.0 } finally { $image.Dispose() }
    # A 15px font must produce readable letters, rather than only a larger
    # layout box. Half a device pixel permits fractional-scale rounding.
    $checks = [ordered]@{
        mastery_visible_letter_height = $mastery.FirstLineHeight + 0.5 / $scale -ge 13
        shop_name_visible_letter_height = $name.FirstLineHeight + 0.5 / $scale -ge 14
        shop_filter_visible_letter_height = $qualityFilter.FirstLineHeight + 0.5 / $scale -ge 11
        vendor_role_visible_letter_height = $vendorRole.FirstLineHeight + 0.5 / $scale -ge 12
        text_has_dense_strokes = [Math]::Min($mastery.DenseFraction, $name.DenseFraction) -ge (0.43 * [Math]::Min(1.0, $scale))
        wrapped_name_fits_above_price = $wrapped.Bottom - $wrapped.Top -gt 24 -and $wrapped.Bottom -lt $price.Top
    }
    return [pscustomobject]@{ checks=$checks; mastery=$mastery; first_gold_item_name=$name; quality_filter=$qualityFilter; vendor_role=$vendorRole }
}

if ($ScreenshotPath) {
    $ScreenshotPath = (Resolve-Path -LiteralPath $ScreenshotPath).Path
    $text = Measure-TextReadability $ScreenshotPath
    $passed = @($text.checks.Values | Where-Object { -not $_ }).Count -eq 0
    $result = [ordered]@{ passed=$passed; screenshot=$ScreenshotPath; text_readability=$text }
    $outputFullPath = [IO.Path]::GetFullPath($OutputPath)
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($outputFullPath))
    [IO.File]::WriteAllText($outputFullPath, (ConvertTo-Json -Depth 7 $result))
    $result | ConvertTo-Json -Depth 7
    if (-not $passed -and -not $ReportOnly) { throw 'Visible text readability regression; inspect saved JSON.' }
    return
}

$directory = Join-Path ([IO.Path]::GetTempPath()) ('swtor-native-measure-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($directory)
$outputFullPath = [IO.Path]::GetFullPath($OutputPath)
$imageBase = Join-Path ([IO.Path]::GetDirectoryName($outputFullPath)) ([IO.Path]::GetFileNameWithoutExtension($outputFullPath))
[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($outputFullPath))
$process = $null
try {
    Set-Command $directory 'ready'
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $directory
    $start.EnvironmentVariables['SWTOR_MEASURE_DIR'] = $directory
    $start.EnvironmentVariables['SLINT_SCALE_FACTOR'] = $ScaleFactor.ToString([Globalization.CultureInfo]::InvariantCulture)
    $process = [Diagnostics.Process]::Start($start)
    $null = Wait-Acknowledgement $process $directory 'ready' 0
    $process.Refresh()
    $window = $process.MainWindowHandle
    if ($window -eq [IntPtr]::Zero) { throw 'Launched app has no native window.' }
    $windowTitle = $process.MainWindowTitle
    $versionInfo = [Diagnostics.FileVersionInfo]::GetVersionInfo($Executable)
    [void][SwtorMeasureWindow]::ShowWindow($window, 9)
    [SwtorMeasureWindow]::Activate($window)
    Start-Sleep -Milliseconds 500
    $client = New-Object 'SwtorMeasureWindow+Rect'
    $null = [SwtorMeasureWindow]::GetClientRect($window, [ref]$client)
    # Force a real move if the previous test ended at the first target.
    [SwtorMeasureWindow]::Move($window, 700, 200)
    Start-Sleep -Milliseconds 150
    $targets = @(
        @{ Name='ordinary'; X=700; Y=240; Clickable=$false },
        @{ Name='filter'; X=52; Y=207; Clickable=$true },
        @{ Name='shop'; X=140; Y=280; Clickable=$true },
        @{ Name='ordinary-return'; X=700; Y=240; Clickable=$false },
        @{ Name='inventory-help'; X=1299; Y=670; Clickable=$true },
        @{ Name='empty-bag'; X=1133; Y=127; Clickable=$false },
        @{ Name='scrollbar'; X=282; Y=269; Clickable=$true },
        @{ Name='occupied-bag'; X=1133; Y=127; Clickable=$true; Action='buy' },
        @{ Name='dropdown-option'; X=52; Y=244; Clickable=$true; Action='open-filter' },
        @{ Name='dropdown-backdrop'; X=700; Y=240; Clickable=$false }
    )
    $samples = @()
    foreach ($target in $targets) {
        if ([SwtorMeasureWindow]::GetForegroundWindow() -ne $window) {
            throw 'Own window lost foreground; input stopped.'
        }
        if ($target.ContainsKey('Action')) {
            if ($target.Action -eq 'buy') {
                Invoke-PointerClick $window 140 280 -Right
                $snapshot = Read-Inspection $process $directory
                if ($snapshot.bag_catalog_ids[0] -lt 0) { throw 'Purchase did not populate bag0.' }
            } elseif ($target.Action -eq 'open-filter') { Invoke-PointerClick $window 52 207 }
        }
        [SwtorMeasureWindow]::Move($window, $target.X, $target.Y)
        Start-Sleep -Milliseconds 350
        $screenPoint = New-Object 'SwtorMeasureWindow+Point'
        $screenPoint.x = [int][Math]::Round($target.X * $client.right / 1500)
        $screenPoint.y = [int][Math]::Round($target.Y * $client.bottom / 745)
        $null = [SwtorMeasureWindow]::ClientToScreen($window, [ref]$screenPoint)
        $ownedPoint = New-Object 'SwtorVisualProbe+Point'
        $ownedPoint.X = $screenPoint.x; $ownedPoint.Y = $screenPoint.y
        if ([SwtorVisualProbe]::WindowFromPoint($ownedPoint) -ne $window) {
            throw 'Pointer target is outside our unobscured client; input stopped.'
        }
        $asset = if ($target.Clickable) { 'pointer.png' } else { 'cursor.png' }
        $expectedPath = Join-Path $PSScriptRoot "../assets/$asset"
        $expectedSize = [int][Math]::Round(32 * $ScaleFactor)
        $failureImage = "$imageBase-$($target.Name)-failed-cursor.png"
        $cursor = [SwtorVisualProbe]::Cursor($expectedPath, $expectedSize, $failureImage)
        $logicalX = if ($target.Clickable) { 13 } else { 8 }
        $logicalY = if ($target.Clickable) { 1 } else { 3 }
        $expectedX = [int][Math]::Floor($logicalX * $ScaleFactor)
        $expectedY = [int][Math]::Floor($logicalY * $ScaleFactor)
        $samples += [pscustomobject]@{
            Name = $target.Name
            Cursor = $cursor
            Passed = $cursor.MatchesSource -and $cursor.Visible -and
                $cursor.HotspotX -eq $expectedX -and $cursor.HotspotY -eq $expectedY
        }
        if ($target.Name -in @('ordinary', 'filter', 'shop', 'inventory-help', 'empty-bag', 'occupied-bag')) {
            Save-SmokeScreenshot $process ('-' + $target.Name)
        }
    }
    $overview = "$imageBase-ordinary.png"
    $filterImage = "$imageBase-filter.png"
    $shopImage = "$imageBase-shop.png"
    $helpImage = "$imageBase-inventory-help.png"
    $afterHelp = "$imageBase-empty-bag.png"
    $lowerBag = [Drawing.Rectangle]::new(1120, 480, 356, 128)
    $shopCurrency = [SwtorVisualProbe]::Currency($overview, [Drawing.Rectangle]::new(61, 282, 207, 33))
    $balanceCurrency = [SwtorVisualProbe]::Currency($overview, [Drawing.Rectangle]::new(1110, 627, 378, 30))
    $tooltipCurrency = $null
    try {
        # Exclude the green helmet artwork at the top of the tooltip. Below
        # that icon, the price row is the only green content. Old binaries
        # lacked that row, which ReportOnly records as a failing check.
        $tooltipCurrency = [SwtorVisualProbe]::Currency($shopImage, [Drawing.Rectangle]::new(303, 302, 312, 433))
    } catch { if (-not $ReportOnly) { throw } }
    $nameInk = [SwtorVisualProbe]::Ink($overview, [Drawing.Rectangle]::new(61, 255, 207, 32), $true)
    $textReadability = Measure-TextReadability $overview
    $purchaseNotice = [SwtorVisualProbe]::Text("$imageBase-occupied-bag.png", [Drawing.Rectangle]::new(335, 697, 720, 25), $true)
    $filterHover = [SwtorVisualProbe]::Difference($overview, $filterImage, [Drawing.Rectangle]::new(15, 192, 74, 31))
    $shopHover = [SwtorVisualProbe]::Difference($overview, $shopImage, [Drawing.Rectangle]::new(15, 254, 260, 64))
    $checks = [ordered]@{
        executable_versions_match = -not [string]::IsNullOrWhiteSpace($versionInfo.ProductVersion) -and
            $versionInfo.FileVersion -ceq $versionInfo.ProductVersion
        window_title_shows_version = $windowTitle -ceq "SWTOR Gear Calculator $($versionInfo.ProductVersion)"
        purchase_notice_visible_letter_height = $purchaseNotice.FirstLineHeight + 0.5 / $ScaleFactor -ge 13
        cursor_samples = @($samples | Where-Object { -not $_.Passed }).Count -eq 0
        ordinary_restored = $samples[0].Cursor.BitmapSha256 -eq $samples[3].Cursor.BitmapSha256
        cursor_bitmaps_distinct = $samples[0].Cursor.BitmapSha256 -ne $samples[1].Cursor.BitmapSha256
        filter_and_shop_hover_visible = $filterHover -gt 1 -and $shopHover -gt 1
        inventory_help_appears_above_balance = [SwtorVisualProbe]::Difference($overview, $helpImage, $lowerBag) -gt 1
        inventory_help_closes_on_leave = [SwtorVisualProbe]::Difference($overview, $afterHelp, $lowerBag) -eq 0
        inventory_help_leaves_controls_visible =
            [SwtorVisualProbe]::Difference($overview, $helpImage, [Drawing.Rectangle]::new(1110, 629, 378, 26)) -eq 0 -and
            [SwtorVisualProbe]::Difference($overview, $helpImage, [Drawing.Rectangle]::new(1145, 689, 304, 32)) -eq 0
        currency_centers_within_one_physical_pixel =
            [Math]::Abs($shopCurrency.CenterDeltaPixels) -le 1 -and
            [Math]::Abs($balanceCurrency.CenterDeltaPixels) -le 1
        tooltip_currency_present_and_aligned = $null -ne $tooltipCurrency -and
            [Math]::Abs($tooltipCurrency.CenterDeltaPixels) -le 1
    }
    foreach ($entry in $textReadability.checks.GetEnumerator()) { $checks[$entry.Key] = $entry.Value }
    $passed = @($checks.Values | Where-Object { -not $_ }).Count -eq 0
    $result = [ordered]@{
        passed = $passed; checks = $checks
        executable = $Executable; executable_sha256 = $ExecutableSha256
        window_title = $windowTitle; file_version = $versionInfo.FileVersion; product_version = $versionInfo.ProductVersion
        measured_at_utc = [DateTime]::UtcNow.ToString('o')
        scale_factor = $ScaleFactor; client_size = @($client.right, $client.bottom)
        cursor_samples = $samples
        currency = @{ shop=$shopCurrency; balance=$balanceCurrency; tooltip=$tooltipCurrency }
        first_gold_item_name_ink = $nameInk
        purchase_notice = $purchaseNotice
        text_readability = $textReadability
        hover_region_mean_rgb_change = @{ filter=$filterHover; shop=$shopHover }
        screenshots = @{ overview=$overview; shop_tooltip=$shopImage; inventory_help=$helpImage }
    }
    [IO.File]::WriteAllText($outputFullPath, (ConvertTo-Json -Depth 7 $result))
    if ($passed) { Remove-Item -LiteralPath $filterImage,$afterHelp }
    [pscustomobject]@{ passed=$passed; checks=$checks; result_path=$outputFullPath } | ConvertTo-Json -Depth 3
    if (-not $passed -and -not $ReportOnly) { throw 'Windows visual regression failed; inspect saved JSON and images.' }
} finally {
    Stop-LaunchedTree $process
    $resolved = [IO.Path]::GetFullPath($directory)
    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
    if (-not $resolved.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -or
        -not ([IO.Path]::GetFileName($resolved)).StartsWith('swtor-native-measure-')) {
        throw 'Refusing cleanup outside own measurement directory.'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
    if ($null -ne $process) { $process.Dispose() }
}
