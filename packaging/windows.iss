; Inno Setup 6. The version comes from the same Cargo workspace as the portable build.
#define BaseName "jacaplan-" + AppVersion + "-windows-x86_64"

[Setup]
AppId=com.jacaplan.JacaPlan
AppName=JacaPlan
AppVersion={#AppVersion}
AppPublisher=Ryan Marple
AppPublisherURL=https://jacaplan.com/
VersionInfoVersion={#AppVersion}.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\JacaPlan
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\jacaplan.exe
SetupIconFile=..\assets\jacaplan.ico
OutputDir=..\dist
OutputBaseFilename={#BaseName}-setup
Compression=lzma2
SolidCompression=yes
ChangesAssociations=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\dist\{#BaseName}.exe"; DestDir: "{app}"; DestName: "jacaplan.exe"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\JacaPlan"; Filename: "{app}\jacaplan.exe"
Name: "{userdesktop}\JacaPlan"; Filename: "{app}\jacaplan.exe"; Tasks: desktopicon

[Registry]
; Offer JacaPlan without overriding a user's existing choice of application.
Root: HKCU; Subkey: "Software\Classes\.jplan\OpenWithProgids"; ValueType: string; ValueName: "JacaPlan.Project"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\JacaPlan.Project"; ValueType: string; ValueName: ""; ValueData: "JacaPlan project"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\JacaPlan.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\jacaplan.exe"",0"
Root: HKCU; Subkey: "Software\Classes\JacaPlan.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\jacaplan.exe"" ""%1"""

[UninstallDelete]
Type: files; Name: "{app}\jacaplan.exe.jacaplan-previous"
