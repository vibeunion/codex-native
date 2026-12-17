; Codex Native Windows Installer Script (Inno Setup 6)
; Build locally on Windows with:
;   iscc /DAppVersion=0.4.6 /DSourceDir=..\dist\windows /DOutputDir=..\dist scripts\installer.iss

#ifndef AppVersion
  #define AppVersion "0.4.19"
#endif

#ifndef SourceDir
  #define SourceDir "..\dist\windows"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#ifndef OutputBaseFilename
  #define OutputBaseFilename "codex-native-windows-x64-setup"
#endif

; CNX-only builds pass /DNoCodexHarness=1 and omit codex-harness.zst.

#define AppName "Codex Native"
#define AppExeName "codex-native.exe"
#define AppPublisher "Codex Native Team"
#define AppURL "https://github.com/vibeunion/codex-native"

[Setup]
AppId={{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}
AppName={#AppName}
AppVerName={#AppName} {#AppVersion}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
DisableWelcomePage=no
DisableDirPage=no
DisableProgramGroupPage=yes
ShowLanguageDialog=auto
SetupIconFile=windows\AppIcon.ico
UninstallDisplayIcon={app}\AppIcon.ico
UninstallDisplayName={#AppName} (AI Coding Assistant)
Compression=lzma2/max
SolidCompression=yes
CloseApplications=force
RestartApplications=no
ChangesEnvironment=yes
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Default.isl,windows\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
PathIntegrationGroup=System & Terminal Integration:
AddToPath=Add to User PATH (run codex-native from any terminal)
RegisterAgentConfig=Register agentconfig:// URL protocol (optional)
CoreutilsInitStatus=Initializing bundled Microsoft Coreutils...

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "addtopath"; Description: "{cm:AddToPath}"; GroupDescription: "{cm:PathIntegrationGroup}"
Name: "registeragentconfig"; Description: "{cm:RegisterAgentConfig}"; GroupDescription: "{cm:PathIntegrationGroup}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\office-cli.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\calc-cli.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
#ifndef NoCodexHarness
Source: "{#SourceDir}\codex-harness.zst"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
#endif
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\models\*"; DestDir: "{app}\models"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "{#SourceDir}\coreutils\*"; DestDir: "{app}\coreutils"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "windows\AppIcon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\AppIcon.ico"; Comment: "{#AppName} AI Coding Assistant"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\AppIcon.ico"; Comment: "{#AppName} AI Coding Assistant"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\agentconfig"; ValueType: string; ValueName: ""; ValueData: "URL:AgentConfig Bundle"; Flags: uninsdeletekey; Tasks: registeragentconfig
Root: HKCU; Subkey: "Software\Classes\agentconfig"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: registeragentconfig
Root: HKCU; Subkey: "Software\Classes\agentconfig\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExeName}"" ""%1"""; Tasks: registeragentconfig

[Run]
Filename: "{app}\coreutils\coreutils.exe"; Parameters: "coreutils-manager refresh"; WorkingDir: "{app}\coreutils"; StatusMsg: "{cm:CoreutilsInitStatus}"; Flags: runhidden waituntilterminated skipifdoesntexist
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}\coreutils\bin"
Type: filesandordirs; Name: "{app}\coreutils"

[Code]
function TrimTrailingBackslash(const S: string): string;
begin
  Result := Trim(S);
  while (Length(Result) > 3) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
end;

function PathContainsEntry(const PathValue, Entry: string): Boolean;
var
  NormalizedPath, NormalizedEntry: string;
  StartPos, SepPos: Integer;
  Segment: string;
begin
  Result := False;
  NormalizedEntry := LowerCase(TrimTrailingBackslash(Entry));
  if NormalizedEntry = '' then
    Exit;

  NormalizedPath := PathValue;
  StartPos := 1;
  while StartPos <= Length(NormalizedPath) do
  begin
    SepPos := Pos(';', Copy(NormalizedPath, StartPos, Length(NormalizedPath) - StartPos + 1));
    if SepPos = 0 then
    begin
      Segment := Copy(NormalizedPath, StartPos, Length(NormalizedPath) - StartPos + 1);
      StartPos := Length(NormalizedPath) + 1;
    end
    else
    begin
      Segment := Copy(NormalizedPath, StartPos, SepPos - 1);
      StartPos := StartPos + SepPos;
    end;

    if LowerCase(TrimTrailingBackslash(Segment)) = NormalizedEntry then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

function AppendToPathString(const PathValue, Entry: string): string;
begin
  Result := Trim(PathValue);
  if PathContainsEntry(Result, Entry) then
    Exit;
  if Result = '' then
    Result := Entry
  else if Result[Length(Result)] = ';' then
    Result := Result + Entry
  else
    Result := Result + ';' + Entry;
end;

function RemoveFromPathString(const PathValue, Entry: string): string;
var
  Remaining, Segment, NormalizedEntry: string;
  SepPos: Integer;
begin
  Result := '';
  NormalizedEntry := LowerCase(TrimTrailingBackslash(Entry));
  Remaining := PathValue;
  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos = 0 then
    begin
      Segment := Remaining;
      Remaining := '';
    end
    else
    begin
      Segment := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end;

    Segment := Trim(Segment);
    if (Segment <> '') and (LowerCase(TrimTrailingBackslash(Segment)) <> NormalizedEntry) then
    begin
      if Result = '' then
        Result := Segment
      else
        Result := Result + ';' + Segment;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  OldPath, NewPath, AppDir, CoreutilsBin: string;
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
  begin
    if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OldPath) then
      OldPath := '';
    AppDir := ExpandConstant('{app}');
    NewPath := AppendToPathString(OldPath, AppDir);
    CoreutilsBin := AddBackslash(AppDir) + 'coreutils\bin';
    if DirExists(CoreutilsBin) then
      NewPath := AppendToPathString(NewPath, CoreutilsBin);
    if NewPath <> OldPath then
      RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', NewPath);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OldPath, NewPath, AppDir, CoreutilsBin: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OldPath) then
    begin
      AppDir := ExpandConstant('{app}');
      CoreutilsBin := AddBackslash(AppDir) + 'coreutils\bin';
      NewPath := RemoveFromPathString(OldPath, AppDir);
      NewPath := RemoveFromPathString(NewPath, CoreutilsBin);
      if NewPath <> OldPath then
        RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', NewPath);
    end;
  end;
end;
