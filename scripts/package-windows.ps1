# Package Windows x86_64 release artifacts for Santhra (portable ZIP + Inno Setup installer).
# Usage: pwsh -File scripts/package-windows.ps1 [-Profile release|debug] [-SkipBuild] [-SkipInstaller]
param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$CargoToml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not parse workspace version from Cargo.toml"
}
$Version = $Matches[1]

if ($Version -notmatch '^(\d+\.\d+\.\d+)') {
    throw "Unsupported version format for Windows VERSIONINFO: $Version"
}
$BaseVersion = $Matches[1]
$VersionNumeric = "$BaseVersion.0"

if (-not $SkipBuild) {
    $env:RUSTFLAGS = (($env:RUSTFLAGS, "-C target-feature=+crt-static", "--remap-path-prefix=$Root=.") | Where-Object { $_ }) -join " "
    $CargoArgs = @("build", "--locked", "--manifest-path", (Join-Path $Root "Cargo.toml"))
    if ($Profile -eq "release") {
        $CargoArgs += "--release"
    }
    $CargoArgs += @("-p", "santhra-desktop", "-p", "santhra-cli", "-p", "santhra-translate")

    Write-Host "Building Santhra v$Version (Windows x86_64, $Profile, --locked)..."
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }
}

$BinDir = Join-Path $Root "target\$Profile"
$StageName = "santhra-$Version-windows-x86_64"
$Dist = Join-Path $Root "target\dist"
$Stage = Join-Path $Dist $StageName
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

$Bins = @("santhra-desktop.exe", "santhra-cli.exe", "santhra-translate.exe")
foreach ($bin in $Bins) {
    $SrcBin = Join-Path $BinDir $bin
    if (-not (Test-Path $SrcBin)) {
        throw "Missing compiled binary: $SrcBin"
    }
    Copy-Item $SrcBin (Join-Path $Stage $bin)

    $Info = (Get-Item (Join-Path $Stage $bin)).VersionInfo
    if ($Info.ProductName -ne "Santhra") {
        throw "Expected PE ProductName 'Santhra' in $bin, got '$($Info.ProductName)'"
    }
    if (-not $Info.FileVersion -or -not $Info.FileVersion.StartsWith($BaseVersion)) {
        throw "Expected PE FileVersion starting with '$BaseVersion' in $bin, got '$($Info.FileVersion)'"
    }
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
- Audio permissions: WASAPI loopback captures system playback audio without
  requiring Windows Microphone permission or a virtual audio cable.
- Data & models directory: %LOCALAPPDATA%\Santhra
- Configuration file:      %APPDATA%\Santhra\config.toml
"@ | Set-Content -Encoding UTF8 (Join-Path $Stage "README-WINDOWS.txt")

$Commit = (git -C $Root rev-parse HEAD 2>$null)
if (-not $Commit) { $Commit = "unknown" }
$RustcVer = (rustc --version)
$CargoVer = (cargo --version)

$BuildInfo = @(
    "commit=$Commit"
    "version=$Version platform=windows-x86_64 profile=$Profile"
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

if (-not $SkipInstaller) {
    $Iscc = $null
    $Cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($Cmd) {
        $Iscc = $Cmd.Source
    } else {
        $Candidates = @(
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
            "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        )
        foreach ($cand in $Candidates) {
            if ($cand -and (Test-Path $cand)) {
                $Iscc = $cand
                break
            }
        }
    }
    if (-not $Iscc) {
        throw "Inno Setup compiler (ISCC.exe) not found. Install Inno Setup 6 or pass -SkipInstaller."
    }

    $SetupBase = "$StageName-setup"
    $SetupPath = Join-Path $Dist "$SetupBase.exe"
    if (Test-Path $SetupPath) { Remove-Item -Force $SetupPath }

    $IssFile = Join-Path $Root "packaging\windows\santhra.iss"
    $IconFile = Join-Path $Root "packaging\windows\santhra.ico"
    $LicenseFile = Join-Path $Root "LICENSE"

    Write-Host "Building Windows installer $SetupPath with $Iscc..."
    & $Iscc `
        "/DAppVersion=$Version" `
        "/DAppVersionNumeric=$VersionNumeric" `
        "/DStageDir=$Stage" `
        "/DOutputDir=$Dist" `
        "/DOutputBaseFilename=$SetupBase" `
        "/DIconFile=$IconFile" `
        "/DLicenseFile=$LicenseFile" `
        $IssFile
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }

    if (-not (Test-Path $SetupPath)) {
        throw "Expected installer not produced: $SetupPath"
    }
    $SetupHash = (Get-FileHash $SetupPath -Algorithm SHA256).Hash.ToLower()
    "$SetupHash  $SetupBase.exe" | Set-Content -Encoding ASCII "$SetupPath.sha256"

    Write-Host "Built $SetupPath"
    Write-Host "$SetupHash  $SetupBase.exe"
}
