# Package Windows x86_64 release archive for Santhra (desktop + CLI + translate sidecar).
# Usage: pwsh -File scripts/package-windows.ps1
$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$CargoToml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not parse workspace version from Cargo.toml"
}
$Version = $Matches[1]

$env:RUSTFLAGS = (($env:RUSTFLAGS, "-C target-feature=+crt-static", "--remap-path-prefix=$Root=.") | Where-Object { $_ }) -join " "

Write-Host "Building Santhra v$Version (Windows x86_64, release, --locked)..."
cargo build --locked --release --manifest-path (Join-Path $Root "Cargo.toml") `
    -p santhra-desktop -p santhra-cli -p santhra-translate
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

$StageName = "santhra-$Version-windows-x86_64"
$Dist = Join-Path $Root "target\dist"
$Stage = Join-Path $Dist $StageName
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

$Bins = @("santhra-desktop.exe", "santhra-cli.exe", "santhra-translate.exe")
foreach ($bin in $Bins) {
    Copy-Item (Join-Path $Root "target\release\$bin") (Join-Path $Stage $bin)
}
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $Stage "LICENSE")
Copy-Item (Join-Path $Root "THIRD_PARTY_LICENSES.md") (Join-Path $Stage "THIRD_PARTY_LICENSES.md")

@"
Santhra v$Version for Windows (x86_64)
======================================

- Double-click santhra-desktop.exe to launch the desktop app.
- Keep santhra-translate.exe in the same folder as santhra-desktop.exe if you
  enable experimental local translation.
- CLI usage: run santhra-cli.exe --help from PowerShell or Terminal.
- Data & models directory: %LOCALAPPDATA%\Santhra
- Configuration file:      %APPDATA%\Santhra\config.toml
"@ | Set-Content -Encoding UTF8 (Join-Path $Stage "README-WINDOWS.txt")

$Commit = (git -C $Root rev-parse HEAD 2>$null)
if (-not $Commit) { $Commit = "unknown" }
$RustcVer = (rustc --version)
$CargoVer = (cargo --version)

$BuildInfo = @(
    "commit=$Commit"
    "version=$Version platform=windows-x86_64"
    "rustc=$RustcVer"
    "cargo=$CargoVer"
)
foreach ($bin in $Bins) {
    $hash = (Get-FileHash (Join-Path $Stage $bin) -Algorithm SHA256).Hash.ToLower()
    $BuildInfo += "$hash  $bin"
}
$BuildInfo | Set-Content -Encoding UTF8 (Join-Path $Stage "build-info.txt")

$ZipPath = Join-Path $Dist "$StageName.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path $Stage -DestinationPath $ZipPath -CompressionLevel Optimal

$ZipHash = (Get-FileHash $ZipPath -Algorithm SHA256).Hash.ToLower()
"$ZipHash  $StageName.zip" | Set-Content -Encoding ASCII "$ZipPath.sha256"
Copy-Item (Join-Path $Stage "build-info.txt") (Join-Path $Dist "$StageName-build-info.txt")

Write-Host "Built $ZipPath"
Write-Host "$ZipHash  $StageName.zip"
