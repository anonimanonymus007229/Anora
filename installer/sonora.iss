; Sonora's Windows installer (Inno Setup 6).
; Build the app first:  cargo build --release -p sonora
; Then, from the repository root:  iscc installer\sonora.iss
; Output: target\installer\Sonora-Setup-<version>.exe

#define AppName "Sonora"
#define AppVersion "1.2.0"
#define AppExe "sonora.exe"
#define Root ".."

[Setup]
AppId={{6F3C2B8E-4D1A-4E7B-9C55-5A0E2D9B7F31}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Sonora contributors
AppPublisherURL=https://github.com/skidium/Sonora
AppSupportURL=https://github.com/skidium/Sonora/issues
AppUpdatesURL=https://github.com/skidium/Sonora/releases
; Per-user install: no admin prompt, goes to %LOCALAPPDATA%\Programs\Sonora.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
LicenseFile={#Root}\LICENSE
OutputDir={#Root}\target\installer
OutputBaseFilename=Sonora-Setup-{#AppVersion}
SetupIconFile={#Root}\crates\ui\assets\sonora.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Root}\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Root}\README.md"; DestDir: "{app}"; Flags: ignoreversion
; The browser extension, to load unpacked for signing in from your browser.
Source: "{#Root}\extension\*"; DestDir: "{app}\extension"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Sonora browser extension"; Filename: "{app}\extension"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; "Start with Windows" (set from Sonora's settings) goes with the app.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Sonora"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; Sonora's own updater runs this silently with /RELAUNCH=1: start it again.
Filename: "{app}\{#AppExe}"; Flags: nowait runasoriginaluser; Check: RelaunchAfterUpdate

[Code]
function RelaunchAfterUpdate: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:relaunch|0}') = '1');
end;
