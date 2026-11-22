#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

[Setup]
AppId={{8C3A9E2B-4D7F-4A1E-9B6C-5E2F1A8D3C70}
AppName=Lectern
AppVersion={#MyAppVersion}
AppPublisher=Lectern
AppPublisherURL=https://github.com/thatBiologyStudent/lectern-pdf-presenter
DefaultDirName={autopf}\Lectern
DefaultGroupName=Lectern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DisableDirPage=no
AllowNoIcons=yes
SetupIconFile=..\..\assets\lectern.ico
UninstallDisplayIcon={app}\lectern.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
OutputDir=..\..\dist
OutputBaseFilename=lectern-{#MyAppVersion}-windows-x64-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "openwith"; Description: "Add ""Open with -> Lectern"" for PDF files (does not change default PDF viewer)"; GroupDescription: "File integration:"

[Files]
Source: "..\..\target\release\lectern.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\vendor\pdfium\win-x64\bin\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\vendor\pdfium\win-x64\LICENSE"; DestDir: "{app}"; DestName: "LICENSE-PDFIUM.txt"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Lectern"; Filename: "{app}\lectern.exe"
Name: "{autodesktop}\Lectern"; Filename: "{app}\lectern.exe"; Tasks: desktopicon

[Registry]
; Register Lectern as an "Open with" option for .pdf without changing the default PDF viewer.
Root: HKA; Subkey: "Software\Classes\Applications\lectern.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Lectern"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\lectern.exe\DefaultIcon"; ValueType: string; ValueData: "{app}\lectern.exe,0"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\lectern.exe\shell\open\command"; ValueType: string; ValueData: """{app}\lectern.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\lectern.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith

Root: HKA; Subkey: "Software\Classes\Lectern.PDF"; ValueType: string; ValueData: "PDF Document (Lectern)"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Lectern.PDF\DefaultIcon"; ValueType: string; ValueData: "{app}\lectern.exe,0"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Lectern.PDF\shell\open\command"; ValueType: string; ValueData: """{app}\lectern.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: openwith

Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Lectern.PDF"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith

[Run]
Filename: "{app}\lectern.exe"; Description: "{cm:LaunchProgram,Lectern}"; Flags: nowait postinstall skipifsilent
