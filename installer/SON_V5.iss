; SON V5.1 per-user installer. Compile with Inno Setup 6 (ISCC.exe).
; Preserves existing %LOCALAPPDATA%\SON data for non-destructive V4.6 / V5.0 -> V5.1 upgrades and uninstalls cleanly without wiping user data.
#define MyAppName "SON AI Platform"
#define MyAppVersion GetEnv("SON_VERSION")
#if MyAppVersion == ""
  #define MyAppVersion "5.1.0"
#endif
#define MyAppExeName "SON.Desktop.exe"

[Setup]
AppId={{B4F9A1C2-8D31-4E5B-A211-50A1F0B50001}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
VersionInfoVersion={#MyAppVersion}.0
AppPublisher=SON Local AI Platform
DisableDirPage=no
DefaultDirName={localappdata}\Programs\SON V5
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=SON-V5.1-Setup-x64
SetupIconFile=..\SON.Desktop\Resources\son_icon.ico
UninstallDisplayIcon={app}\SON.Desktop.exe
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
SetupLogging=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Dirs]
Name: "{localappdata}\SON"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\data"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\memory"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\profiles"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\global"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\logs"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\screenshots"; Flags: uninsneveruninstall

[Files]
Source: "..\dist\SON-V5.1-Release\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion
Source: "..\dist\SON-V5.1-Release\templates\config\*"; DestDir: "{localappdata}\SON\config"; Flags: recursesubdirs onlyifdoesntexist uninsneveruninstall
Source: "..\dist\SON-V5.1-Release\templates\skills\*"; DestDir: "{localappdata}\SON\skills"; Flags: recursesubdirs onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch SON V5 AI Platform"; Flags: nowait postinstall skipifsilent

[Code]
function InitializeUninstall(): Boolean;
begin
  if not UninstallSilent() then
  begin
    MsgBox('SON V5.1 program files will be removed. Your profiles, credentials, memory, and conversations in %LOCALAPPDATA%\SON are preserved.', mbInformation, MB_OK);
  end;
  Result := True;
end;
