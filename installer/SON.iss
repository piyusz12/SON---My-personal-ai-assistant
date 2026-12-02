; SON V3 per-user installer. Compile with Inno Setup 6 (ISCC.exe).
#define MyAppName "SON V3"
#define MyAppVersion GetEnv("SON_VERSION")
#if MyAppVersion == ""
  #define MyAppVersion "3.0.0"
#endif
#define MyAppExeName "SON.Desktop.exe"

[Setup]
AppId={{A7D3278C-0C45-45D0-97C4-48A4FB1458CC}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
VersionInfoVersion={#MyAppVersion}.0
DisableDirPage=no
DefaultDirName={localappdata}\Programs\SON V3
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=SON-V3-Setup-x64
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
Name: "{localappdata}\SON\logs"; Flags: uninsneveruninstall
Name: "{localappdata}\SON\screenshots"; Flags: uninsneveruninstall

[Files]
Source: "..\dist\SON-V3-Release\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion
Source: "..\dist\SON-V3-Release\templates\config\*"; DestDir: "{localappdata}\SON\config"; Flags: recursesubdirs onlyifdoesntexist uninsneveruninstall
Source: "..\dist\SON-V3-Release\templates\skills\*"; DestDir: "{localappdata}\SON\skills"; Flags: recursesubdirs onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{group}\SON V3"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\SON V3"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch SON V3"; Flags: nowait postinstall skipifsilent

[Code]
function InitializeUninstall(): Boolean;
begin
  if not UninstallSilent() then
  begin
    MsgBox('SON program files will be removed. Your data in %LOCALAPPDATA%\SON is preserved.', mbInformation, MB_OK);
  end;
  Result := True;
end;
