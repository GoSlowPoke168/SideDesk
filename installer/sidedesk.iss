; Per-user installer for SideDesk. Built by installer\build.ps1. /DTest makes a separate copy that leaves the real SideDesk alone.
#if Ver < EncodeVer(6, 7, 0)
  #error Inno Setup 6.7 or newer is needed.
#endif
#define AppVersion GetFileProductVersion("..\publish\SideDesk.exe")
#ifdef Test
  #define AppName "SideDesk Test"
  #define AppId "{{9B1C1B0E-5B0B-4E0C-9C55-2C0B5B1D7A10}"
  #define DirName "SideDeskTest"
  #define SetupName "SideDesk-Test-Setup"
#else
  #define AppName "SideDesk"
  #define AppId "{{0E4F6B0F-6C5C-4B0A-8D0E-6D1F0B8A53C2}"
  #define DirName "SideDesk"
  #define SetupName "SideDesk-Setup"
#endif

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=SideDesk
AppPublisherURL=https://github.com/GoSlowPoke168/SideDesk
; Connected AI tools point to this folder, so there is no choice.
DefaultDirName={localappdata}\Programs\{#DirName}
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableReadyPage=yes
PrivilegesRequired=lowest
; SideDesk would inherit this from Setup and crash at folder links. It only protects setups that run as administrator.
RedirectionGuard=no
CloseApplications=no
MinVersion=10.0.22000
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename={#SetupName}
SetupIconFile=..\src\SideDesk\Assets\SideDesk.ico
UninstallDisplayIcon={app}\SideDesk.exe
UninstallDisplayName={#AppName}
WizardStyle=modern dynamic windows11
WizardImageFile=panel.png
WizardImageFileDynamicDark=panel-dark.png
WizardSmallImageFile=logo.png
WizardSmallImageFileDynamicDark=logo.png
#ifdef Test
Compression=zip/1
#else
Compression=lzma2/max
SolidCompression=yes
; The two parts bring the same .NET files; this is large enough to store them once.
LZMADictionarySize=262144
LZMAUseSeparateProcess=yes
#endif

[Messages]
WelcomeLabel1=Install [name]
WelcomeLabel2=SideDesk gives your AI agents desktops of their own on this PC, so they can open apps, click and type while you keep using your screen.%n%nIt installs for your account only and needs no administrator.%n%nIf SideDesk is already here, it is updated. Your settings and connected AI tools stay.
FinishedHeadingLabel=[name] is ready
FinishedLabel=You find it in the Start menu.%n%nNext, turn on a desktop and connect your AI tools in SideDesk.
FinishedLabelNoIcons=You find it in the Start menu.%n%nNext, turn on a desktop and connect your AI tools in SideDesk.
ClickNext=
ClickFinish=
ConfirmUninstall=

[Files]
Source: "..\publish\*"; DestDir: "{app}"; Excludes: "*.pdb"; Flags: ignoreversion recursesubdirs createallsubdirs; BeforeInstall: SetAside
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\COPYRIGHT.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
Type: files; Name: "{app}\*.old"
Type: files; Name: "{app}\engine\*.old"

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\SideDesk.exe"

[Run]
Filename: "{app}\SideDesk.exe"; Description: "Open SideDesk"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
function OpenProcess(Access: DWORD; Inherit: BOOL; Id: DWORD): THandle; external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: DWORD): DWORD; external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL; external 'CloseHandle@kernel32.dll stdcall';

function Cli: String;
begin
  Result := ExpandConstant('{app}\engine\SideDeskCli.exe');
end;

// True when the program is not there or did what it was asked.
function Ask(Exe, Parameters: String): Boolean;
var
  Code: Integer;
begin
  Result := not FileExists(Exe) or (Exec(Exe, Parameters, '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0));
end;

// True when it answers that something is still open. A damaged copy that can't start may not stand in the way of its repair.
function Refuses(Exe, Parameters: String): Boolean;
var
  Code: Integer;
begin
  Result := FileExists(Exe) and Exec(Exe, Parameters, '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 1);
end;

// SideDesk's own update passes its process id, so that its files are replaced only after it has gone.
procedure WaitForSideDesk;
var
  Process: THandle;
begin
  Process := OpenProcess($00100000, False, StrToIntDef(ExpandConstant('{param:WAITPID|0}'), 0));
  if Process <> 0 then begin
    WaitForSingleObject(Process, 20000);
    CloseHandle(Process);
  end;
end;

// Closes SideDesk and turns every desktop off. Returns what went wrong.
function StopSideDesk: String;
begin
  Result := '';
#ifndef Test
  if Refuses(ExpandConstant('{app}\SideDesk.exe'), '--quit') then
    Result := 'SideDesk is still open. Close it, then try again.'
  else if Refuses(Cli, 'down all') then
    Result := 'A SideDesk desktop is still on. Turn it off in SideDesk, then try again.';
#endif
end;

function DesktopsOn: Boolean;
var
  Code, I: Integer;
  Output: TExecOutput;
begin
  Result := False;
#ifndef Test
  if FileExists(Cli) and ExecAndCaptureOutput(Cli, 'status', '', SW_HIDE, ewWaitUntilTerminated, Code, Output) then
    for I := 0 to GetArrayLength(Output.StdOut) - 1 do
      if (Pos('"hostAlive":true', Output.StdOut[I]) > 0) or (Pos('"ready":true', Output.StdOut[I]) > 0) then
        Result := True;
#endif
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := (CurPageID <> wpWelcome) or WizardSilent or not DesktopsOn or
    (MsgBox('SideDesk''s desktops are on. Installing turns them off and closes every app open there. Work that isn''t saved is lost.' + #13#10#13#10 + 'Go on?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpWelcome then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  WaitForSideDesk;
  Result := StopSideDesk;
end;

// Chats that are open keep SideDeskCli and its libraries in use. Windows lets such a file be renamed, not replaced.
procedure SetAside;
var
  Name: String;
  Stream: TFileStream;
begin
  Name := ExpandConstant(CurrentFilename);
  if not FileExists(Name) then
    Exit;
  try
    Stream := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
    Stream.Free;
  except
    RenameFile(Name, Name + '.' + GetDateTimeString('yyyymmddhhnnss', #0, #0) + '.old');
  end;
end;

procedure DeinitializeSetup;
var
  Code: Integer;
begin
  if ExpandConstant('{param:RELAUNCH|0}') <> '0' then
    try
      Exec(ExpandConstant('{app}\SideDesk.exe'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
    except
    end;
end;

// ---- uninstall ----

// One question with its choices. The answer runs the uninstaller again without Inno's own questions.
procedure AskUninstall;
var
  Form: TSetupForm;
  Title, Text: TNewStaticText;
  Data, Setting: TNewCheckBox;
  Remove, Keep: TNewButton;
  Code, Bottom: Integer;
begin
  Form := CreateCustomForm(ScaleX(440), ScaleY(228), False, True);
  try
    Form.Caption := 'Uninstall {#AppName}';
    Title := TNewStaticText.Create(Form);
    Title.Parent := Form;
    Title.Left := ScaleX(20);
    Title.Top := ScaleY(18);
    Title.Font.Style := [fsBold];
    Title.Caption := 'Remove {#AppName} from this PC?';
    Text := TNewStaticText.Create(Form);
    Text.Parent := Form;
    Text.Left := Title.Left;
    Text.Top := ScaleY(42);
    Text.Width := Form.ClientWidth - ScaleX(40);
    Text.AutoSize := False;
    Text.WordWrap := True;
    Text.Caption := 'Its desktops turn off and the apps open there close. Your AI tools are disconnected from it; where SideDesk changed a settings file itself, a copy from before (.bak-sidedesk) stays next to it. Your own files and your Linux systems stay.';
    Text.AdjustHeight;
    Bottom := Text.Top + Text.Height + ScaleY(14);
    Data := TNewCheckBox.Create(Form);
    Data.Parent := Form;
    Data.Left := Title.Left;
    Data.Top := Bottom;
    Data.Width := Text.Width;
    Data.Height := ScaleY(20);
    Data.Caption := 'Also delete my SideDesk settings and lists';
    Setting := TNewCheckBox.Create(Form);
    Setting.Parent := Form;
    Setting.Left := Title.Left;
    Setting.Top := Data.Top + ScaleY(26);
    Setting.Width := Text.Width;
    Setting.Height := ScaleY(20);
    Setting.Caption := 'Also turn off the Windows setting it needed (asks for an administrator)';
    Keep := TNewButton.Create(Form);
    Keep.Parent := Form;
    Keep.Caption := 'Cancel';
    Keep.ModalResult := mrCancel;
    Keep.Cancel := True;
    Remove := TNewButton.Create(Form);
    Remove.Parent := Form;
    Remove.Caption := 'Uninstall';
    Remove.ModalResult := mrOk;
    Remove.Width := Form.CalculateButtonWidth([Remove.Caption, Keep.Caption]);
    Keep.Width := Remove.Width;
    Remove.Height := ScaleY(25);
    Keep.Height := Remove.Height;
    Form.ClientHeight := Setting.Top + Setting.Height + ScaleY(20) + Remove.Height + ScaleY(16);
    Keep.Left := Form.ClientWidth - Keep.Width - ScaleX(20);
    Remove.Left := Keep.Left - Remove.Width - ScaleX(8);
    Remove.Top := Form.ClientHeight - Remove.Height - ScaleY(16);
    Keep.Top := Remove.Top;
    Form.ActiveControl := Keep;
    if Form.ShowModal() = mrOk then
      Exec(ExpandConstant('{uninstallexe}'), '/SILENT /DELETEDATA=' + IntToStr(Ord(Data.Checked)) + ' /CHILDSESSIONS=' + IntToStr(Ord(Setting.Checked)), '', SW_SHOW, ewNoWait, Code);
  finally
    Form.Free();
  end;
end;

function InitializeUninstall(): Boolean;
var
  Problem: String;
  Code: Integer;
begin
  Result := UninstallSilent;
  if not Result then begin
    AskUninstall;
    Exit;
  end;
  Problem := StopSideDesk;
  if Problem <> '' then begin
    SuppressibleMsgBox('Nothing was removed. ' + Problem, mbError, MB_OK, IDOK);
    Result := False;
    Exit;
  end;
#ifndef Test
  if not Ask(Cli, 'disconnect all') then
    SuppressibleMsgBox('Some AI tools still have SideDesk in their settings. Remove the entry "sidedesk" there yourself.', mbInformation, MB_OK, IDOK);
  Ask(ExpandConstant('{app}\SideDesk.exe'), '--forget');
  if ExpandConstant('{param:CHILDSESSIONS|0}') = '1' then
    ShellExec('runas', Cli, 'disable', '', SW_HIDE, ewWaitUntilTerminated, Code);
#endif
  Ask(Cli, 'end-helpers');
end;

// Windows' name for the Linux that SideDesk can set up. It may hold files of the user.
function HasOwnLinux: Boolean;
var
  Names: TArrayOfString;
  I: Integer;
  Name: String;
begin
  Result := False;
  if RegGetSubkeyNames(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Lxss', Names) then
    for I := 0 to GetArrayLength(Names) - 1 do
      if RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Lxss\' + Names[I], 'DistributionName', Name) and (Name = 'SideDesk') then
        Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
#ifndef Test
  if CurUninstallStep <> usPostUninstall then
    Exit;
  Data := ExpandConstant('{localappdata}\SideDesk');
  // The stored Windows password goes in any case.
  DeleteFile(Data + '\signin.dat');
  DeleteFile(Data + '\signin.txt');
  if ExpandConstant('{param:DELETEDATA|0}') = '1' then
    DelTree(Data, True, True, True);
  if HasOwnLinux then
    SuppressibleMsgBox('The Linux called "SideDesk" is still in WSL, because it may hold your files. To delete it with everything in it, run this in a terminal:' + #13#10#13#10 + 'wsl --unregister SideDesk', mbInformation, MB_OK, IDOK);
#endif
end;
