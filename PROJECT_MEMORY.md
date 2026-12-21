# 项目持久记忆 Project Memory

> 本文件由 dsh-memoir 插件维护：记录本项目历次会话的工作归纳、经验教训与行动指南，
> 作为未来 AGENTS 接手本项目时的行动指南；它是人类可读的投影，不是 system prompt 的完整注入内容。
> 新会话只注入有界的 Hot Memory，完整历史通过 memoir_read 按需检索。

## 工作记录 Work Log

- [2026-12-04 20:18] [工作记录] JYZip 分卷包跨机解压实测方法与通过场景 — 在 E:\JYYS\jyzip 上以「移走安装目录 + --auto/--info 命令行 + GUI 进程验证 + 哈希比对」的方式，实测了分卷自解压包的跨机可解压性，结论为「可用但需加固」。

已验证通过：8 分卷 AES-256 加密包正确密码解压成功，3 个文件 SHA-256 一致；单卷包独立自足；缺卷返回 MISSING/exit 2，截断返回 CORRUPT/exit 2；加密包内容损坏返回 Invalid authentication code/exit 1；Windows 自带 tar 与 .NET ZipFile 可读取拼接还原的标准 ZIP。

环境事实（非完成项）：本机 Windows 10 19045 + VC++ 2015-2022 x64，Defender 实时保护关闭，未装 7-Zip/WinRAR。测试用 dist/jyzip-cli.exe compress 生成本地包，临时目录已清理，安装目录已恢复。项目当前无 .cargo/config.toml。
- [2026-12-04 20:57] [工作记录] JYZip 跨机可运行加固已落地：静态CRT + Win32界面 + CRC修复 — 在工作回合 3 中完成并验证了 JYZip 的三项跨机可运行加固：

1) 新增 .cargo/config.toml（crt-static），全工作区生效，jyzip.exe/jyzip_sfx.exe/jyzip-cli.exe/jyzip_menu.dll 四个产物均确认无 VC++ 依赖。
2) crates/jyzip-core/src/extract.rs 重写解压循环：读满 entry.size() 后再做 1 字节 EOF 探针触发 CRC32 校验；中途 n==0 且 left>0 时报错并删除半成品文件；超出声明大小也报错。
3) crates/jyzip-sfx 全部重写为 Win32 原生界面（STATIC/EDIT/BUTTON/msctls_progress32 + SHBrowseForFolderW），移除 eframe/egui/rfd 依赖；新增 build.rs + jyzip.rc + jyzip.manifest（embed-resource 3），嵌入 PerMonitorV2 DPI 清单、Win7-Win11 兼容性声明、asInvoker、comctl32 v6、版本信息；main 里加了 panic hook 弹消息框保证失败可见。

测试：crates/jyzip-core/tests/roundtrip.rs 新增 corrupted_unencrypted_volume_is_detected 与 truncated_volume_is_detected，共 5 项全部通过。

实测结果：加密包/未加密包解压后 SHA-256 全部一致；缺卷 exit 2 列文件名；截断报 CORRUPT exit 2；同大小内容损坏报 Invalid checksum exit 1（修复前是 exit 0 静默成功）；错误密码 exit 3。GUI 通过 PostMessage(WM_COMMAND 1004) 真实驱动跑通并截图确认。

产物已更新到 dist/（jyzip_sfx.exe 5.06MB→0.63MB），演示包/测试包 已用新 SFX 重新生成（密码 123456）。旧格式 SFX 仍可被新 CLI 解析，向后兼容。
- [2026-12-04 22:06] [工作记录] 本机 JYZip 安装版本核对：仍为 11-21 旧版，更新方式与范围限制 — 2026-12-04 核对：本机 %LOCALAPPDATA%\Programs\JYZip 里安装的是 2026-11-21 构建的旧版，与 dist 最新产物逐字节不同（SHA-256 全部不一致）：
- jyzip_sfx.exe 5,068,800 字节（旧）→ 655,872（新）
- jyzip.exe 5,338,624（旧）→ 5,469,184（新）
- jyzip_menu.dll 166,912（旧）→ 260,608（新）

