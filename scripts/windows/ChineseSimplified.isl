; Inno Setup 7.1+ Simplified Chinese Custom Message Overlay
; Layered over official compiler:Languages\ChineseSimplified.isl (UTF-8 with BOM, Unicode code page).
; Note: Inno Setup 7 forbids preprocessor directives (#include / {#...}) inside .isl files;
; use [name], [name/ver], and %1 placeholders for white-label OEM safety.

[LangOptions]
LanguageName=<7B80><4F53><4E2D><6587>
LanguageID=$0804
LanguageCodePage=0

[Messages]
WelcomeLabel2=将在您的计算机上安装 [name/ver]（用户级免管理员安装）。%n%n建议您在继续安装前关闭正在运行的 [name] 实例。
FinishedLabel=安装程序已在您的计算机上完成了 [name] 的安装。您可以通过桌面图标、开始菜单或终端命令行启动应用程序。
ConfirmUninstall=您确实要完全移除 %1 及其所有组件吗？（您的项目代码和会话记录将被完整保留。）

[CustomMessages]
PathIntegrationGroup=系统与终端集成：
AddToPath=添加到用户环境变量 PATH（支持在终端直接运行 %1）(&P)
RegisterAgentConfig=注册 %1:// 协议链接（可选）(&A)
CoreutilsInitStatus=正在初始化内置 Microsoft Coreutils 工具集...
