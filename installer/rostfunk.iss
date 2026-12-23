[Setup]
AppName=Rostfunk
AppVersion=0.2.0
AppPublisher=darksider110
AppPublisherURL=https://github.com/darksider110/Rostfunk
SetupIconFile=..\assets\rostfunk.ico
UninstallDisplayIcon={app}\rostfunk.exe
LicenseFile=..\LICENSE
WizardStyle=modern dark includetitlebar hidebevels
WizardSizePercent=115,115
WizardBackImageFile=back_waves_lines.png
WizardImageFile=
WizardSmallImageFile=
WizardBackColor=#0E1114
DefaultDirName={localappdata}\Programs\Rostfunk
PrivilegesRequired=lowest
OutputBaseFilename=Rostfunk-Setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Files]
Source: "..\target\release\rostfunk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Rostfunk"; Filename: "{app}\rostfunk.exe"

[Tasks]
Name: "autostart"; Description: "Start Rostfunk with Windows"; Flags: unchecked

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Rostfunk"; ValueData: """{app}\rostfunk.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\rostfunk.exe"; Description: "Launch Rostfunk"; Flags: nowait postinstall skipifsilent

[Messages]
WelcomeLabel1=Rostfunk Setup
WelcomeLabel2=Welcome to the Rostfunk installer (v0.2.0).%n%nLightweight AirPlay-compatible screen mirroring receiver for Windows using Direct3D 11 and Media Foundation.
WizardSelectDir=Install Location
SelectDirDesc=Choose where Rostfunk should be installed.

[Code]
procedure InitializeWizard;
begin
  WizardForm.WelcomeLabel1.Left := ScaleX(38);
  WizardForm.WelcomeLabel2.Left := ScaleX(38);
  WizardForm.WelcomeLabel2.Width := WizardForm.WelcomeLabel2.Width - ScaleX(38);
  WizardForm.FinishedLabel.Left := ScaleX(38);
  WizardForm.FinishedLabel.Width := WizardForm.FinishedLabel.Width - ScaleX(38);
end;
