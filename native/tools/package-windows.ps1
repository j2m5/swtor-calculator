# Build the Windows x64 distribution from the locked workspace.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).ProviderPath
$manifest = Join-Path $repo 'native/Cargo.toml'
$config = Join-Path $repo 'native/packaging/windows-x64.toml'
$target = 'x86_64-pc-windows-msvc'
$localToolchain = -not (Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue)
$tempArchive = $null

try {
    if ($localToolchain) {
        $previousPath = $env:PATH
        $previousCargo = $env:CARGO_HOME
        $previousRustup = $env:RUSTUP_HOME
        $localRoot = Join-Path $repo '.local-rust'
        $bin = Join-Path $localRoot "rustup/toolchains/stable-$target/bin"
        if (-not (Test-Path -LiteralPath (Join-Path $bin 'cargo.exe') -PathType Leaf)) {
            throw 'Rust stable with the x64 MSVC target is required to build the package.'
        }
        $env:CARGO_HOME = Join-Path $localRoot 'cargo'
        $env:RUSTUP_HOME = Join-Path $localRoot 'rustup'
        $env:PATH = $bin + [IO.Path]::PathSeparator + $previousPath
    }

    $metadataJson = cargo metadata --format-version 1 --no-deps --locked --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { throw 'Cargo could not read the locked workspace.' }
    $metadata = $metadataJson | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'swtor-calculator').version
    cargo build --config $config --locked --release --target $target --bin swtor-calculator --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { throw 'Windows x64 release build failed.' }
    $exe = Join-Path $metadata.target_directory "$target/release/swtor-calculator.exe"
    if ([Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion -cne $version) {
        throw 'The Windows executable does not have the workspace version.'
    }
    $template = Join-Path $repo 'env.example'
    $settings = @(Get-Content -LiteralPath $template -Encoding UTF8 | Where-Object { $_.Trim() -and -not $_.TrimStart().StartsWith('#') })
    if ($settings.Count -ne 1 -or $settings[0] -cne 'AI_API_KEY=') { throw 'A blank env.example is required for distribution.' }
    $files = [ordered]@{
        'swtor-calculator.exe' = $exe
        'env.example' = $template
        'README.txt' = Join-Path $repo 'native/packaging/README-windows.txt'
    }

    $dist = Join-Path $repo 'dist'
    [void][IO.Directory]::CreateDirectory($dist)
    $archive = Join-Path $dist "swtor-calculator-$version-windows-x64.zip"
    $tempArchive = Join-Path $dist ([guid]::NewGuid().ToString('N') + '.tmp')
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::Open($tempArchive, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($file in $files.GetEnumerator()) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file.Value, $file.Key)
        }
    } finally { $zip.Dispose() }
    try {
        [IO.File]::Move($tempArchive, $archive)
    } catch [IO.IOException] {
        if (-not [IO.File]::Exists($archive)) { throw }
        [IO.File]::Replace($tempArchive, $archive, [System.Management.Automation.Language.NullString]::Value)
    }
    $archive
} finally {
    if ($tempArchive) { [IO.File]::Delete($tempArchive) }
    if ($localToolchain) {
        $env:PATH = $previousPath
        $env:CARGO_HOME = $previousCargo
        $env:RUSTUP_HOME = $previousRustup
    }
}
