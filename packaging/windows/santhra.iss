; Inno Setup 6 installer script for Santhra (Windows x86_64)
; Invoked by scripts/package-windows.ps1 with preprocessor defines:
;   AppVersion, AppVersionNumeric, StageDir, OutputDir, OutputBaseFilename, IconFile, LicenseFile

#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif
#ifndef AppVersionNumeric
  #define AppVersionNumeric "1.0.0.0"
#endif
#ifndef StageDir
  #define StageDir "..\..\target\dist\santhra-1.0.0-windows-x86_64"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\target\dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "santhra-1.0.0-windows-x86_64-setup"
#endif
#ifndef IconFile
  #define IconFile "santhra.ico"
#endif
#ifndef LicenseFile
  #define LicenseFile "..\..\LICENSE"
#endif

[Setup]
AppId={{8C9B5D64-3E2A-4D7E-A7C4-7D8E5F9A2B1C}
AppName=Santhra
AppVersion={#AppVersion}
AppVerName=Santhra {#AppVersion}
AppPublisher=sankity
AppPublisherURL=https://github.com/sankity/santhra
AppSupportURL=https://github.com/sankity/santhra/issues
AppUpdatesURL=https://github.com/sankity/santhra/releases
VersionInfoVersion={#AppVersionNumeric}
VersionInfoProductVersion={#AppVersionNumeric}
VersionInfoCompany=sankity
VersionInfoProductName=Santhra
VersionInfoDescription=Santhra Installer
VersionInfoCopyright=Copyright (c) 2026 sankity (GPL-3.0-or-later)
MinVersion=10.0.18362
DefaultDirName={autopf}\Santhra
DisableProgramGroupPage=yes
LicenseFile={#LicenseFile}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\santhra-desktop.exe
UninstallDisplayName=Santhra
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add Santhra CLI (santhra-cli) to PATH"; GroupDescription: "Command Line:"

[Files]
Source: "{#StageDir}\santhra-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\santhra-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\santhra-translate.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README-WINDOWS.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Santhra"; Filename: "{app}\santhra-desktop.exe"; AppUserModelID: "com.sankity.santhra"; Comment: "Offline live captions for system audio"
Name: "{autodesktop}\Santhra"; Filename: "{app}\santhra-desktop.exe"; AppUserModelID: "com.sankity.santhra"; Comment: "Offline live captions for system audio"; Tasks: desktopicon

[Registry]
; Clean up runtime autostart and notification registrations written by Santhra on uninstall.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "com.sankity.santhra"; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueName: "com.sankity.santhra"; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\com.sankity.santhra"; Flags: dontcreatekey uninsdeletekey

[Run]
Filename: "{app}\santhra-desktop.exe"; Description: "{cm:LaunchProgram,Santhra}"; Flags: nowait postinstall skipifsilent

[Code]
function EnvRootKey: Integer;
begin
  if IsAdminInstallMode then
    Result := HKLM
  else
    Result := HKCU;
end;

function EnvSubKey: String;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

function PathContainsDir(const PathValue, Dir: String): Boolean;
var
  NormalizedPath, NormalizedDir: String;
begin
  NormalizedPath := ';' + Uppercase(PathValue) + ';';
  NormalizedDir := ';' + Uppercase(RemoveBackslashUnlessRoot(Dir)) + ';';
  Result := (Pos(NormalizedDir, NormalizedPath) > 0) or
            (Pos(';' + Uppercase(AddBackslash(Dir)) + ';', NormalizedPath) > 0);
end;

procedure AddAppToPath(const Dir: String);
var
  CurrentPath, NewPath: String;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    CurrentPath := '';
  if PathContainsDir(CurrentPath, Dir) then
    Exit;
  if CurrentPath = '' then
    NewPath := Dir
  else if CurrentPath[Length(CurrentPath)] = ';' then
    NewPath := CurrentPath + Dir
  else
    NewPath := CurrentPath + ';' + Dir;
  RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', NewPath);
end;

procedure RemoveAppFromPath(const Dir: String);
var
  CurrentPath, Remaining, Entry, Target, NewPath: String;
  SepPos: Integer;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', CurrentPath) then
    Exit;
  Target := Uppercase(RemoveBackslashUnlessRoot(Dir));
  Remaining := CurrentPath;
  NewPath := '';
  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos > 0 then
    begin
      Entry := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end
    else
    begin
      Entry := Remaining;
      Remaining := '';
    end;
    if (Entry <> '') and (Uppercase(RemoveBackslashUnlessRoot(Entry)) <> Target) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Entry;
    end;
  end;
  if NewPath <> CurrentPath then
    RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddAppToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveAppFromPath(ExpandConstant('{app}'));
end;
