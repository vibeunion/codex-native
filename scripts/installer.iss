; Codex Native / OEM White-Label Windows Installer Script (Inno Setup 7.1+)
; Build locally on Windows with:
;   iscc /DAppVersion=0.4.32 /DSourceDir=..\dist\windows /DOutputDir=..\dist scripts\installer.iss
; OEM white-label overrides:
;   iscc /DAppName="Acme Studio" /DAppPublisher="Acme Team" /DAppURL="https://github.com/acme/studio" /DAppId="{GUID}" /DAppUrlScheme="acmestudio" /DOutputBaseFilename="acme-studio-windows-x64-setup" ...

#ifndef AppVersion
  #define AppVersion "0.4.32"
#endif

#ifndef SourceDir
  #define SourceDir "..\dist\windows"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#ifndef AppSlug
  #define AppSlug "codex-native"
#endif

#ifndef OutputBaseFilename
  #define OutputBaseFilename AppSlug + "-windows-x64-setup"
#endif

; CNX-only builds pass /DNoCodexHarness=1 and omit codex-harness.zst.

#ifndef AppName
  #define AppName "Codex Native"
#endif

#ifndef AppExeName
  #define AppExeName "codex-native.exe"
#endif

#ifndef AppPublisher
  #define AppPublisher "Codex Native Team"
#endif

#ifndef AppURL
  #define AppURL "https://github.com/vibeunion/codex-native"
#endif

#ifndef AppId
  #define AppId "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}"
#endif

#ifndef AppUrlScheme
  #define AppUrlScheme "agentconfig"
#endif

