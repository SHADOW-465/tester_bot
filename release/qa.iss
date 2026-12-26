; Inno Setup script for docs/specs/windows-installer.md.
; Build: iscc /DVersion=0.1.0 /DStage=..\dist\qa-v0.1.0-win-x64 /DOut=..\dist release\qa.iss
#ifndef Version
  #error Pass /DVersion=x.y.z
#endif
#ifndef Stage
  #error Pass /DStage=<the staged qa-vX.Y.Z-win-x64 folder>
#endif
#ifndef Out
  #define Out "..\dist"
#endif

[Setup]
AppId={{C2DA210B-D39D-441A-973D-B85ADBEE8607}
AppName=Website QA
AppVersion={#Version}
AppPublisher=Website QA
DefaultDirName={autopf}\Website QA
DefaultGroupName=Website QA
DisableProgramGroupPage=yes
; Per user, never asks for admin rights (spec 2.1). {autopf} is then %LOCALAPPDATA%\Programs.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=qa.ico
UninstallDisplayIcon={app}\qa.ico
UninstallDisplayName=Website QA
OutputDir={#Out}
OutputBaseFilename=qa-setup-v{#Version}-win-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Website QA"; Filename: "{app}\qa-app.exe"; IconFilename: "{app}\qa.ico"
Name: "{autodesktop}\Website QA"; Filename: "{app}\qa-app.exe"; IconFilename: "{app}\qa.ico"; Tasks: desktopicon

[Run]
; Spec 2.3: a failed download does not fail the install; Settings in the app shows what is missing
Filename: "{app}\qa.exe"; Parameters: "setup"; StatusMsg: "Downloading the checking browser (about 150 MB)..."; Flags: runhidden
Filename: "{app}\qa-app.exe"; Description: "Open Website QA"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usDone then
    SuppressibleMsgBox('Your run history and downloaded browsers were kept in ' + ExpandConstant('{localappdata}\qa') + '. Delete that folder to remove them.', mbInformation, MB_OK, IDOK);
end;
