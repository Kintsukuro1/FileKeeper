#define AppName "FileKeeper"
#define AppVersion "0.1.0"
#define AppExe "filekeeper.exe"

[Setup]
AppId={{7D6C4F5E-3E8C-4C55-9E3B-6F4D8D2B7A11}
AppName={#AppName}
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\FileKeeper
DefaultGroupName={#AppName}
OutputDir=..\dist
OutputBaseFilename=FileKeeper-{#AppVersion}-setup
Compression=lzma
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#AppExe}
PrivilegesRequired=lowest

[Tasks]
Name: "desktopicon"; Description: "Crear un acceso directo en el escritorio"; GroupDescription: "Accesos directos:"
Name: "autostart"; Description: "Iniciar FileKeeper con Windows"; GroupDescription: "Inicio:"

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSES\Apache-2.0.txt"; DestDir: "{app}\LICENSES"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: "start --tray"
Name: "{group}\Desinstalar {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: "start --tray"; Tasks: desktopicon
Name: "{userstartup}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: "start --tray"; Tasks: autostart

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "start --tray"; Description: "Abrir {#AppName}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/IM {#AppExe} /F"; Flags: runhidden skipifdoesntexist; RunOnceId: "FileKeeperStop"

[UninstallDelete]
; Los datos del usuario (LocalAppData) no se borran por defecto.