用 dumpbin /dependents 对比两边 jyzip_sfx.exe 导入表：旧版 23 个 DLL（含 VCRUNTIME140 + 6 个 api-ms-win-crt-* + opengl32），新版 8 个纯系统 DLL。即 crt-static 与 Win32 界面两项修复尚未生效到本机。

已验证的更新方式：右键菜单 COM 注册在 HKCU 与 HKLM 两处，InprocServer32 都指向同一路径 %LOCALAPPDATA%\Programs\JYZip\jyzip_menu.dll，因此直接跑 dist\安装.bat（或 jyzip.exe --install）覆盖文件即可，无需重新注册 COM、无需管理员权限；装完需重启资源管理器以卸载驻留的旧 DLL。

两项范围限制（实测确认，非猜测）：
1) 已分发给别人的旧版分卷包内嵌的是旧解压桩，无法事后修复，只能用新版重新压缩。
2) dist\jyzip.exe（压缩主界面）仍是 egui/OpenGL 版本，未做 Win32 移植；解压界面 jyzip_sfx.exe 才是原生控件版。故远程桌面等无 OpenGL 环境下，压缩界面仍可能打不开。
- [2026-12-04 22:25] [工作记录] 本机 JYZip 已覆盖安装到最新版并通过全部验证 — 2026-12-04 完成本机 JYZip 覆盖安装，安装目录 %LOCALAPPDATA%\Programs\JYZip 三个文件已与 dist 最新构建 SHA-256 逐字节一致：
- jyzip_sfx.exe 655,872 / jyzip.exe 5,469,184 / jyzip_menu.dll 260,608（均为 12-04 20:53 构建）

关键步骤（因为 jyzip_menu.dll 被 explorer 加载锁定，直接跑安装会 INSTALL-FAIL os error 32）：
1) 先把 jyzip_menu.dll 改名为 .old（重命名不受加载锁限制，已验证可行）；
2) 再跑 jyzip.exe --install-silent，得到 INSTALL-OK；
3) 重启 explorer.exe 释放映射；
4) 删除 .old，此时已无占用。

安装后验证全部通过：HKCU 与 HKLM 两处 CLSID\InprocServer32 均指向新 DLL 且文件存在；* 与 Directory 两个 ContextMenuHandlers\JYZip 挂载点在；Approved 列表已登记；--test-menu 输出 MENU-TEST PASS；用新桩打 4 卷加密包并在独立目录（不含任何 CLI/安装文件）解压成功、SHA-256 一致；解压 GUI 正常打开。

注意：--test-menu 退出码为 1 是既有行为（末尾 taskkill /IM jyzip.exe 会把测试进程自身杀掉），不代表失败，判据应是 MENU-TEST PASS 字样。

范围限制不变：本次更新只影响后续新压的包，已分发的旧包内嵌旧解压桩无法修复；jyzip.exe 压缩主界面仍是 egui/OpenGL 版本，未移植。

## 经验教训 Lessons Learned

- [2026-12-04 20:17] [经验教训] JYZip 自解压包跨机可运行的三项必要条件（均已验证修复） — JYZip（E:\JYYS\jyzip，Rust）自解压分卷包要让接收方「不装软件也能双击 exe 解压」，有三个必须同时满足的条件，缺一即失败：

1) 静态链接 CRT。在项目根 .cargo/config.toml 写 [target.x86_64-pc-windows-msvc] rustflags=["-C","target-feature=+crt-static"]。否则依赖 VCRUNTIME140.dll + UCRT，裸机上 STATUS_DLL_NOT_FOUND；因 windows_subsystem="windows" 无控制台，表现为完全无提示的闪退。已验证：静态链接后导入表只剩 kernel32/ntdll/user32/gdi32/comctl32/shell32/bcryptprimitives/api-ms-win-core-synch-l1-2-0。

2) 不要用 egui/eframe 做解压界面。egui 走 OpenGL 1.4+（egui_glow ShaderVersion 需 GLSL 1.40），远程桌面、虚拟机、无显卡驱动机器、老集显上窗口创建失败或黑屏且无提示。改用 user32/gdi32/comctl32 原生控件后：体积 5.06MB→0.63MB，opengl32/ole32/uiautomationcore/dwmapi 依赖全部消失。

