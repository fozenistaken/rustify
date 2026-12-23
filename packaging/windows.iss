; Builds Rustify-Setup.exe. Run from the repository root:
;   ISCC.exe /DVersion=0.1.0 /DExe=app\target\release\Claude-rustify.exe packaging\windows.iss
#ifndef Version
  #error Pass the version, for example /DVersion=0.1.0
#endif
#ifndef Exe
  #define Exe "app\target\release\Claude-rustify.exe"
#endif

[Setup]
; Never change AppId: Windows uses it to find the installed copy when updating.
AppId={{6B0D5C0E-0F0B-4B58-9C6B-7F0B3E1C52A9}
AppName=Rustify
AppVersion={#Version}
AppPublisher=Rustify contributors
AppPublisherURL=https://github.com/fozenistaken/rustify
VersionInfoVersion={#Version}
SourceDir=..
OutputDir=dist
OutputBaseFilename=Rustify-Setup
SetupIconFile=app\assets\app.ico
UninstallDisplayIcon={app}\Rustify.exe
; Installs for this user only, so Windows asks for no administrator.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\RustifyDesktop
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
; No pages: opening the file installs Rustify and starts it.
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
; Closes a running Rustify before updating it.
CloseApplications=force
CloseApplicationsFilter=Rustify.exe
RestartApplications=no
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "Rustify.exe"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "dist\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Rustify Desktop\Rustify"; Filename: "{app}\Rustify.exe"

[Run]
Filename: "{app}\Rustify.exe"; Flags: nowait; Check: ShouldStart

[UninstallRun]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -Command ""Get-Process Rustify -ErrorAction SilentlyContinue | Where-Object Path -eq '{app}\Rustify.exe' | Stop-Process -Force -PassThru | Wait-Process -Timeout 5"""; Flags: runhidden; RunOnceId: "Close"
Filename: "{app}\Rustify.exe"; Parameters: "--forget"; Flags: runhidden; RunOnceId: "Forget"

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\RustifyDesktop"

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Rustify.Desktop"; Flags: dontcreatekey uninsdeletekey

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

{ /NOSTART leaves Rustify closed after installing, for tests. }
function ShouldStart: Boolean;
begin
  Result := Pos('/NOSTART', Uppercase(GetCmdTail)) = 0;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Command: String;
begin
  if (Step = usUninstall) and RegQueryStringValue(HKCU, RunKey, 'Rustify', Command) then
    if Pos(Lowercase(ExpandConstant('{app}')), Lowercase(Command)) > 0 then
      RegDeleteValue(HKCU, RunKey, 'Rustify');
end;
