; Anora's Windows installer (Inno Setup 6).
; Build the app first:  cargo build --release -p anora
; Then, from the repository root:  iscc installer\anora.iss
; Output: target\installer\Anora-Setup-<version>.exe

#define AppName "Anora"
#define AppVersion "1.6.0"
#define AppExe "anora.exe"
#define Root ".."

[Setup]
AppId={{6F3C2B8E-4D1A-4E7B-9C55-5A0E2D9B7F31}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Anora contributors
AppPublisherURL=https://github.com/skidium/Anora
AppSupportURL=https://github.com/skidium/Anora/issues
AppUpdatesURL=https://github.com/skidium/Anora/releases
; Per-user install: no admin prompt, goes to %LOCALAPPDATA%\Programs\Anora.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\{#AppName}
; Same AppId as when it was called Sonora, so it replaces that install; but in its own folder.
UsePreviousAppDir=no
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
LicenseFile={#Root}\LICENSE
OutputDir={#Root}\target\installer
OutputBaseFilename=Anora-Setup-{#AppVersion}
SetupIconFile={#Root}\crates\ui\assets\anora.ico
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
; The bundled Internet Archive extension (an extension is its program, optionally behind an "ANP1" header).
Source: "{#Root}\target\release\internet-archive.exe"; DestDir: "{app}\extensions"; DestName: "internet-archive.anp"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Root}\README.md"; DestDir: "{app}"; Flags: ignoreversion
; The browser extension, to load unpacked for signing in from your browser.
Source: "{#Root}\extension\*"; DestDir: "{app}\extension"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Anora browser extension"; Filename: "{app}\extension"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[InstallDelete]
; What an install from before the rename left behind.
Type: filesandordirs; Name: "{autopf}\Sonora"
Type: filesandordirs; Name: "{autoprograms}\Sonora"
Type: files; Name: "{autodesktop}\Sonora.lnk"

[Registry]
; "Start with Windows" (set from Anora's settings) goes with the app.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Anora"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; Anora's own updater runs this silently with /RELAUNCH=1: start it again.
Filename: "{app}\{#AppExe}"; Flags: nowait runasoriginaluser; Check: RelaunchAfterUpdate

[Code]
const RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

// "Start with Windows" from before the rename: keep it on, pointing at the new exe.
procedure CurStepChanged(CurStep: TSetupStep);
var Old: String;
begin
  if (CurStep = ssPostInstall) and RegQueryStringValue(HKCU, RunKey, 'Sonora', Old) then
  begin
    RegWriteStringValue(HKCU, RunKey, '{#AppName}', '"' + ExpandConstant('{app}\{#AppExe}') + '"');
    RegDeleteValue(HKCU, RunKey, 'Sonora');
  end;
end;

function RelaunchAfterUpdate: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:relaunch|0}') = '1');
end;
