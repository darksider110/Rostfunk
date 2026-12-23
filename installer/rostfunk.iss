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

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "autostart"; Description: "{cm:AutostartTask}"; Flags: unchecked
Name: "autoupdate"; Description: "{cm:AutoupdateTask}"

[CustomMessages]
english.AutostartTask=Start Rostfunk with Windows
german.AutostartTask=Rostfunk mit Windows starten
english.AutoupdateTask=Automatically download and install updates on startup
german.AutoupdateTask=Updates beim Start automatisch herunterladen und installieren

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Rostfunk"; ValueData: """{app}\rostfunk.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\rostfunk.exe"; Description: "Launch Rostfunk"; Flags: nowait postinstall skipifsilent

[Messages]
english.WelcomeLabel1=Rostfunk Setup
german.WelcomeLabel1=Rostfunk Setup
english.WelcomeLabel2=Welcome to the Rostfunk installer (v0.2.0).%n%nLightweight AirPlay-compatible screen mirroring receiver for Windows using Direct3D 11 and Media Foundation.
german.WelcomeLabel2=Willkommen beim Rostfunk-Installer (v0.2.0).%n%nLeichtgewichtiger AirPlay-kompatibler Bildschirmspiegelungs-Empfänger für Windows mit Direct3D 11 und Media Foundation.
english.WizardSelectDir=Install Location
german.WizardSelectDir=Installationsort
english.SelectDirDesc=Choose where Rostfunk should be installed.
german.SelectDirDesc=Wählen Sie, wohin Rostfunk installiert werden soll.

[Code]
procedure UpdateAutoInstallSetting;
var
  ConfigDir, ConfigPath, Value: String;
  Lines: TArrayOfString;
  I, Count: Integer;
  Found: Boolean;
  Line: String;
begin
  if WizardIsTaskSelected('autoupdate') then
    Value := 'auto_install_updates=true'
  else
    Value := 'auto_install_updates=false';
  ConfigDir := ExpandConstant('{userappdata}\Rostfunk');
  ConfigPath := ConfigDir + '\config.ini';
  if not ForceDirectories(ConfigDir) then
    Exit;
  if not FileExists(ConfigPath) then
  begin
    SetArrayLength(Lines, 1);
    Lines[0] := Value;
    SaveStringsToFile(ConfigPath, Lines, False);
    Exit;
  end;
  if not LoadStringsFromFile(ConfigPath, Lines) then
    Exit;
  Found := False;
  Count := GetArrayLength(Lines);
  for I := 0 to Count - 1 do
  begin
    Line := Trim(Lines[I]);
    if CompareText(Copy(Line, 1, Length('auto_install_updates=')), 'auto_install_updates=') = 0 then
    begin
      Lines[I] := Value;
      Found := True;
    end;
  end;
  if not Found then
  begin
    SetArrayLength(Lines, Count + 1);
    Lines[Count] := Value;
  end;
  SaveStringsToFile(ConfigPath, Lines, False);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    UpdateAutoInstallSetting;
end;

procedure InitializeWizard;
begin
  WizardForm.WelcomeLabel1.Left := ScaleX(38);
  WizardForm.WelcomeLabel2.Left := ScaleX(38);
  WizardForm.WelcomeLabel2.Width := WizardForm.WelcomeLabel2.Width - ScaleX(38);
  WizardForm.FinishedLabel.Left := ScaleX(38);
  WizardForm.FinishedLabel.Width := WizardForm.FinishedLabel.Width - ScaleX(38);
end;
