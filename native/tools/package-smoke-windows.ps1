# Verify a distribution ZIP and exercise the extracted app on isolated profiles.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Archive)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not (Test-Path -LiteralPath $Archive -PathType Leaf)) { throw "Distribution archive missing: $Archive" }
$archivePath = (Resolve-Path -LiteralPath $Archive).ProviderPath
Add-Type -AssemblyName System.IO.Compression.FileSystem

$expected = @('swtor-calculator.exe', 'README.txt')
$unpacked = Join-Path ([IO.Path]::GetTempPath()) ('swtor-package-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($unpacked)
try {
    $zip = [IO.Compression.ZipFile]::OpenRead($archivePath)
    try {
        $names = @($zip.Entries | ForEach-Object { $_.FullName })
        if ($names.Count -ne $expected.Count -or (Compare-Object $expected $names -CaseSensitive)) {
            throw 'The ZIP must contain only the executable and README.txt at its root.'
        }
        foreach ($entry in $zip.Entries) {
            if ($entry.Length -eq 0) { throw "Empty package file: $($entry.Name)" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $unpacked $entry.FullName))
        }
    } finally { $zip.Dispose() }

    $exe = Join-Path $unpacked 'swtor-calculator.exe'
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion
    if (-not $version -or [IO.Path]::GetFileName($archivePath) -cne "swtor-calculator-$version-windows-x64.zip") {
        throw 'The archive name must match the product version of the executable.'
    }
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($exe))
    try {
        $reader.BaseStream.Position = 0x3C
        $reader.BaseStream.Position = $reader.ReadInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw 'Expected a Windows x64 executable.'
        }
    } finally { $reader.Dispose() }

    Add-Type -Namespace SwtorPackage -Name IconResources -MemberDefinition @'
        [DllImport("kernel32", CharSet = CharSet.Unicode)] static extern IntPtr LoadLibraryEx(string path, IntPtr file, uint flags);
        [DllImport("kernel32", CharSet = CharSet.Unicode)] static extern IntPtr FindResource(IntPtr module, IntPtr id, IntPtr type);
        [DllImport("kernel32")] static extern uint SizeofResource(IntPtr module, IntPtr resource);
        [DllImport("kernel32")] static extern IntPtr LoadResource(IntPtr module, IntPtr resource);
        [DllImport("kernel32")] static extern IntPtr LockResource(IntPtr data);
        [DllImport("kernel32")] static extern bool FreeLibrary(IntPtr module);

        public static int[] Sizes(string path) {
            IntPtr module = LoadLibraryEx(path, IntPtr.Zero, 2);
            if (module == IntPtr.Zero) throw new Exception("Cannot read EXE resources");
            try {
                IntPtr group = FindResource(module, (IntPtr)1, (IntPtr)14);
                if (group == IntPtr.Zero) return new int[0];
                uint length = SizeofResource(module, group);
                IntPtr directory = LockResource(LoadResource(module, group));
                if (directory == IntPtr.Zero || length < 6) throw new Exception("Invalid icon group");
                int count = (ushort)Marshal.ReadInt16(directory, 4);
                if (6 + 14 * count > length) throw new Exception("Incomplete icon group");
                int[] sizes = new int[count];
                for (int i = 0; i < sizes.Length; i++) {
                    int offset = 6 + 14 * i;
                    byte width = Marshal.ReadByte(directory, offset);
                    if (width == Marshal.ReadByte(directory, offset + 1) && Marshal.ReadInt16(directory, offset + 6) == 32)
                        sizes[i] = width == 0 ? 256 : width;
                }
                return sizes;
            } finally { FreeLibrary(module); }
        }
'@
    $iconSizes = [SwtorPackage.IconResources]::Sizes($exe)
    foreach ($size in @(16, 20, 24, 32, 40, 48, 64, 128, 256)) {
        if ($iconSizes -notcontains $size) { throw "Packaged EXE lacks its ${size}px application icon." }
    }

    $reportDir = Join-Path $PSScriptRoot '../target/package-smoke'
    [void][IO.Directory]::CreateDirectory($reportDir)
    foreach ($suite in @('builds', 'alfe')) {
        $report = Join-Path $reportDir "$suite.json"
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "$suite-smoke-windows.ps1") -Executable $exe -OutputPath $report
        if ($LASTEXITCODE -ne 0) { throw "$suite failed against the packaged executable." }
    }
    "Verified Windows x64 package $version. Reports: $reportDir"
} finally {
    foreach ($name in $expected) {
        [IO.File]::Delete((Join-Path $unpacked $name))
    }
    [IO.Directory]::Delete($unpacked)
}
