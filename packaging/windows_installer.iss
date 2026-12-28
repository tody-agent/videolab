#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{7E8E19C4-2D3F-4E21-9A55-9F02B8A7C102}
AppName=VideoLab Studio
AppVersion={#AppVersion}
AppPublisher=VideoLab Studio (tody-agent)
AppPublisherURL=https://github.com/tody-agent/videolab
DefaultDirName={localappdata}\Programs\VideoLab Studio
DefaultGroupName=VideoLab Studio
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=VideoLab-Studio-v{#AppVersion}-Windows-x64-Setup
SetupIconFile=assets\icon.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"

[Files]
Source: "..\dist\VideoLabStudio\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\VideoLab Studio"; Filename: "{app}\VideoLabStudio.exe"
Name: "{autodesktop}\VideoLab Studio"; Filename: "{app}\VideoLabStudio.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\VideoLabStudio.exe"; Description: "Launch VideoLab Studio"; Flags: nowait postinstall skipifsilent
