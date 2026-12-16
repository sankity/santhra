# Package Windows x86_64 release artifacts for Santhra (portable ZIP + Inno Setup installer).
# Usage: pwsh -File scripts/package-windows.ps1 [-Profile release|debug] [-SkipBuild] [-SkipInstaller]
param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"

function Get-PeImportedDlls {
    param([string]$Path)
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -lt 0x40 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "Not a valid PE binary: $Path"
    }
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ([System.Text.Encoding]::ASCII.GetString($bytes, $peOffset, 4) -ne "PE`0`0") {
        throw "Invalid PE signature in $Path"
    }
    $coffOffset = $peOffset + 4
    $numSections = [BitConverter]::ToUInt16($bytes, $coffOffset + 2)
    $optSize = [BitConverter]::ToUInt16($bytes, $coffOffset + 16)
    $optOffset = $coffOffset + 20
    $magic = [BitConverter]::ToUInt16($bytes, $optOffset)
    if ($magic -ne 0x20B) {
        throw "Expected PE32+ (x86_64) binary for $Path, got magic 0x$($magic.ToString('X'))"
    }
    $importRva = [BitConverter]::ToUInt32($bytes, $optOffset + 120)
    if ($importRva -eq 0) {
        return @()
    }
    $secOffset = $optOffset + $optSize
    $sections = for ($i = 0; $i -lt $numSections; $i++) {
        $o = $secOffset + ($i * 40)
        [PSCustomObject]@{
            VA      = [BitConverter]::ToUInt32($bytes, $o + 12)
            VSize   = [BitConverter]::ToUInt32($bytes, $o + 8)
            RawSize = [BitConverter]::ToUInt32($bytes, $o + 16)
            RawPtr  = [BitConverter]::ToUInt32($bytes, $o + 20)
        }
    }
    $rvaToOff = {
        param([uint32]$rva)
        foreach ($s in $sections) {
            $span = [Math]::Max($s.VSize, $s.RawSize)
            if ($rva -ge $s.VA -and $rva -lt ($s.VA + $span)) {
                return [int]($s.RawPtr + ($rva - $s.VA))
            }
        }
        return -1
    }
    $descOff = & $rvaToOff $importRva
    if ($descOff -lt 0) { return @() }
    $dlls = New-Object System.Collections.Generic.List[string]
    while ($true) {
        $nameRva = [BitConverter]::ToUInt32($bytes, $descOff + 12)
        if ($nameRva -eq 0) { break }
        $nameOff = & $rvaToOff $nameRva
        if ($nameOff -ge 0) {
            $end = $nameOff
            while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
            $dlls.Add([System.Text.Encoding]::ASCII.GetString($bytes, $nameOff, $end - $nameOff))
        }
        $descOff += 20
    }
    return $dlls.ToArray()
}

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
    $DstBin = Join-Path $Stage $bin
    Copy-Item $SrcBin $DstBin

    $Info = (Get-Item $DstBin).VersionInfo
    if ($Info.ProductName -ne "Santhra") {
        throw "Expected PE ProductName 'Santhra' in $bin, got '$($Info.ProductName)'"
    }
    if ($Info.CompanyName -ne "sankity") {
        throw "Expected PE CompanyName 'sankity' in $bin, got '$($Info.CompanyName)'"
    }
    if ($Info.OriginalFilename -ne $bin) {
        throw "Expected PE OriginalFilename '$bin' in $bin, got '$($Info.OriginalFilename)'"
    }
    if (-not $Info.LegalCopyright) {
        throw "Missing PE LegalCopyright in $bin"
    }
    if (-not $Info.FileVersion -or -not $Info.FileVersion.StartsWith($BaseVersion)) {
        throw "Expected PE FileVersion starting with '$BaseVersion' in $bin, got '$($Info.FileVersion)'"
    }

    # Verify static MSVC CRT (/MT): no dynamic VCRUNTIME/MSVCP DLL imports.
    $Imports = Get-PeImportedDlls -Path $DstBin
    $BadCrt = $Imports | Where-Object { $_ -match '^(vcruntime|msvcp|concrt)\d+' }
    if ($BadCrt) {
        throw "Unexpected dynamic VC++ runtime imports in ${bin}: $($BadCrt -join ', ')"
    }

    # Verify embedded Win32 application manifest (UTF-8, long paths, asInvoker, Win10/11).
    $RawAscii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($DstBin))
    foreach ($token in @('level="asInvoker"', '8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a', '<longPathAware', '>UTF-8</activeCodePage>')) {
        if (-not $RawAscii.Contains($token)) {
            throw "Missing embedded Win32 manifest entry '$token' in $bin"
        }
    }
    if ($bin -eq "santhra-desktop.exe" -and -not $RawAscii.Contains('PerMonitorV2')) {
        throw "Missing PerMonitorV2 DPI awareness in $bin manifest"
    }
    Write-Host "  [ok] Audited $bin (PE VERSIONINFO, manifest, static CRT)"
}

Copy-Item (Join-Path $Root "LICENSE") (Join-Path $Stage "LICENSE")
Copy-Item (Join-Path $Root "THIRD_PARTY_LICENSES.md") (Join-Path $Stage "THIRD_PARTY_LICENSES.md")

@"
Santhra v$Version for Windows (x86_64)
======================================

- Requires Windows 10 (version 1903+) or Windows 11 (x64 / ARM64 via emulation).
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

Add-Type -AssemblyName System.IO.Compression.FileSystem
$Zip = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
try {
    $ZipEntries = $Zip.Entries | ForEach-Object { $_.FullName -replace '\\', '/' }
    foreach ($rel in @("santhra-desktop.exe", "santhra-cli.exe", "santhra-translate.exe", "LICENSE", "THIRD_PARTY_LICENSES.md", "README-WINDOWS.txt", "build-info.txt")) {
        if ($ZipEntries -notcontains "$StageName/$rel") {
            throw "Portable ZIP missing expected entry: $StageName/$rel"
        }
    }
} finally {
    $Zip.Dispose()
}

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
    $SetupInfo = (Get-Item $SetupPath).VersionInfo
    # Inno Setup pads stub VERSIONINFO strings with trailing spaces to fill SetupLdr's fixed buffer.
    $SetupProduct = "$($SetupInfo.ProductName)".Trim()
    $SetupCompany = "$($SetupInfo.CompanyName)".Trim()
    $SetupFileVer = "$($SetupInfo.FileVersion)".Trim()
    if ($SetupProduct -ne "Santhra" -or $SetupCompany -ne "sankity" -or -not $SetupFileVer.StartsWith($BaseVersion)) {
        throw "Unexpected installer PE metadata: ProductName='$SetupProduct', CompanyName='$SetupCompany', FileVersion='$SetupFileVer'"
    }

    $SetupHash = (Get-FileHash $SetupPath -Algorithm SHA256).Hash.ToLower()
    "$SetupHash  $SetupBase.exe" | Set-Content -Encoding ASCII "$SetupPath.sha256"

    Write-Host "Built $SetupPath"
    Write-Host "$SetupHash  $SetupBase.exe"
}
