; Installateur d'obs-rs-studio (Inno Setup 6.6 ou plus récent).
;
; Installation pour l'utilisateur, sans droits d'administrateur : les mises
; à jour du programme remplacent son exécutable sur place. Le dossier
; `composants` contient les bibliothèques d'OBS Studio dont le programme se
; sert (FFmpeg, navigateur, capture de jeu) : OBS n'a pas besoin d'être
; installé. Construit par `construire.py`, qui donne Version, Programme,
; Composants et Sortie.

#define Nom "OBS Studio en Rust"

[Setup]
AppId={{7C0B6E0B-5B0E-4A53-9C2E-0B5D3A4E9F71}
AppName={#Nom}
AppVersion={#Version}
AppVerName={#Nom} {#Version}
AppPublisher=K1siloff
AppPublisherURL=https://github.com/K1siloff/obs-studio
AppSupportURL=https://github.com/K1siloff/obs-studio/issues
AppUpdatesURL=https://github.com/K1siloff/obs-studio/releases
VersionInfoVersion={#Version}
DefaultDirName={localappdata}\Programs\obs-rs-studio
DefaultGroupName={#Nom}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
LicenseFile=..\..\COPYING
SetupIconFile=..\crates\obs-app\data\icone.ico
UninstallDisplayIcon={app}\obs-rs-studio.exe
UninstallDisplayName={#Nom}
WizardStyle=modern dark
Compression=lzma2/max
SolidCompression=yes
LZMAUseSeparateProcess=yes
OutputDir={#Sortie}
OutputBaseFilename=Installation-OBS-Rust-{#Version}
CloseApplications=yes
RestartApplications=no
SetupMutex=obs-rs-studio-installation

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
fr.Bureau=Créer un raccourci sur le Bureau
en.Bureau=Create a desktop shortcut
fr.Cam=Installer la caméra virtuelle (demande les droits d'administrateur)
en.Cam=Install the virtual camera (requires administrator rights)
fr.Lancer=Lancer %1
en.Lancer=Launch %1
fr.Reglages=Supprimer aussi les réglages propres à ce programme (disposition, overlays, journaux) ?%n%nVos scènes et vos profils, partagés avec OBS Studio, ne sont jamais supprimés.
en.Reglages=Also remove this program's own settings (layout, overlays, logs)?%n%nYour scenes and profiles, shared with OBS Studio, are never removed.

[Tasks]
Name: "bureau"; Description: "{cm:Bureau}"
Name: "camera"; Description: "{cm:Cam}"; Flags: unchecked; Check: CameraAbsente

[Files]
Source: "{#Programme}"; DestDir: "{app}"; DestName: "obs-rs-studio.exe"; Flags: ignoreversion
Source: "{#Composants}\*"; DestDir: "{app}\composants"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#Nom}"; Filename: "{app}\obs-rs-studio.exe"
Name: "{autodesktop}\{#Nom}"; Filename: "{app}\obs-rs-studio.exe"; Tasks: bureau

[Registry]
; Couche Vulkan de la capture de jeu, si celle d'OBS n'est pas déjà là.
Root: HKCU; Subkey: "SOFTWARE\Khronos\Vulkan\ImplicitLayers"; ValueType: dword; ValueName: "{app}\composants\data\obs-plugins\win-capture\obs-vulkan64.json"; ValueData: 0; Flags: uninsdeletevalue; Check: VulkanAbsent

[Run]
Filename: "{sys}\regsvr32.exe"; Parameters: "/i /s ""{app}\composants\data\obs-plugins\win-dshow\obs-virtualcam-module64.dll"""; Verb: runas; Flags: shellexec waituntilterminated; Tasks: camera
Filename: "{syswow64}\regsvr32.exe"; Parameters: "/i /s ""{app}\composants\data\obs-plugins\win-dshow\obs-virtualcam-module32.dll"""; Verb: runas; Flags: shellexec waituntilterminated; Tasks: camera
Filename: "{app}\obs-rs-studio.exe"; Description: "{cm:Lancer,{#Nom}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\regsvr32.exe"; Parameters: "/u /i /s ""{app}\composants\data\obs-plugins\win-dshow\obs-virtualcam-module64.dll"""; Verb: runas; Flags: shellexec waituntilterminated; RunOnceId: "camera64"; Check: CameraANous
Filename: "{syswow64}\regsvr32.exe"; Parameters: "/u /i /s ""{app}\composants\data\obs-plugins\win-dshow\obs-virtualcam-module32.dll"""; Verb: runas; Flags: shellexec waituntilterminated; RunOnceId: "camera32"; Check: CameraANous

[UninstallDelete]
Type: files; Name: "{app}\obs-rs-studio.old.exe"
Type: files; Name: "{app}\obs-rs-studio.new.exe"

[Code]
const
  Camera = 'SOFTWARE\Classes\CLSID\{A3FCE0F5-3493-419F-958A-ABA1250EC20B}';

function CameraAbsente: Boolean;
begin
  Result := not RegKeyExists(HKLM64, Camera);
end;

{ La caméra virtuelle inscrite est celle de ce dossier, pas celle d'OBS. }
function CameraANous: Boolean;
var
  Chemin: String;
begin
  Result := RegQueryStringValue(HKLM64, Camera + '\InprocServer32', '', Chemin)
    and (Pos(Lowercase(ExpandConstant('{app}')), Lowercase(Chemin)) = 1);
end;

function VulkanAbsent: Boolean;
var
  Noms: TArrayOfString;
  I: Integer;
begin
  Result := True;
  if RegGetValueNames(HKLM64, 'SOFTWARE\Khronos\Vulkan\ImplicitLayers', Noms) then
    for I := 0 to GetArrayLength(Noms) - 1 do
      if Pos('obs-vulkan64.json', Lowercase(Noms[I])) > 0 then
        Result := False;
end;

procedure CurUninstallStepChanged(Etape: TUninstallStep);
var
  Dossier: String;
begin
  if Etape = usPostUninstall then begin
    Dossier := ExpandConstant('{userappdata}\obs-rs-studio');
    if DirExists(Dossier) and not UninstallSilent then
      if MsgBox(CustomMessage('Reglages'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(Dossier, True, True, True);
  end;
end;
