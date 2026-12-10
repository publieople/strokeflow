; strokeflow Windows 安装包（Inno Setup 6）。
; 先完成 release 构建（cargo build --workspace --release，或跑 scripts/package-portable.ps1），
; 再在 installer 目录下编译：
;   & "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=0.1.0 strokeflow.iss
; 版本号默认 0.1.0，CI 用 /DMyAppVersion= 覆盖。

#ifndef MyAppVersion
#define MyAppVersion "0.1.0"
#endif

#define MyAppName "strokeflow"
#define MyAppExeName "strokeflow-win.exe"
#define MySettingsExeName "strokeflow-settings.exe"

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
SetupIconFile=..\strokeflow-settings\icons\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "autostart"; Description: "开机自动启动 strokeflow"; GroupDescription: "附加任务："; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\{#MySettingsExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\USAGE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"

[Registry]
; 开机启动项。程序里「设置 → 选项 → 开机自动运行」是启动项的唯一依据：
; 开关是关的时候，程序启动会把它清掉。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "strokeflow"; ValueData: """{app}\{#MyAppExeName}"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; 只删安装目录；%APPDATA%\strokeflow 里的配置留着，卸载不碰用户的手势规则。
Type: filesandordirs; Name: "{app}"
