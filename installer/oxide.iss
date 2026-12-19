; Inno Setup script for the Oxide browser.
; Build:  ISCC.exe /DMyAppVersion=0.1.0 installer\oxide.iss   (run after `cargo build --release`)

#define MyAppName "Oxide"
#ifndef MyAppVersion
  #define MyAppVersion "0.0.0-dev"
#endif

[Setup]
AppId={{B7C1F7A2-5D4E-4B1A-9C55-0A6E4F2D9E11}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher=Oxide
; Per-user install: no admin rights needed, and the built-in updater can replace oxide.exe.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Oxide
DefaultGroupName=Oxide
DisableProgramGroupPage=yes
OutputDir=output
OutputBaseFilename=Oxide-Setup-{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\oxide.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes

[Languages]
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\target\release\oxide.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Oxide"; Filename: "{app}\oxide.exe"
Name: "{autodesktop}\Oxide"; Filename: "{app}\oxide.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\oxide.exe"; Description: "{cm:LaunchProgram,Oxide}"; Flags: nowait postinstall skipifsilent
