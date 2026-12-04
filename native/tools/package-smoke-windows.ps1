# Verify a distribution ZIP and exercise the extracted app on isolated profiles.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Archive)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not (Test-Path -LiteralPath $Archive -PathType Leaf)) { throw "Distribution archive missing: $Archive" }
$archivePath = (Resolve-Path -LiteralPath $Archive).ProviderPath
Add-Type -AssemblyName System.IO.Compression.FileSystem

$expected = @('swtor-calculator.exe', 'env.example', 'README.txt')
$unpacked = Join-Path ([IO.Path]::GetTempPath()) ('swtor-package-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($unpacked)
try {
    $zip = [IO.Compression.ZipFile]::OpenRead($archivePath)
    try {
        $names = @($zip.Entries | ForEach-Object { $_.FullName })
        if ($names.Count -ne $expected.Count -or (Compare-Object $expected $names -CaseSensitive)) {
            throw 'The ZIP must contain only the executable, env.example and README.txt at its root.'
        }
        foreach ($entry in $zip.Entries) {
            if ($entry.Length -eq 0) { throw "Empty package file: $($entry.Name)" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $unpacked $entry.FullName))
        }
    } finally { $zip.Dispose() }

    $template = Get-Content -LiteralPath (Join-Path $unpacked 'env.example') -Encoding UTF8
    $settings = @($template | Where-Object { $_.Trim() -and -not $_.TrimStart().StartsWith('#') })
    if ($settings.Count -ne 1 -or $settings[0] -cne 'AI_API_KEY=') { throw 'Expected an empty API key template.' }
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
