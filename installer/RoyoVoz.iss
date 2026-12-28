; RoyoVoz — Instalador TODO INCLUIDO para Windows (Inno Setup 6)
; Incluye aplicación + icono + modelos de voz en español/inglés/portugués/italiano + inicio automático.
; No requiere permisos de administrador ni descargas adicionales.

#define MyAppName "RoyoVoz"
#define MyAppVersion "0.2.1"
#define MyAppPublisher "RoyoTech"
#define MyAppURL "https://github.com/RoyoTech/RoyoVoz"
#define MyAppExeName "royovoz.exe"
#ifndef ModelsDir
  #define ModelsDir GetEnv('LOCALAPPDATA') + '\RoyoVoz\models'
#endif

[Setup]
AppId={{8F6C2B41-4A1E-4D6D-9B31-7A2E0B6C9110}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\Programs\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=RoyoVoz-Setup-x64-v{#MyAppVersion}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\crates\royovoz-app\assets\royovoz.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
LicenseFile=..\LICENSE
CloseApplications=yes

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Mantener RoyoVoz siempre activo (iniciar con Windows)"; GroupDescription: "Listo para usar:"
Name: "desktopicon"; Description: "Crear acceso directo en el escritorio"; GroupDescription: "Listo para usar:"

[Files]
; Ejecutable nativo con icono embebido
Source: "..\target\release\royovoz.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
; Modelos de voz locales incluidos (funciona 100% sin Internet desde el primer segundo)
Source: "{#ModelsDir}\en-es-it-pt.tzf"; DestDir: "{localappdata}\RoyoVoz\models"; Flags: ignoreversion
Source: "{#ModelsDir}\silero_vad.onnx"; DestDir: "{localappdata}\RoyoVoz\models"; Flags: ignoreversion
Source: "{#ModelsDir}\tinypar.tpar"; DestDir: "{localappdata}\RoyoVoz\models"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"
Name: "{group}\Historial de {#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Parameters: "--panel=history"; IconFilename: "{app}\{#MyAppExeName}"
Name: "{group}\Configuración de {#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Parameters: "--panel=settings"; IconFilename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "RoyoVoz"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Iniciar {#MyAppName} ahora (pulsa Ctrl + Espacio para dictar)"; Flags: nowait postinstall skipifsilent

[Code]
function InitializeSetup(): Boolean;
var
  ResultCode: Integer;
begin
  // Cierra cualquier instancia previa de RoyoVoz antes de reemplazar archivos (evita bloqueos en Windows).
  Exec('taskkill.exe', '/F /IM royovoz.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := True;
end;

function InitializeUninstall(): Boolean;
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/F /IM royovoz.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := True;
end;
