; Flexdrum installer (Inno Setup 7). Built by tools/release/windows.ps1, which passes:
;   /DAppVersion=0.2.0 /DArch=x64|arm64 /DSourceDir=<folder with flexdrum.exe, flexctl.exe, flexdrum-host.exe, WinSparkle.dll>
; WinSparkle runs this installer for updates with the arguments in the appcast
; (sparkle:installerArguments, see tools/release/appcast.py). The AppId must never change, or
; updates install side by side.

#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef Arch
  #define Arch "x64"
#endif

[Setup]
; Tell Explorer that the 3F associations below changed.
ChangesAssociations=yes
AppId={{6C3B9A52-0E2D-4F7B-9E57-6B2E1F0D8A41}
AppName=Flexdrum
AppVersion={#AppVersion}
AppVerName=Flexdrum {#AppVersion}
AppPublisher=Flexdrum
AppPublisherURL=https://github.com/narrowstacks/flexdrum
DefaultDirName={autopf}\Flexdrum
DefaultGroupName=Flexdrum
DisableProgramGroupPage=yes
; Per-user by default (no admin prompt, so WinSparkle updates run unattended); the user can pick
; all users on the first install.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0.17763
OutputBaseFilename=Flexdrum-{#AppVersion}-windows-{#Arch}-setup
OutputDir=..\..\dist
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\LICENSE
UninstallDisplayIcon={app}\flexdrum.exe
SetupIconFile=..\icons\flexdrum.ico
; Close a running Flexdrum before replacing it (WinSparkle has already asked it to quit).
CloseApplications=yes
RestartApplications=no
#ifdef Sign
; windows.ps1 passes /DSign and the "flexdrum" sign tool (tools\release\sign.ps1) when signing is
; set up. Inno Setup then signs the setup and the uninstaller it writes (unins000.exe), so
; Windows shows the publisher when Flexdrum is removed.
SignTool=flexdrum
SignedUninstaller=yes
#endif

[Files]
Source: "{#SourceDir}\flexdrum.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\flexctl.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\flexdrum-host.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\WinSparkle.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "..\..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"
Source: "{#SourceDir}\WinSparkle-LICENSE.txt"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\Flexdrum"; Filename: "{app}\flexdrum.exe"
Name: "{autodesktop}\Flexdrum"; Filename: "{app}\flexdrum.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Registry]
; Offer Flexdrum in Open With for 3F scans (.3f, .fff) without taking the default from FlexColor.
Root: HKA; Subkey: "Software\Classes\Applications\flexdrum.exe\SupportedTypes"; ValueType: string; ValueName: ".3f"; ValueData: ""; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\flexdrum.exe\SupportedTypes"; ValueType: string; ValueName: ".fff"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\flexdrum.exe\shell\open\command"; ValueType: string; ValueData: """{app}\flexdrum.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.3f\OpenWithProgids"; ValueType: string; ValueName: "Flexdrum.Scan"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.fff\OpenWithProgids"; ValueType: string; ValueName: "Flexdrum.Scan"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Flexdrum.Scan"; ValueType: string; ValueData: "3F scan"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Flexdrum.Scan\shell\open\command"; ValueType: string; ValueData: """{app}\flexdrum.exe"" ""%1"""
; Capabilities: Flexdrum gets its own page in Settings > Default apps, which Settings > Output >
; Open .fff and .3f opens (Windows lets only the user set a default; see src/platform/windows.rs).
Root: HKA; Subkey: "Software\Flexdrum"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Flexdrum\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Flexdrum"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Flexdrum\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Scanning and film conversion for Flextight scanners"
Root: HKA; Subkey: "Software\Flexdrum\Capabilities\FileAssociations"; ValueType: string; ValueName: ".3f"; ValueData: "Flexdrum.Scan"
Root: HKA; Subkey: "Software\Flexdrum\Capabilities\FileAssociations"; ValueType: string; ValueName: ".fff"; ValueData: "Flexdrum.Scan"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Flexdrum"; ValueData: "Software\Flexdrum\Capabilities"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\flexdrum.exe"; Description: "{cm:LaunchProgram,Flexdrum}"; Flags: nowait postinstall skipifsilent
; Share this scanner (or the flexctl service) starts again when PrepareToInstall ended it. Without
; that, this ends at once.
Filename: "{app}\flexdrum-host.exe"; Parameters: "--after-update"; Flags: nowait runasoriginaluser

[UninstallRun]
; Ends the program that shares the scanner, and removes what starts it at login.
Filename: "{app}\flexdrum-host.exe"; Parameters: "--uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "StopHost"

[Code]
var
  HostStopped: Boolean;

// Windows cannot replace a program that runs. The program that shares the scanner ends here, but
// not when that loses a scan (its exit code 2): then the setup stops, and nothing has changed.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Host: String;
  ResultCode: Integer;
begin
  Result := '';
  Host := ExpandConstant('{app}\flexdrum-host.exe');
  if FileExists(Host) then
    if ExecAsOriginalUser(Host, '--stop-for-update', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
      if ResultCode = 2 then
        Result := 'This computer shares its scanner, and a scan runs or waits for its computer. Install Flexdrum when that computer has the scan.'
      else
        HostStopped := True;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  // The [Run] section starts the program again from here on.
  if CurStep = ssPostInstall then
    HostStopped := False;
end;

// A setup that was canceled or that failed: the scanner is shared again.
procedure DeinitializeSetup();
var
  ResultCode: Integer;
begin
  if HostStopped then
    ExecAsOriginalUser(ExpandConstant('{app}\flexdrum-host.exe'), '--after-update', '', SW_HIDE, ewNoWait, ResultCode);
end;
