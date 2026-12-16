# Automated Windows installer smoke test (silent install -> verify ARP/PATH/binaries -> silent uninstall).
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
$ArpKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{8C9B5D64-3E2A-4D7E-A7C4-7D8E5F9A2B1C}_is1"
$InstallLog = Join-Path $env:TEMP "santhra-install-smoke.log"
$UninstallLog = Join-Path $env:TEMP "santhra-uninstall-smoke.log"

$EnvKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
$OriginalPath = $null
$OriginalPathKind = [Microsoft.Win32.RegistryValueKind]::ExpandString
if ($EnvKey) {
    $OriginalPath = $EnvKey.GetValue("Path", $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    if ($null -ne $OriginalPath) {
        $OriginalPathKind = $EnvKey.GetValueKind("Path")
    }
    $EnvKey.Close()
}

try {
    Write-Host "1. Installing silently into $InstallDir (with addtopath)..."
    $InstallProc = Start-Process -FilePath $InstallerPath -ArgumentList @(
        "/VERYSILENT",
        "/NORESTART",
        "/CURRENTUSER",
        "/DIR=`"$InstallDir`"",
        "/TASKS=`"addtopath`"",
        "/LOG=`"$InstallLog`""
    ) -Wait -PassThru
    if ($InstallProc.ExitCode -ne 0) {
        if (Test-Path $InstallLog) { Get-Content $InstallLog | Select-Object -Last 40 }
        throw "Installer exited with code $($InstallProc.ExitCode)"
    }

    Write-Host "2. Verifying installed files, PE metadata, ARP entry, PATH, and Start Menu shortcut..."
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
        if ($info.CompanyName -ne "sankity") {
            throw "Unexpected CompanyName for ${bin}: '$($info.CompanyName)'"
        }
        if (-not $info.FileVersion -or -not $info.FileVersion.StartsWith($BaseVersion)) {
            throw "Unexpected FileVersion for ${bin}: '$($info.FileVersion)'"
        }
        Write-Host "  [ok] $bin (ProductName=$($info.ProductName), CompanyName=$($info.CompanyName), FileVersion=$($info.FileVersion))"
    }

    if (-not (Test-Path $ArpKey)) {
        throw "Missing Add/Remove Programs registry entry: $ArpKey"
    }
    $Arp = Get-ItemProperty $ArpKey
    if ($Arp.DisplayName -ne "Santhra" -or $Arp.Publisher -ne "sankity" -or $Arp.DisplayVersion -ne $Version) {
        throw "Unexpected ARP metadata: DisplayName=$($Arp.DisplayName), Publisher=$($Arp.Publisher), DisplayVersion=$($Arp.DisplayVersion)"
    }
    if (-not $Arp.UninstallString -or -not $Arp.QuietUninstallString) {
        throw "Missing UninstallString or QuietUninstallString in ARP entry"
    }
    Write-Host "  [ok] Add/Remove Programs entry ($($Arp.DisplayName) $($Arp.DisplayVersion) by $($Arp.Publisher))"

    $EnvCheck = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $false)
    $PathAfterInstall = $EnvCheck.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $PathKindAfterInstall = $EnvCheck.GetValueKind("Path")
    $EnvCheck.Close()
    if ($PathKindAfterInstall -ne [Microsoft.Win32.RegistryValueKind]::ExpandString) {
        throw "Expected HKCU\Environment\Path to remain ExpandString, got $PathKindAfterInstall"
    }
    if (($PathAfterInstall -split ';') -notcontains $InstallDir) {
        throw "Install dir '$InstallDir' was not added to HKCU\Environment\Path"
    }
    Write-Host "  [ok] HKCU\Environment\Path updated (ExpandString)"

    if (-not (Test-Path $StartMenuLink)) {
        throw "Missing Start Menu shortcut: $StartMenuLink"
    }
    Write-Host "  [ok] Start Menu shortcut -> $StartMenuLink"

    Write-Host "3. Running installed santhra-cli.exe & santhra-translate.exe smoke checks..."
    & (Join-Path $InstallDir "santhra-cli.exe") --help | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "santhra-cli.exe --help failed ($LASTEXITCODE)" }
    & (Join-Path $InstallDir "santhra-cli.exe") models list | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "santhra-cli.exe models list failed ($LASTEXITCODE)" }
    Write-Host "  [ok] santhra-cli.exe executed cleanly"

    $PrevPref = $ErrorActionPreference
    try {
        $ErrorActionPreference = "Continue"
        $TranslateOut = (& (Join-Path $InstallDir "santhra-translate.exe") 2>&1 | Out-String)
    } finally {
        $ErrorActionPreference = $PrevPref
    }
    if ($TranslateOut -notlike "*missing --model-dir*") {
        throw "Unexpected santhra-translate.exe smoke output: $TranslateOut"
    }
    # Expected non-zero exit from missing CLI args; reset so pwsh/Actions step exits 0.
    $global:LASTEXITCODE = 0
    Write-Host "  [ok] santhra-translate.exe started cleanly"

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

    Write-Host "5. Verifying clean removal (files, shortcut, ARP entry, PATH)..."
    foreach ($rel in @("santhra-desktop.exe", "santhra-cli.exe", "santhra-translate.exe")) {
        $full = Join-Path $InstallDir $rel
        if (Test-Path $full) {
            throw "File still present after uninstall: $full"
        }
    }
    if (Test-Path $StartMenuLink) {
        throw "Start Menu shortcut still present after uninstall: $StartMenuLink"
    }
    if (Test-Path $ArpKey) {
        throw "Add/Remove Programs entry still present after uninstall: $ArpKey"
    }
    $EnvCheck = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $false)
    $PathAfterUninstall = $EnvCheck.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $EnvCheck.Close()
    if (($PathAfterUninstall -split ';') -contains $InstallDir) {
        throw "Install dir '$InstallDir' was not removed from HKCU\Environment\Path on uninstall"
    }
    Write-Host "Windows installer smoke test passed!"
}
finally {
    # Restore HKCU\Environment\Path if an error interrupted before clean uninstall.
    $EnvRestore = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
    if ($EnvRestore) {
        $CurPath = $EnvRestore.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if (($CurPath -split ';') -contains $InstallDir) {
            if ($null -eq $OriginalPath) {
                $EnvRestore.DeleteValue("Path", $false)
            } else {
                $EnvRestore.SetValue("Path", $OriginalPath, $OriginalPathKind)
            }
        }
        $EnvRestore.Close()
    }
    if (Test-Path $InstallDir) {
        Remove-Item -Recurse -Force $InstallDir -ErrorAction SilentlyContinue
    }
    Remove-Item -Force $InstallLog, $UninstallLog -ErrorAction SilentlyContinue
}
