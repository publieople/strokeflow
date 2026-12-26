; strokeflow GPUI 候选版安装包（Inno Setup 6）。
; 安装常驻程序、GPUI 设置、CLI 和 skills/strokeflow。
; 构建：cargo build --release -p strokeflow-win -p strokeflow-settings-gpui -p strokeflow-cli
; 编译：ISCC.exe /DMyAppVersion=0.2.1 strokeflow-gpui.iss
; 与旧版单 exe 安装器共用同一个 AppId，装过旧版的机器可以直接升级覆盖，卸载项不会出现两条。

#ifndef MyAppVersion
#define MyAppVersion "0.2.1"
#endif

#define MyAppName "strokeflow"
#define MyAppExeName "strokeflow.exe"
#define MySettingsExeName "strokeflow-gpui.exe"

[Setup]
AppId={{01A2602B-E786-748E-9836-13D30FD66AAD}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppName}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=strokeflow-gpui-setup-v{#MyAppVersion}-x64
SetupIconFile=..\strokeflow-win\icons\strokeflow.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=yes

[Files]
Source: "..\target\release\strokeflow-win.exe"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
Source: "..\target\release\strokeflow-gpui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\strokeflow-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\skills\strokeflow\*"; DestDir: "{app}\skills\strokeflow"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\USAGE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; 升级时清掉原生化之前那套双 exe 留下的文件，只删这两个具体文件，不做递归删除。
Type: files; Name: "{app}\strokeflow-win.exe"
Type: files; Name: "{app}\strokeflow-settings.exe"

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Comment: "常驻手势引擎与托盘"
Name: "{group}\{#MyAppName} 设置"; Filename: "{app}\{#MySettingsExeName}"; Parameters: "--settings"; WorkingDir: "{app}"; Comment: "GPUI 设置窗口"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: dirifempty; Name: "{app}"
