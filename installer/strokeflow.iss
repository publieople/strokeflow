; strokeflow Windows 安装包（Inno Setup 6）。
;
; 只安装一个应用程序：target\release\strokeflow.exe。
; 同一个文件有两种用法：
;   strokeflow.exe              常驻手势引擎（托盘 + 全局手势）
;   strokeflow.exe --settings   打开设置窗口
;
; 构建（先构建再编译安装包）：
;   cargo build --release -p strokeflow-settings-iced --bin strokeflow
;
; 编译安装包（本机 ISCC 6.7.3 装在用户目录）：
;   & "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DMyAppVersion=0.1.0 strokeflow.iss
; CI 用机器级安装，路径是：
;   & "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=0.1.0 strokeflow.iss
;
; 版本号默认 0.1.0，CI 用 /DMyAppVersion= 覆盖。
;
; 开机自启只由程序里的「设置 → 选项 → 开机自动运行」负责：程序启动时按配置同步
; HKCU\...\Run 下的 strokeflow 项。装机程序不写启动项，免得装完一启动就被程序
; 按配置清掉，两处开关打架。
;
; 用户配置在 %APPDATA%\strokeflow，装机与卸载都不碰。

#ifndef MyAppVersion
#define MyAppVersion "0.1.0"
#endif

#define MyAppName "strokeflow"
#define MyAppExeName "strokeflow.exe"
#define MySettingsArgs "--settings"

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
OutputBaseFilename=strokeflow-setup-v{#MyAppVersion}-x64
SetupIconFile=..\strokeflow-win\icons\strokeflow.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; 升级时旧版本可能还开着：关掉再换新，装完自动拉起来。
CloseApplications=yes
RestartApplications=yes

[Files]
; 只有一个应用程序：单文件，常驻与设置共用它。
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\USAGE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; 升级时清掉原生化之前那套双 exe，只删这两个具体文件，不做递归删除。
Type: files; Name: "{app}\strokeflow-win.exe"
Type: files; Name: "{app}\strokeflow-settings.exe"

[Icons]
; 开始菜单保留两个入口，指的是同一个文件。
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Comment: "常驻手势引擎"
Name: "{group}\{#MyAppName} 设置"; Filename: "{app}\{#MyAppExeName}"; Parameters: "{#MySettingsArgs}"; WorkingDir: "{app}"; Comment: "打开设置窗口"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; 只在安装目录空了之后才删目录本身：不做递归删除，用户自己放进去的文件一律保留。
; %APPDATA%\strokeflow 里的配置留着，卸载不碰用户的手势规则。
Type: dirifempty; Name: "{app}"