3) 未加密包的损坏检测必须读到真 EOF。zip crate 2.6.1 的 Crc32Reader 只在底层 read 返回 0 字节时才比对校验和；若按 entry.size() 读满就 break，永远触发不到 CRC，导致「分卷内容损坏但大小不变」被静默解压成坏文件（实测 exit 0 但哈希不一致）。修法：读满后再做一次 1 字节 EOF 探针。

其他已验证约束：分卷必须与 exe 同目录且不可改名（元数据写死文件名与大小）；PE MinOS 6.0 且纯 x64，不支持 32 位系统；exe 未签名，MOTW 下会触发 SmartScreen。

易踩坑：资源脚本 jyzip.rc 中版本块必须写数字 ID `1 VERSIONINFO`，写成 `VS_VERSION_INFO VERSIONINFO` 会让 rc 存成字符串名，资源管理器属性页全空；rc 文件不能放中文（rc.exe 按系统代码页解析，报 RC2133），版本字符串一律用英文。
- [2026-12-04 22:25] [经验教训] 覆盖安装被 explorer 锁定的 shell 扩展 DLL：改名→装→重启 explorer→删 — 在 Windows 上覆盖安装「带 shell 扩展 DLL 的程序」（如 JYZip 的 jyzip_menu.dll）时，直接的 fs::copy 会失败并报 os error 32「另一个程序正在使用此文件」，因为 explorer.exe 进程已把该 DLL 映射进内存。

可复用的解决顺序（JYZip 实测有效，无需管理员权限、无需注销）：
1) 把被占用的 DLL 改名为 xxx.dll.old —— **重命名不受加载锁限制**，这一步是关键；
2) 再执行安装程序，此时目标文件名不存在，复制正常完成；
3) 重启 explorer.exe（Stop-Process explorer + Start-Process explorer，约 2 秒桌面恢复）释放旧映射；
4) 删除 .old 文件，此时已无占用。
注意：终止 explorer 后必须确认新实例已起来（进程数 ≥1），否则桌面会一直空着；实测重启前 7 个 explorer 进程、重启后 1 个，属正常。

配套排查命令：
- 找出谁加载了目标 DLL：遍历 Get-Process | %{ $_.Modules } 匹配 ModuleName，比 handle.exe 更省事；
- 测试文件是否被锁：用 [IO.File]::Open(path,'Open','ReadWrite','None')，抛异常即为占用。

另一个坑：PowerShell 读注册表键名含 `*` 的路径（如 HKCU:\Software\Classes\*\shellex\...）会把 * 当通配符去枚举全部文件类型，导致命令长时间阻塞；改用 reg.exe query 直接读，必要时用 -LiteralPath。

## 行动指南 Action Guide

- [2026-12-04 20:18] [行动指南] JYZip 剩余待办：压缩界面移植、图标与签名 — 已完成项：crt-static、extract.rs CRC 修复、SFX 去 OpenGL（工作回合 3）；本机覆盖安装到最新版并验证（工作回合 7）。

仍未做、需用户决定的下一步：
1) 压缩主界面移植：dist\jyzip.exe 仍用 egui/OpenGL，远程桌面等无 OpenGL 环境下压缩界面可能打不开。需重写 crates/jyzip/src/ui.rs 为 Win32，量级较大，未启动。
2) 图标资源：jyzip.rc 图标行仍注释，exe 无图标。需先有 .ico 再启用 `1 ICON "xxx.ico"`。
3) 代码签名：未签名，MOTW 下触发 SmartScreen。只能靠证书，代码层无解。
4) 32 位支持：当前纯 x64，如需覆盖 32 位 Win10 要装 i686-pc-windows-msvc 另构建。

注意：已分发出去的旧分卷包无法事后修复，必须用新版重新压缩再发。

回归验证要点：用 dist/jyzip-cli.exe 生成加密与非加密多卷包，跑「正常 / 缺卷 / 截断 / 同大小内容损坏 / 错误密码」五类用例，以 SHA-256 比对解出文件，不要只看退出码。两处 PowerShell 陷阱：`| Select-Object -First N` 会提前终止管道，导致 jyzip-cli compress 被杀掉留下半成品分卷和 .jytmp；`jyzip.exe --help` 无此分支会落入 GUI 阻塞，不要拿它做探活。
