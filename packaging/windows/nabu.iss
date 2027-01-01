; Nabu Files Windows installer (Inno Setup 6). Built by packaging\windows\package.ps1.
;
; Relative paths in this script resolve from this folder, so pass absolute paths on the command line.
; Installs per user by default (no admin prompt) into %LOCALAPPDATA%\Programs\Nabu Files.
; Settings, shared folders and the history are never touched, not even by the uninstaller.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\release"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\target\release"
#endif

[Setup]
; Never change AppId: Windows uses it to recognise upgrades and the uninstall entry.
AppId={{971BCD90-AAEE-4BB5-B736-F39494353102}
AppName=Nabu Files
AppVersion={#AppVersion}
AppVerName=Nabu Files {#AppVersion}
AppPublisher=Ignatius Karel
AppPublisherURL=https://github.com/Aitemaa/Nabu
AppSupportURL=https://github.com/Aitemaa/Nabu/issues
AppCopyright=Copyright (c) Ignatius Karel
VersionInfoVersion={#AppVersion}
VersionInfoDescription=Nabu Files Setup
DefaultDirName={autopf}\Nabu Files
DefaultGroupName=Nabu Files
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\nabu.exe
UninstallDisplayName=Nabu Files
WizardStyle=modern
Compression=lzma2/ultra
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=nabu-{#AppVersion}-windows-x64-setup
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "foldermenu"; Description: "Add ""Open in Nabu Files"" to the menu of folders"; GroupDescription: "Integration:"; Flags: unchecked
Name: "addtopath"; Description: "Add the nabu command to &PATH, for terminals and agents"; GroupDescription: "Command line:"; Check: not IsAdminInstallMode

[Files]
Source: "{#SourceDir}\nabu.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\assets\fonts\OFL.txt"; DestDir: "{app}"; DestName: "FONT-LICENSE.txt"; Flags: ignoreversion
Source: "..\..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The Start menu entry is what makes Nabu Files show up in Windows search.
Name: "{autoprograms}\Nabu Files"; Filename: "{app}\nabu.exe"; Parameters: "open"; WorkingDir: "{%USERPROFILE}"; Comment: "Files for people and agents"
Name: "{autodesktop}\Nabu Files"; Filename: "{app}\nabu.exe"; Parameters: "open"; WorkingDir: "{%USERPROFILE}"; Comment: "Files for people and agents"; Tasks: desktopicon

[Registry]
; "nabu" in the Run dialog (Win+R).
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\nabu.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\nabu.exe"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\nabu"; ValueType: string; ValueName: ""; ValueData: "Open in Nabu Files"; Flags: uninsdeletekey; Tasks: foldermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\nabu"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\nabu.exe"; Tasks: foldermenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\nabu\command"; ValueType: string; ValueName: ""; ValueData: """{app}\nabu.exe"" open ""%1"""; Tasks: foldermenu

[Run]
Filename: "{app}\nabu.exe"; Parameters: "open"; Description: "Launch Nabu Files"; Flags: nowait postinstall skipifsilent

[Code]
procedure AddToPath(Dir: String);
var
  Path: String;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path) then
  begin
    // Never overwrite a PATH that exists but can't be read.
    if RegValueExists(HKEY_CURRENT_USER, 'Environment', 'Path') then
      exit;
    Path := '';
  end;
  if Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(Path) + ';') > 0 then
    exit;
  if (Path <> '') and (Path[Length(Path)] <> ';') then
    Path := Path + ';';
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path + Dir);
end;

procedure RemoveFromPath(Dir: String);
var
  Path: String;
  Start: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path) then
    exit;
  Start := Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(Path) + ';');
  if Start = 0 then
    exit;
  Delete(Path, Start, Length(Dir) + 1);
  if Start > Length(Path) then
    while (Path <> '') and (Path[Length(Path)] = ';') do
      Delete(Path, Length(Path), 1);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RemoveFromPath(ExpandConstant('{app}'));
end;
