# Build two signed local-only betas, then exercise the updater without a release or a push.
[CmdletBinding()]
param(
    [switch]$BuildOnly,
    [string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).ProviderPath
if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path $repo ('native/target/update-roundtrip-' + [guid]::NewGuid().ToString('N'))
}
$output = [IO.Path]::GetFullPath($OutputDirectory)
$nativeRoot = (Resolve-Path -LiteralPath (Join-Path $repo 'native')).ProviderPath + '\'
if ($output.StartsWith($nativeRoot, [StringComparison]::OrdinalIgnoreCase) -and
    -not $output.StartsWith((Join-Path $nativeRoot 'target\'), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Place test output outside the native source tree or under native/target.'
}
if (Test-Path -LiteralPath $output) { throw 'Choose a new, empty output directory for the disposable update test.' }
[void][IO.Directory]::CreateDirectory($output)
$source = Join-Path $output 'source'
$privateKey = Join-Path $output 'DISPOSABLE-TEST-ONLY.private'
$publicKey = Join-Path $output 'DISPOSABLE-TEST-ONLY.public'
$savedEnvironment = @{}
foreach ($name in @('PATH', 'CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR')) {
    $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    $localRoot = Join-Path $repo '.local-rust'
    if (-not (Test-Path -LiteralPath (Join-Path $localRoot 'bin/zipsign.exe'))) {
        $commonGitDir = git -C $repo rev-parse --path-format=absolute --git-common-dir
        if ($LASTEXITCODE -eq 0) { $localRoot = Join-Path (Split-Path -Parent $commonGitDir) '.local-rust' }
    }
    $env:PATH = (Join-Path $localRoot 'bin') + ';' + $env:PATH
    if (-not (Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue)) {
        $env:CARGO_HOME = Join-Path $localRoot 'cargo'
        $env:RUSTUP_HOME = Join-Path $localRoot 'rustup'
        $env:PATH = (Join-Path $env:RUSTUP_HOME 'toolchains/stable-x86_64-pc-windows-msvc/bin') + ';' + $env:PATH
    }
    # Reuse test dependencies without overwriting the regular release EXE with a fixture key.
    $env:CARGO_TARGET_DIR = Join-Path $repo 'native/target/update-test-build'
    if (-not (Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue)) { throw 'Rust stable is required.' }
    if (-not (Get-Command zipsign -CommandType Application -ErrorAction SilentlyContinue)) { throw 'Install zipsign 0.2.1 using cargo install zipsign --version 0.2.1 --locked --root .local-rust.' }

    [void][IO.Directory]::CreateDirectory((Join-Path $source 'native/tools'))
    foreach ($entry in @('Cargo.toml', 'Cargo.lock', 'build.rs', 'assets', 'core', 'data', 'packaging', 'src', 'ui')) {
        Copy-Item -LiteralPath (Join-Path $nativeRoot $entry) -Destination (Join-Path $source 'native') -Recurse
    }
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'package-windows.ps1') -Destination (Join-Path $source 'native/tools')
    Copy-Item -LiteralPath (Join-Path $repo 'env.example') -Destination (Join-Path $source 'env.example')
    $manifestPath = Join-Path $source 'native/Cargo.toml'
    $lockPath = Join-Path $source 'native/Cargo.lock'
    $manifestText = [IO.File]::ReadAllText($manifestPath)
    $versionPattern = '(?m)(^\[workspace\.package\]\r?\nversion = ")([^"]+)(")'
    $versionMatch = [regex]::Match($manifestText, $versionPattern)
    if (-not $versionMatch.Success) { throw 'Cannot find the workspace version.' }
    $fromVersion = $versionMatch.Groups[2].Value
    $betaMatch = [regex]::Match($fromVersion, '^(\d+\.\d+\.\d+)-beta\.(\d+)$')
    if (-not $betaMatch.Success) { throw 'This local prototype requires a numbered beta workspace version.' }
    $toVersion = $betaMatch.Groups[1].Value + '-beta.' + ([int]$betaMatch.Groups[2].Value + 1)

    & zipsign gen-key $privateKey $publicKey
    if ($LASTEXITCODE -ne 0) { throw 'Could not create disposable local test keys.' }
    $packageScript = Join-Path $source 'native/tools/package-windows.ps1'
    & $packageScript -SigningKey $privateKey -PublicKey $publicKey | Write-Host
    $fromArchive = Join-Path $source "dist/swtor-calculator-$fromVersion-windows-x64.zip"
    if (-not (Test-Path -LiteralPath $fromArchive)) { throw 'The first signed beta archive was not produced.' }

    $nextManifest = [regex]::Replace($manifestText, $versionPattern, { param($match) $match.Groups[1].Value + $toVersion + $match.Groups[3].Value })
    [IO.File]::WriteAllText($manifestPath, $nextManifest, [Text.UTF8Encoding]::new($false))
    $lockText = [IO.File]::ReadAllText($lockPath)
    $lockPattern = '(?m)(^name = "swtor-(?:calculator|core)"\r?\nversion = ")([^"]+)(")'
    if ([regex]::Matches($lockText, $lockPattern).Count -ne 2) { throw 'Cannot identify both local workspace packages in the copied lockfile.' }
    $nextLock = [regex]::Replace($lockText, $lockPattern, { param($match) $match.Groups[1].Value + $toVersion + $match.Groups[3].Value })
    [IO.File]::WriteAllText($lockPath, $nextLock, [Text.UTF8Encoding]::new($false))
    & $packageScript -SigningKey $privateKey -PublicKey $publicKey | Write-Host
    $toArchive = Join-Path $source "dist/swtor-calculator-$toVersion-windows-x64.zip"
    if (-not (Test-Path -LiteralPath $toArchive)) { throw 'The second signed beta archive was not produced.' }
    # The key intentionally expires after these two local packages. Neither artifact is a release.
    [IO.File]::Delete($privateKey)
    $report = [ordered]@{
        purpose = 'Disposable local updater test; never publish these archives.'
        from_version = $fromVersion
        to_version = $toVersion
        from_archive = $fromArchive
        to_archive = $toArchive
        public_key = $publicKey
        private_key_deleted = $true
    }
    $report | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'build-report.json') -Encoding UTF8
    Write-Host "From archive: $fromArchive"
    Write-Host "To archive: $toArchive"
    if (-not $BuildOnly) {
        & (Join-Path $PSScriptRoot 'update-smoke-windows.ps1') -FromArchive $fromArchive -ToArchive $toArchive
    }
} finally {
    [IO.File]::Delete($privateKey)
    foreach ($name in $savedEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedEnvironment[$name], 'Process')
    }
}
