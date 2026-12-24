; Per-user installer for the unpackaged launcher; `cargo xtask` defines AppVersion, SourceDir and OutputName.

#ifndef AppVersion
  #error Define AppVersion, for example /DAppVersion=0.1.0
#endif
#ifndef SourceDir
  #error Define SourceDir as the dotnet publish output folder
#endif
#ifndef OutputName
  #define OutputName "aetheryte-" + AppVersion + "-windows-x64-setup"
#endif
; Windows version info takes numbers only: 0.3.0-rc.1 becomes 0.3.0.
#define FileVersion Copy(AppVersion, 1, Pos("-", AppVersion + "-") - 1)

[Setup]
AppId={{AF45DFA9-E141-4BDB-9915-9F9A4F197FD7}
AppName=Aetheryte
AppVersion={#AppVersion}
AppPublisher=0x148
VersionInfoVersion={#FileVersion}
VersionInfoProductTextVersion={#AppVersion}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Aetheryte
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\Aetheryte.exe
SetupIconFile=..\..\assets\icon\aetheryte.ico
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesetraditional"; MessagesFile: "ChineseTraditional.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Aetheryte"; Filename: "{app}\Aetheryte.exe"

[Registry]
Root: HKCU; Subkey: "Software\Classes\aetheryte"; ValueType: string; ValueData: "URL:Aetheryte"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\aetheryte"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\aetheryte\shell\open\command"; ValueType: string; ValueData: """{app}\Aetheryte.exe"" ""%1"""

[Run]
Filename: "{app}\Aetheryte.exe"; Flags: nowait postinstall skipifsilent
; The launcher updates itself with /VERYSILENT and asks for a restart with /relaunch=1.
Filename: "{app}\Aetheryte.exe"; Flags: nowait; Check: Relaunch

[Code]
function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;
