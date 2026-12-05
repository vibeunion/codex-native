; Inno Setup 6 Simplified Chinese Language Overlay
; Layered over compiler:Default.isl so any unmentioned key falls back cleanly.

[LangOptions]
LanguageName=简体中文
LanguageID=$0804
LanguageCodePage=936

[Messages]
SetupAppTitle=安装
SetupWindowTitle=安装 - %1
UninstallAppTitle=卸载
UninstallAppFullTitle=%1 卸载

ButtonBack=< 上一步(&B)
ButtonNext=下一步(&N) >
ButtonInstall=安装(&I)
ButtonFinish=完成(&F)
ButtonCancel=取消
ButtonBrowse=浏览(&R)...

WelcomeLabel1=欢迎使用 [name] 安装向导
WelcomeLabel2=将在您的计算机上安装 [name/ver]（用户级免管理员安装）。%n%n建议您在继续安装前关闭正在运行的 Codex Native 实例。
ClickNext=单击“下一步”继续，或单击“取消”退出安装向导。

WizardSelectDir=选择目标位置
SelectDirDesc=您想将 [name] 安装到什么位置？
SelectDirLabel3=安装程序将把 [name] 安装到下列文件夹中。
SelectDirBrowseLabel=若要继续，请单击“下一步”。如果您想选择其他文件夹，请单击“浏览”。
DiskSpaceMBLabel=至少需要 [mb] MB 的可用磁盘空间。

WizardSelectTasks=选择附加任务
SelectTasksDesc=您想执行哪些附加任务？
SelectTasksLabel2=请选择在安装 [name] 期间要执行的附加任务，然后单击“下一步”。

WizardReady=准备安装
ReadyLabel1=安装程序现已准备就绪，可以在您的计算机上安装 [name]。
ReadyLabel2a=单击“安装”继续此安装过程；如果您想检查或更改任何设置，请单击“上一步”。
ReadyLabel2b=单击“安装”继续此安装过程。
ReadyMemoDir=目标位置：
ReadyMemoTasks=附加任务：

WizardPreparing=正在准备安装
PreparingDesc=安装程序正准备在您的计算机上安装 [name]。

WizardInstalling=正在安装
InstallingLabel=正在您的计算机上安装 [name]，请稍候。
StatusExtractFiles=正在解压缩并部署文件...
StatusCreateIcons=正在创建快捷方式...
StatusRunProgram=正在完成安装配置...

FinishedHeadingLabel=[name] 安装向导已完成
FinishedLabelNoIcons=安装程序已在您的计算机上完成了 [name] 的安装。
FinishedLabel=安装程序已在您的计算机上完成了 [name] 的安装。您可以通过桌面图标、开始菜单或在终端输入 codex-native 启动应用程序。
ClickFinish=单击“完成”退出安装向导。

ConfirmUninstall=您确实要完全移除 %1 及其所有组件吗？（您的项目代码和会话记录将被完整保留。）
UninstallStatusLabel=正在从您的计算机中移除 %1，请稍候...
UninstalledAll=%1 已成功从您的计算机中移除。

ExitSetupTitle=退出安装
ExitSetupMessage=安装尚未完成。如果现在退出，将不会安装该程序。%n%n您可以稍后再次运行安装程序完成安装。%n%n要退出安装吗？

[CustomMessages]
AdditionalIcons=附加快捷方式：
CreateDesktopIcon=创建桌面快捷方式(&D)
LaunchProgram=立即启动 %1
PathIntegrationGroup=系统与终端集成：
AddToPath=添加到用户环境变量 PATH（支持在终端直接运行 codex-native）(&P)
RegisterAgentConfig=注册 agentconfig:// 协议链接（可选）(&A)
CoreutilsInitStatus=正在初始化内置 Microsoft Coreutils 工具集...
