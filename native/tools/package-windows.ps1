# Build the Windows x64 distribution from the locked workspace.
[CmdletBinding()]
param(
    [string]$SigningKey = $env:SWTOR_UPDATE_SIGNING_KEY_FILE,
    [string]$PublicKey = $env:SWTOR_UPDATE_PUBLIC_KEY_FILE
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).ProviderPath
$manifest = Join-Path $repo 'native/Cargo.toml'
$config = Join-Path $repo 'native/packaging/windows-x64.toml'
$target = 'x86_64-pc-windows-msvc'
$localToolchain = -not (Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue)
$tempArchive = $null
$previousPublicKey = $env:SWTOR_UPDATE_PUBLIC_KEY_FILE
$previousPath = $env:PATH
$previousCargo = $env:CARGO_HOME
$previousRustup = $env:RUSTUP_HOME

try {
    if ([string]::IsNullOrWhiteSpace($SigningKey) -or [string]::IsNullOrWhiteSpace($PublicKey)) {
        throw 'Signed distribution requires -SigningKey and -PublicKey (or SWTOR_UPDATE_SIGNING_KEY_FILE and SWTOR_UPDATE_PUBLIC_KEY_FILE).'
    }
    if (-not (Test-Path -LiteralPath $SigningKey -PathType Leaf)) { throw 'The signing key file does not exist.' }
    if (-not (Test-Path -LiteralPath $PublicKey -PathType Leaf)) { throw 'The public key file does not exist.' }
    $SigningKey = (Resolve-Path -LiteralPath $SigningKey).ProviderPath
    $PublicKey = (Resolve-Path -LiteralPath $PublicKey).ProviderPath
    if ((Get-Item -LiteralPath $SigningKey).Length -ne 64) { throw 'The signing key must be a raw 64-byte zipsign Ed25519 keypair.' }
    if ((Get-Item -LiteralPath $PublicKey).Length -ne 32) { throw 'The public key must be a raw 32-byte Ed25519 public key.' }

    $zipsignCommand = Get-Command zipsign -CommandType Application -ErrorAction SilentlyContinue
    $zipsign = if ($zipsignCommand) { $zipsignCommand.Source } else { Join-Path $repo '.local-rust/bin/zipsign.exe' }
    if (-not (Test-Path -LiteralPath $zipsign -PathType Leaf)) {
        # A linked worktree shares the original checkout's ignored maintainer tools.
        if (Get-Command git -CommandType Application -ErrorAction SilentlyContinue) {
            $commonGitDir = git -C $repo rev-parse --path-format=absolute --git-common-dir
            if ($LASTEXITCODE -eq 0) { $zipsign = Join-Path (Split-Path -Parent $commonGitDir) '.local-rust/bin/zipsign.exe' }
        }
    }
    if (-not (Test-Path -LiteralPath $zipsign -PathType Leaf)) {
        throw 'zipsign is required on PATH or in the original checkout''s .local-rust/bin. Install: cargo install zipsign --version 0.2.1 --locked --root .local-rust'
    }
    # build.rs embeds exactly the verifier key used below; restore the caller's value even on failure.
    $env:SWTOR_UPDATE_PUBLIC_KEY_FILE = $PublicKey
    if ($localToolchain) {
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
    $context = "swtor-calculator/windows-x64/$version"
    & $zipsign sign zip --context $context $tempArchive $SigningKey
    if ($LASTEXITCODE -ne 0) { throw 'ZIP signing failed; the published archive was not changed.' }
    & $zipsign verify zip --quiet --context $context $tempArchive $PublicKey
    if ($LASTEXITCODE -ne 0) { throw 'ZIP signature verification failed (check the signing/public key pair); the published archive was not changed.' }
    try {
        [IO.File]::Move($tempArchive, $archive)
    } catch [IO.IOException] {
        if (-not [IO.File]::Exists($archive)) { throw }
        [IO.File]::Replace($tempArchive, $archive, [System.Management.Automation.Language.NullString]::Value)
    }
    $archive
} finally {
    $env:SWTOR_UPDATE_PUBLIC_KEY_FILE = $previousPublicKey
    if ($tempArchive) { [IO.File]::Delete($tempArchive) }
    if ($localToolchain) {
        $env:PATH = $previousPath
        $env:CARGO_HOME = $previousCargo
        $env:RUSTUP_HOME = $previousRustup
    }
}
