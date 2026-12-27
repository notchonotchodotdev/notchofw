; The Windows installer of notcho (spec §22, ADR 0025), for Inno Setup 7. It installs for the user
; alone, so it needs no administrator: the app under %LOCALAPPDATA%\Programs\notcho, a Start menu
; entry, and .notchoplugin files opening with notcho. Uninstalling removes only those, so the user's
; plugins, settings and logs in %LOCALAPPDATA%\notcho stay. The release workflow compiles it:
;   ISCC /DAppVersion=<version> /DSource=<folder> /O<out folder> installer.iss
; where <folder> holds notcho.exe, LICENSE-MIT, LICENSE-APACHE, THIRD_PARTY_NOTICES and
; Plugins\focus.notchoplugin (hosts/pack-focus.sh), the Focus notcho offers once the user is onboarded.
;
; An update is this installer of the newer version, run over the installed one: the same AppId
; replaces it in place, closing a running notcho first. The updater (1.1) runs it with
;   /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LAUNCH
; and /LAUNCH starts notcho again once it is done.

#ifndef AppVersion
  #error Pass /DAppVersion=<version>
#endif
#ifndef Source
  #error Pass /DSource=<folder holding notcho.exe and the notices>
#endif
; Windows' four-number file version: the release's numbers without a prerelease (1.1.0-rc.1 is 1.1.0).
#define FileVersion Copy(AppVersion, 1, Pos("-", AppVersion + "-") - 1)

[Setup]
; Never change it: Windows knows the installed app by it, and an update replaces that app.
AppId={{E445FB9F-070B-4B69-B3C8-734344094B07}
AppName=notcho
AppVersion={#AppVersion}
AppVerName=notcho {#AppVersion}
AppPublisher=notcho
VersionInfoVersion={#FileVersion}
DefaultDirName={autopf}\notcho
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
; Windows 11 (ADR 0025), x64.
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\notcho.exe
UninstallDisplayName=notcho
OutputBaseFilename=notcho-{#AppVersion}-setup
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Files]
Source: "{#Source}\notcho.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\THIRD_PARTY_NOTICES"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\Plugins\focus.notchoplugin"; DestDir: "{app}\Plugins"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\notcho"; Filename: "{app}\notcho.exe"

[Registry]
; A .notchoplugin opens with notcho, which installs it (spec §12.3); a second launch hands it to the
; running app (ADR 0025).
Root: HKA; Subkey: "Software\Classes\.notchoplugin"; ValueType: string; ValueName: ""; ValueData: "notcho.plugin"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.notchoplugin\OpenWithProgids"; ValueType: string; ValueName: "notcho.plugin"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\notcho.plugin"; ValueType: string; ValueName: ""; ValueData: "notcho plugin"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\notcho.plugin\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\notcho.exe,0"
Root: HKA; Subkey: "Software\Classes\notcho.plugin\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\notcho.exe"" ""%1"""

[Run]
Filename: "{app}\notcho.exe"; Description: "{cm:LaunchProgram,notcho}"; Flags: nowait postinstall; Check: ShouldLaunch

[Code]
{ Whether the command line holds Name, in any case. }
function HasParam(Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), Name) = 0 then
      Result := True;
end;

{ An install the user watches offers to start notcho; a silent one (an update, or a script's) starts
  it only with /LAUNCH. }
function ShouldLaunch: Boolean;
begin
  Result := not WizardSilent or HasParam('/LAUNCH');
end;
