# Automated Windows installer smoke test (silent install -> verify -> silent uninstall).
# Usage: pwsh -File scripts/test-windows-installer.ps1 [-InstallerPath <path>]
param(
    [string]$InstallerPath = ""
)

$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$CargoToml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
    throw "Could not parse workspace version from Cargo.toml"
}
$Version = $Matches[1]
if ($Version -notmatch '^(\d+\.\d+\.\d+)') {
    throw "Unsupported version format: $Version"
}
$BaseVersion = $Matches[1]

if (-not $InstallerPath) {
    $InstallerPath = Join-Path $Root "target\dist\santhra-$Version-windows-x86_64-setup.exe"
}
if (-not (Test-Path $InstallerPath)) {
    throw "Installer not found: $InstallerPath"
}

$InstallDir = Join-Path $env:TEMP ("santhra-install-smoke-" + [System.Guid]::NewGuid().ToString("N"))
$StartMenuLink = Join-Path ([Environment]::GetFolderPath("Programs")) "Santhra.lnk"
$InstallLog = Join-Path $env:TEMP "santhra-install-smoke.log"
$UninstallLog = Join-Path $env:TEMP "santhra-uninstall-smoke.log"

try {
    Write-Host "1. Installing silently into $InstallDir..."
    $InstallProc = Start-Process -FilePath $InstallerPath -ArgumentList @(
        "/VERYSILENT",
        "/NORESTART",
        "/CURRENTUSER",
        "/DIR=`"$InstallDir`"",
        "/TASKS=`"`"",
        "/LOG=`"$InstallLog`""
    ) -Wait -PassThru
    if ($InstallProc.ExitCode -ne 0) {
        if (Test-Path $InstallLog) { Get-Content $InstallLog | Select-Object -Last 40 }
        throw "Installer exited with code $($InstallProc.ExitCode)"
    }

    Write-Host "2. Verifying installed files, PE metadata, and Start Menu shortcut..."
    $ExpectedFiles = @(
        "santhra-desktop.exe",
        "santhra-cli.exe",
        "santhra-translate.exe",
        "LICENSE",
        "THIRD_PARTY_LICENSES.md",
        "README-WINDOWS.txt",
        "unins000.exe"
    )
    foreach ($rel in $ExpectedFiles) {
        $full = Join-Path $InstallDir $rel
        if (-not (Test-Path $full)) {
            throw "Missing installed file: $full"
        }
    }

    foreach ($bin in @("santhra-desktop.exe", "santhra-cli.exe", "santhra-translate.exe")) {
        $info = (Get-Item (Join-Path $InstallDir $bin)).VersionInfo
        if ($info.ProductName -ne "Santhra") {
            throw "Unexpected ProductName for ${bin}: '$($info.ProductName)'"
        }
        if (-not $info.FileVersion -or -not $info.FileVersion.StartsWith($BaseVersion)) {
            throw "Unexpected FileVersion for ${bin}: '$($info.FileVersion)'"
        }
        Write-Host "  [ok] $bin (ProductName=$($info.ProductName), FileVersion=$($info.FileVersion))"
    }

    if (-not (Test-Path $StartMenuLink)) {
        throw "Missing Start Menu shortcut: $StartMenuLink"
    }
    Write-Host "  [ok] Start Menu shortcut -> $StartMenuLink"

    Write-Host "3. Running installed santhra-cli.exe smoke checks..."
    & (Join-Path $InstallDir "santhra-cli.exe") --help | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "santhra-cli.exe --help failed ($LASTEXITCODE)" }
    & (Join-Path $InstallDir "santhra-cli.exe") models list | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "santhra-cli.exe models list failed ($LASTEXITCODE)" }
    Write-Host "  [ok] santhra-cli.exe executed cleanly"

    Write-Host "4. Uninstalling silently..."
    $Uninstaller = Join-Path $InstallDir "unins000.exe"
    $UninstallProc = Start-Process -FilePath $Uninstaller -ArgumentList @(
        "/VERYSILENT",
        "/NORESTART",
        "/LOG=`"$UninstallLog`""
    ) -Wait -PassThru
    if ($UninstallProc.ExitCode -ne 0) {
        if (Test-Path $UninstallLog) { Get-Content $UninstallLog | Select-Object -Last 40 }
        throw "Uninstaller exited with code $($UninstallProc.ExitCode)"
    }

    # Inno Setup uninstaller spawns a child copy from %TEMP% to delete itself; wait briefly.
    $Deadline = (Get-Date).AddSeconds(15)
    while ((Test-Path (Join-Path $InstallDir "santhra-desktop.exe")) -and (Get-Date) -lt $Deadline) {
        Start-Sleep -Milliseconds 300
    }

    Write-Host "5. Verifying clean removal..."
    foreach ($rel in @("santhra-desktop.exe", "santhra-cli.exe", "santhra-translate.exe")) {
        $full = Join-Path $InstallDir $rel
        if (Test-Path $full) {
            throw "File still present after uninstall: $full"
        }
    }
    if (Test-Path $StartMenuLink) {
        throw "Start Menu shortcut still present after uninstall: $StartMenuLink"
    }
    Write-Host "Windows installer smoke test passed!"
}
finally {
    if (Test-Path $InstallDir) {
        Remove-Item -Recurse -Force $InstallDir -ErrorAction SilentlyContinue
    }
    Remove-Item -Force $InstallLog, $UninstallLog -ErrorAction SilentlyContinue
}
