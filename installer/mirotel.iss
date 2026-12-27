; Installateur Windows. Compilation : iscc /DVersion=1.0.0 installer\mirotel.iss
#ifndef Version
  #error Preciser /DVersion=x.y.z
#endif

[Setup]
AppId={{7C0E5E0B-52E4-4C27-9C0B-6D1D5B0F3A51}
AppName=MiroTel
AppVersion={#Version}
AppPublisher=mathisadv-cpu
AppPublisherURL=https://github.com/mathisadv-cpu/mirotel
DefaultDirName={autopf}\MiroTel
DisableProgramGroupPage=yes
DisableDirPage=auto
; Administrateur : necessaire pour autoriser MiroTel dans le pare-feu.
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=MiroTel-{#Version}-Setup
SetupIconFile=..\crates\pc\assets\icon.ico
UninstallDisplayIcon={app}\MiroTel.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"

[Files]
Source: "..\target\release\MiroTel.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\MiroTel"; Filename: "{app}\MiroTel.exe"
Name: "{autodesktop}\MiroTel"; Filename: "{app}\MiroTel.exe"; Tasks: desktopicon

[Run]
; Seuls les appareils du reseau local peuvent joindre MiroTel.
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""MiroTel"""; Flags: runhidden
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""MiroTel"" dir=in action=allow program=""{app}\MiroTel.exe"" profile=any remoteip=localsubnet"; Flags: runhidden; StatusMsg: "Autorisation dans le pare-feu..."
Filename: "{app}\MiroTel.exe"; Description: "{cm:LaunchProgram,MiroTel}"; Flags: nowait postinstall skipifsilent
; Mise a jour lancee par le bouton Installer et redemarrer.
Filename: "{app}\MiroTel.exe"; Flags: nowait runasoriginaluser; Check: Relaunch

[UninstallRun]
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""MiroTel"""; Flags: runhidden; RunOnceId: "Firewall"

[Code]
function Relaunch: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:RELAUNCH|0}') = '1');
end;
