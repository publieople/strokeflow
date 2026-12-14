; strokeflow GPUI 候选版安装包（Inno Setup 6）。
; 安装目标目录里放两个文件：strokeflow.exe（常驻/托盘）与 strokeflow-gpui.exe（GPUI 设置）。
; 构建：cargo build --release -p strokeflow-win -p strokeflow-settings-gpui
; 编译：ISCC.exe /DMyAppVersion=0.1.0 strokeflow-gpui.iss

#ifndef MyAppVersion
#define MyAppVersion "0.1.0"
#endif

#define MyAppName "strokeflow"
#define MyAppExeName "strokeflow.exe"
#define MySettingsExeName "strokeflow-gpui.exe"

[Setup]
AppId={{7B5B8C52-4C1E-4A30-9D9F-29A5D6B751A2}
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
Source: "..\USAGE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Comment: "常驻手势引擎与托盘"
Name: "{group}\{#MyAppName} 设置"; Filename: "{app}\{#MySettingsExeName}"; Parameters: "--settings"; WorkingDir: "{app}"; Comment: "GPUI 设置窗口"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: dirifempty; Name: "{app}"
