; Nabu Files Windows installer (Inno Setup 6).
;
;   ISCC /DAppVersion=0.1.0 /DSourceDir=<abs>\target\release /DOutputDir=<abs>\dist packaging\windows\nabu.iss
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

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "foldermenu"; Description: "Add ""Open in Nabu Files"" to the menu of folders"; GroupDescription: "Integration:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\nabu.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\assets\fonts\OFL.txt"; DestDir: "{app}"; DestName: "FONT-LICENSE.txt"; Flags: ignoreversion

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
