; Installeur de Kinema (Inno Setup 6). Compilé par GitHub Actions :
;   ISCC.exe /DAppVersion=0.2.0 installer\kinema.iss
; Installation par utilisateur, sans droits administrateur.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6F1C2E7A-5B3D-4C8E-9A21-4B7D0E9C3F51}
AppName=Kinema
AppVersion={#AppVersion}
AppVerName=Kinema {#AppVersion}
AppPublisher=Clément Barre
DefaultDirName={localappdata}\Programs\Kinema
DefaultGroupName=Kinema
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=KinemaSetup-{#AppVersion}
SetupIconFile=..\assets\kinema.ico
UninstallDisplayIcon={app}\kinema.exe
UninstallDisplayName=Kinema
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=no

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "Créer une icône sur le bureau"; GroupDescription: "Raccourcis :"
Name: "autostart"; Description: "Lancer Kinema avec Windows (le fond vidéo revient tout seul)"; GroupDescription: "Démarrage :"

[Files]
Source: "..\target\release\kinema.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Kinema"; Filename: "{app}\kinema.exe"
Name: "{userdesktop}\Kinema"; Filename: "{app}\kinema.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Kinema"; ValueData: """{app}\kinema.exe"" --engine"; Tasks: autostart; Flags: uninsdeletevalue
; Supprimée aussi à la désinstallation si elle a été activée depuis Kinema.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Kinema"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\kinema.exe"; Description: "Ouvrir Kinema"; Flags: nowait postinstall skipifsilent
; Mise à jour lancée depuis Kinema (mode silencieux) : on relance Kinema tout seul.
Filename: "{app}\kinema.exe"; Flags: nowait; Check: WizardSilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im kinema.exe"; Flags: runhidden; RunOnceId: "StopKinema"

[Code]
// Ferme Kinema avant une mise à jour, sinon kinema.exe ne peut pas être remplacé.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im kinema.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(500);
  Result := '';
end;
