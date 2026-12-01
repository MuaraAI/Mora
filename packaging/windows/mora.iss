; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 MuaraAI

#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif

#ifndef MoraExePath
  #define MoraExePath "..\..\target\release\mora.exe"
#endif

#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
AppId={{D2F4A73E-6B9C-4E12-A31B-8C71E5F091A4}
AppName=Mora Programming Language
AppVersion={#MyAppVersion}
AppVerName=Mora {#MyAppVersion}
AppPublisher=MuaraAI
AppPublisherURL=https://github.com/MuaraAI/Mora
AppSupportURL=https://github.com/MuaraAI/Mora/issues
AppUpdatesURL=https://github.com/MuaraAI/Mora/releases
DefaultDirName={autopf}\Mora
DefaultGroupName=Mora
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesEnvironment=yes
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
OutputDir={#OutputDir}
OutputBaseFilename=mora-{#MyAppVersion}-setup-x86_64

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "addtopath"; Description: "Add Mora to your User PATH (recommended)"; Flags: checkedonce

[Files]
Source: "{#MoraExePath}"; DestDir: "{app}\bin"; DestName: "mora.exe"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\NOTICE"; DestDir: "{app}"; Flags: ignoreversion

[Code]
const
  EnvKey = 'Environment';

procedure AddToUserPath(const BinDir: string);
var
  CurrentPath: string;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', CurrentPath) then
    CurrentPath := '';

  if Pos(';' + LowerCase(BinDir) + ';', ';' + LowerCase(CurrentPath) + ';') = 0 then
  begin
    if (CurrentPath <> '') and (CurrentPath[Length(CurrentPath)] <> ';') then
      CurrentPath := CurrentPath + ';';
    CurrentPath := CurrentPath + BinDir;
    RegWriteExpandStringValue(HKCU, EnvKey, 'Path', CurrentPath);
  end;
end;

procedure RemoveFromUserPath(const BinDir: string);
var
  CurrentPath, Padded, Target, NewPath: string;
  Idx: Integer;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', CurrentPath) then
    Exit;

  Padded := ';' + CurrentPath + ';';
  Target := ';' + BinDir + ';';
  Idx := Pos(LowerCase(Target), LowerCase(Padded));
  if Idx = 0 then
    Exit;

  Delete(Padded, Idx, Length(Target) - 1);
  NewPath := Copy(Padded, 2, Length(Padded) - 2);
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', NewPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddToUserPath(ExpandConstant('{app}\bin'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromUserPath(ExpandConstant('{app}\bin'));
end;
