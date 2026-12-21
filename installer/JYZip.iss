; JYZip 安装包脚本（Inno Setup 6）
; 产物：dist\JYZip-Setup-1.0.0.exe
;
; 设计要点：
;  - 固定安装到 %LOCALAPPDATA%\Programs\JYZip（Inno 的 {userpf} 正好是这个目录），
;    与 jyzip.exe --install 的安装位置、右键菜单注册逻辑完全一致，不重复实现注册表逻辑；
;  - PrivilegesRequired=lowest，全程不需要管理员权限；
;  - 安装后调用 jyzip.exe --install-silent 注册右键菜单；
;  - 卸载时先调用 --uninstall-silent 清注册表，再由 Inno 删除整个安装目录。

#define MyAppName "JYZip"
#define MyAppVersion "1.0.0"
#define MyAppPublisher "星言"
#define MyAppURL "https://github.com/2306345203YH/JYlite"
#define MyAppExeName "jyzip.exe"

[Setup]
AppId={{B6A4C3D2-91E7-4F8A-B2C5-3D9E8F7A6B55}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={userpf}\{#MyAppName}
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=JYZip-Setup-{#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
LicenseFile=LICENSE.txt
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\dist\jyzip.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\jyzip_sfx.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\jyzip_menu.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\jyzip-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#MyAppName}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "JYZip 分卷压缩"
Name: "{userprograms}\{#MyAppName}\卸载 {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{userdesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Parameters: "--install-silent"; StatusMsg: "正在注册右键菜单…"; Flags: runhidden waituntilterminated

[UninstallRun]
Filename: "{app}\{#MyAppExeName}"; Parameters: "--uninstall-silent"; RunOnceId: "RemoveJYZipRegistry"; Flags: runhidden waituntilterminated

[UninstallDelete]
; 让 Inno 清掉 --uninstall-silent 可能留下的 .del 残留与整个目录
Type: filesandordirs; Name: "{app}"

[Code]
procedure RestartExplorer();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM explorer.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(800);
  Exec(ExpandConstant('{win}\explorer.exe'), '', '', SW_SHOW, ewNoWait, ResultCode);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  // 安装完成后再问要不要重启资源管理器，让新的右键菜单 DLL 生效。
  // 静默安装不打扰用户。
  if (CurStep = ssPostInstall) and (not WizardSilent) then
  begin
    if MsgBox('JYZip 已安装，右键菜单已注册。' + #13#10 + #13#10 +
              '是否立即重启资源管理器以激活右键菜单？（桌面和任务栏会短暂消失后自动恢复）',
              mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      RestartExplorer();
  end;
end;