[Setup]
AppId={{#AppId}
AppName={#AppName}
AppVerName={#AppName} {#AppVersion}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}/releases
DefaultDirName={localappdata}\Programs\{#AppSlug}
DefaultGroupName={#AppName}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern dynamic
DisableWelcomePage=no
DisableDirPage=no
DisableProgramGroupPage=yes
ShowLanguageDialog=auto
SetupIconFile=windows\AppIcon.ico
UninstallDisplayIcon={app}\{#AppExeName},0
UninstallDisplayName={#AppName} (AI Coding Assistant)
Compression=lzma2/max
SolidCompression=yes
CloseApplications=force
RestartApplications=no
ChangesEnvironment=yes
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl,windows\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
english.PathIntegrationGroup=System & Terminal Integration:
english.AddToPath=Add to User PATH (run %1 from any terminal)
english.RegisterAgentConfig=Register %1:// URL protocol (optional)
english.CoreutilsInitStatus=Initializing bundled Microsoft Coreutils...

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "addtopath"; Description: "{cm:AddToPath,{#AppSlug}}"; GroupDescription: "{cm:PathIntegrationGroup}"
Name: "registeragentconfig"; Description: "{cm:RegisterAgentConfig,{#AppUrlScheme}}"; GroupDescription: "{cm:PathIntegrationGroup}"; Flags: unchecked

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
Source: "{#SourceDir}\whisper\*"; DestDir: "{app}\whisper"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "windows\AppIcon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExeName}"; IconIndex: 0; Comment: "{#AppName} AI Coding Assistant"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExeName}"; IconIndex: 0; Comment: "{#AppName} AI Coding Assistant"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\{#AppUrlScheme}"; ValueType: string; ValueName: ""; ValueData: "URL:{#AppName} Config Bundle"; Flags: uninsdeletekey; Tasks: registeragentconfig
Root: HKCU; Subkey: "Software\Classes\{#AppUrlScheme}"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: registeragentconfig
Root: HKCU; Subkey: "Software\Classes\{#AppUrlScheme}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%1"""; Tasks: registeragentconfig

[Run]
Filename: "{sys}\icacls.exe"; Parameters: """{app}"" /setintegritylevel (OI)(CI)M /T /C /Q"; Flags: runhidden waituntilterminated skipifdoesntexist
Filename: "{app}\coreutils\coreutils.exe"; Parameters: "coreutils-manager refresh"; WorkingDir: "{app}\coreutils"; StatusMsg: "{cm:CoreutilsInitStatus}"; Flags: runhidden waituntilterminated skipifdoesntexist
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallDelete]
Type: files; Name: "{app}\office-cli.exe"
Type: files; Name: "{app}\calc-cli.exe"
Type: filesandordirs; Name: "{app}\coreutils\bin"
Type: filesandordirs; Name: "{app}\coreutils"
Type: filesandordirs; Name: "{app}\whisper"
Type: filesandordirs; Name: "{app}\plugins"
Type: files; Name: "{app}\models\ggml-*.bin"
Type: dirifempty; Name: "{app}\models"
Type: files; Name: "{app}\codex-harness.zst"
Type: dirifempty; Name: "{app}"

[Code]
function CreateHardLinkW(lpFileName, lpExistingFileName: string; lpSecurityAttributes: Integer): BOOL;
  external 'CreateHardLinkW@kernel32.dll stdcall';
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

procedure MigrateLegacySharedUninstallEntry(const AppDir: string);
var
  LegacyKey, LegacyInstallLoc, CurrentAppId: string;
begin
  CurrentAppId := LowerCase('{{#AppId}');
  if CurrentAppId = '{9f7c3b2a-6e1d-4a84-b3d9-7c5e8a2f1d04}' then
    Exit;
  LegacyKey := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}_is1';
  if RegQueryStringValue(HKEY_CURRENT_USER, LegacyKey, 'InstallLocation', LegacyInstallLoc) then
  begin
    if LowerCase(TrimTrailingBackslash(LegacyInstallLoc)) = LowerCase(TrimTrailingBackslash(AppDir)) then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, LegacyKey);
  end;
  if RegQueryStringValue(HKEY_LOCAL_MACHINE, LegacyKey, 'InstallLocation', LegacyInstallLoc) then
  begin
    if LowerCase(TrimTrailingBackslash(LegacyInstallLoc)) = LowerCase(TrimTrailingBackslash(AppDir)) then
      RegDeleteKeyIncludingSubkeys(HKEY_LOCAL_MACHINE, LegacyKey);
  end;
end;

procedure EnsureMulticallCompanionLinks(const AppDir: string);
var
  MainExe, OfficeExe, CalcExe: string;
begin
  MainExe := AddBackslash(AppDir) + '{#AppExeName}';
  if not FileExists(MainExe) then
    Exit;
  OfficeExe := AddBackslash(AppDir) + 'office-cli.exe';
  if not FileExists(OfficeExe) then
  begin
    if not CreateHardLinkW(OfficeExe, MainExe, 0) then
      FileCopy(MainExe, OfficeExe, False);
  end;
  CalcExe := AddBackslash(AppDir) + 'calc-cli.exe';
  if not FileExists(CalcExe) then
  begin
    if not CreateHardLinkW(CalcExe, MainExe, 0) then
      FileCopy(MainExe, CalcExe, False);
  end;
end;

function HasVcRuntimeInstalled(): Boolean;
var
  SysDir: string;
begin
  SysDir := ExpandConstant('{sys}');
  Result := FileExists(AddBackslash(SysDir) + 'vcruntime140.dll') and
            FileExists(AddBackslash(SysDir) + 'vcruntime140_1.dll');
end;

function InitializeSetup(): Boolean;
begin
  Result := True;
  if (not WizardSilent()) and (not HasVcRuntimeInstalled()) then
  begin
    MsgBox(
      'Microsoft Visual C++ Redistributable (x64) was not detected on this system.' + #13#10 +
      'If the app fails to open after installation, please install vc_redist.x64.exe from Microsoft.',
      mbInformation,
      MB_OK
    );
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  OldPath, NewPath, AppDir, CoreutilsBin, MainExe: string;
begin
  if CurStep = ssPostInstall then
  begin
    AppDir := ExpandConstant('{app}');
    MainExe := AddBackslash(AppDir) + '{#AppExeName}';
    if (not WizardSilent()) and (not FileExists(MainExe)) then
    begin
      MsgBox(
        'The main executable was missing right after installation: ' + MainExe + #13#10 +
        'Please check whether security software or Windows Defender quarantined it, then re-run the installer.',
        mbError,
        MB_OK
      );
      Exit;
    end;
    MigrateLegacySharedUninstallEntry(AppDir);
    EnsureMulticallCompanionLinks(AppDir);
    if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OldPath) then
      OldPath := '';
    CoreutilsBin := AddBackslash(AppDir) + 'coreutils\bin';
    // Scrub any legacy `<AppDir>\coreutils\bin` entry so bundled GNU coreutils never shadow System32.
    NewPath := RemoveFromPathString(OldPath, CoreutilsBin);
    if WizardIsTaskSelected('addtopath') then
      NewPath := AppendToPathString(NewPath, AppDir);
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
