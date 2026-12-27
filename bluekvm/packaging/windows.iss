; Build with Inno Setup 6 after cargo build --locked --profile dist.
#ifndef AppVersion
  #error Supply /DAppVersion with the Cargo workspace version
#endif
#ifndef BinaryDir
  #define BinaryDir "..\..\target\dist"
#endif
[Setup]
AppId=io.github.bluekvm
AppName=bluekvm
AppVersion={#AppVersion}
AppPublisher=Mger Karapetyan
AppPublisherURL=https://github.com/fryn3/bluekvm
AppSupportURL=https://github.com/fryn3/bluekvm/issues
AppUpdatesURL=https://github.com/fryn3/bluekvm/releases/latest
DefaultDirName={localappdata}\Programs\bluekvm
DefaultGroupName=bluekvm
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=bluekvm.ico
UninstallDisplayIcon={app}\bluekvm.exe
OutputDir=..\..\target\packages
OutputBaseFilename=bluekvm-{#AppVersion}-windows-x64-setup
VersionInfoVersion={#AppVersion}.0
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BinaryDir}\bluekvm.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\bluekvm"; Filename: "{app}\bluekvm.exe"; AppUserModelID: "bluekvm"
Name: "{userdesktop}\bluekvm"; Filename: "{app}\bluekvm.exe"; AppUserModelID: "bluekvm"; Tasks: desktopicon

[Run]
Filename: "{app}\bluekvm.exe"; Description: "{cm:LaunchProgram,bluekvm}"; Flags: nowait postinstall skipifsilent unchecked
