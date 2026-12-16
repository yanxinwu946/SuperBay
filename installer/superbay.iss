; SuperBay 安装包。构建前先 cargo build --release；
; 版本由 CI 通过 /DAppVersion=<x.y.z> 传入，本地构建缺省读 0.0.0。

#define AppName "SuperBay"
#define AppExe "superbay.exe"

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6B0F3E2A-9D4C-4E7B-9A31-5C8F2D7E4A10}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Yanxinwu946
AppPublisherURL=https://github.com/yanxinwu946/SuperBay
AppSupportURL=https://github.com/yanxinwu946/SuperBay/issues
AppUpdatesURL=https://github.com/yanxinwu946/SuperBay/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=SuperBay-{#AppVersion}-setup
SetupIconFile=..\assets\superbay.ico
UninstallDisplayIcon={app}\{#AppExe}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务:"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\卸载 {#AppName}"; Filename: "{uninstallexe}"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "启动 {#AppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; 更新缓存可安全删除，不碰用户配置与数据库。
Type: filesandordirs; Name: "{localappdata}\SuperBay\updates"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\SuperBay');
    if DirExists(DataDir) then
    begin
      if MsgBox('是否同时删除 SuperBay 的本地数据？' + #13#10 +
                '包括配置、数据库与迁移备份，删除后无法恢复。',
                mbConfirmation, MB_YESNO) = IDYES then
        DelTree(DataDir, True, True, True);
    end;
  end;
end;
