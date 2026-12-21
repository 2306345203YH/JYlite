# JYZip — 分卷压缩 + 自解压 EXE

一个用 Rust 编写的 Windows 右键分卷压缩工具（类似 7-Zip 的交互方式）：

- 在资源管理器中**选中文件/文件夹 → 右键 →「JYZip 分卷压缩」**
- 弹出界面设置**每个分卷大小**（KB / MB / GB），可选**是否加密**（AES-256）
- 压缩完成后，**第一个分卷是 `.exe` 自解压程序**，其余分卷为 `.part002`、`.part003`…
- 双击 `.exe` 即可解压：
  - 自动检查同目录其余分卷，**缺卷 / 损坏会给出明确提示**
  - 加密包会**提示输入密码**，密码错误可重试
  - 一切正常则直接解压到指定文件夹

## 目录结构

```
crates/
  jyzip-core/    核心引擎：ZIP 压缩、分卷、SFX 生成、解压（含集成测试）
  jyzip/         主程序：压缩设置界面 + 安装/卸载 + COM 菜单测试
  jyzip-sfx/     自解压程序（解压桩，会被打包进第一个分卷）
  jyzip-menu/    资源管理器右键菜单 Shell 扩展（COM DLL）
  jyzip-cli/     命令行工具（调用同一核心引擎，便于脚本化测试）
```

## 安装（三选一）

1. **下载并运行安装包**（推荐）：前往 [Releases](https://github.com/2306345203YH/JYlite/releases) 页面
   下载最新的 `JYZip-Setup-<版本>.exe`，图形化安装向导、中文界面，自动完成文件复制与
   右键菜单注册，之后可在「设置 → 应用」里卸载。
2. 运行 `dist/安装.bat`（或 `dist/jyzip.exe --install`）
3. 直接运行 `dist/jyzip.exe` 后点界面里的「安装到右键菜单」

以上任何一种方式都会：

- 复制 `jyzip.exe`、`jyzip_sfx.exe`、`jyzip_menu.dll`、`jyzip-cli.exe` 到 `%LOCALAPPDATA%\Programs\JYZip`
- 将右键菜单组件注册到 **HKCU**（**不需要管理员权限**）
- 询问是否重启资源管理器以激活菜单

安装后：选中文件/文件夹（支持多选）→ 右键 → **JYZip 分卷压缩**。

> 安装包本身用 [Inno Setup 6](https://jrsoftware.org/isinfo.php) 制作，脚本在 `installer/JYZip.iss`。
> 重新打包：安装 Inno Setup 后执行 `ISCC installer\JYZip.iss`，产物输出到 `dist/`，再发到 Releases。
> 安装包只依赖 Windows 自带的 kernel32/comctl32/user32/oleaut32/advapi32，不需要任何运行库。

## 卸载

- 运行 `dist/卸载.bat`（或 `jyzip.exe --uninstall`），或
- 主程序界面底部「卸载」按钮

卸载只移除程序与右键菜单，**不影响已生成的压缩包**。

## 使用

### 压缩

1. 右键 →「JYZip 分卷压缩」
2. 设置：压缩包名称、保存位置、**每个分卷大小**、可选密码（两次输入）
3. 点「开始压缩」，进度条完成后可一键打开所在文件夹

生成结果示例（每卷 100 MB）：

```
我的文件.exe        ← 第一个分卷（自解压程序，双击解压）
我的文件.part002    ← 数据分卷
我的文件.part003
...
```

### 解压

双击第一个分卷 `.exe`：

- 缺少分卷 → 列出缺失的文件名，放入同一文件夹后点「重新检查」
- 加密包 → 输入密码（密码错误会提示重试）
- 选择解压位置 → 开始解压 → 完成后可一键打开文件夹

也可以直接用命令行（自动化场景）：

```
第一个分卷.exe --auto --password 密码123 --dest D:\输出目录
```

## 技术说明

- 压缩格式：ZIP（Deflate），兼容 zip64；加密使用 **WinZip AES-256** 规范
- 分卷：按固定字节大小切分原始 ZIP 数据；第一卷 = 解压桩 + 第一块数据 + 元数据（JSON trailer，含分卷清单与大小）
- 解压时**零拷贝拼接**：通过支持随机寻址的逻辑拼接流直接解压，不生成临时合并文件
- 右键菜单：COM `IShellExtInit` + `IContextMenu` Shell 扩展（与 7-Zip 同机制），支持多选文件与文件夹；选中项过多时自动改用临时列表文件传参
- 注册：同时写入 HKCU 与 HKLM（HKLM 需管理员权限，部分系统上资源管理器只加载 HKLM 注册的 shell 扩展；无管理员权限时自动退回仅 HKCU），并登记到「已批准的 shell 扩展」列表

### 为什么自解压程序能在「什么都没装」的电脑上跑

自解压 exe 是要发给别人的，对方机器上可能连一个开发环境、一个解压软件都没有。
为此做了三件事，缺一不可：

1. **静态链接 C 运行库（CRT）**
   见根目录 `.cargo/config.toml`（`-C target-feature=+crt-static`）。
   否则 exe 会依赖 `VCRUNTIME140.dll` 和 UCRT 的 `api-ms-win-crt-*`；
   没装过 VC++ 2015–2022 运行库的机器上会直接 `STATUS_DLL_NOT_FOUND`，
   而程序是无控制台的 GUI 子系统，这个失败**没有任何提示**，表现为「双击闪退」。

2. **解压界面不用 egui/OpenGL**
   `jyzip-sfx` 只用 user32/gdi32/comctl32 的原生控件。
   egui 走 OpenGL 1.4+，在远程桌面、虚拟机、无显卡驱动的服务器、老集显机器上
   会开不了窗口或黑屏——而这些恰好是最常见的「别人的电脑」。
   现在 exe 的导入表只剩 8 个系统 DLL：
   `kernel32 / ntdll / user32 / gdi32 / comctl32 / shell32 / bcryptprimitives / api-ms-win-core-synch-l1-2-0`。

3. **失败必须可见**
   装了 panic hook：任何意外错误都会弹消息框说明原因，而不是无声退出。
   分卷缺失/损坏会列出具体文件名，并禁用「开始解压」按钮。

另外嵌入了应用清单（PerMonitorV2 高 DPI、Win7–Win11 兼容性声明、asInvoker 免管理员）
和版本信息，高分屏上界面不糊，属性页也能看到程序名与版本。

### 完整性校验

- **加密包**：每个文件都有 WinZip AES 认证码，分卷内容被改动会报
  `Invalid authentication code`，不会解出坏文件。
- **未加密包**：靠 ZIP 的 CRC32 校验。注意 zip crate 的 `Crc32Reader` 只在底层读取
  **返回 0 字节（EOF）**时才比对校验和，所以 `extract.rs` 的解压循环必须读到真正的 EOF，
  不能因为「已读满声明大小」就跳出——否则「分卷损坏但文件大小不变」会被静默解压成坏文件。
  这一点有专门的回归测试 `corrupted_unencrypted_volume_is_detected` 守着。


## 从源码构建

前置：Rust stable (MSVC) + VS C++ 工具集。

```
cargo build --release
```

产物在 `target/release/`：`jyzip.exe`、`jyzip_sfx.exe`、`jyzip_menu.dll`、`jyzip-cli.exe`。

本地测试：

```
cargo test              # 核心引擎集成测试（压缩/解压/缺卷/密码错误）
jyzip.exe --test-menu <文件...>   # 不打开资源管理器，模拟 Explorer 调用右键菜单组件
```

## 注意事项

- 防病毒软件可能对"自解压 exe"误报，属正常现象（7-Zip SFX 同理）。exe 目前**未做数字签名**，
  从网络/微信下载后首次运行大概率触发 SmartScreen「Windows 已保护你的电脑」，
  需要点「更多信息 → 仍要运行」。要彻底消除这个摩擦只能买代码签名证书。
- 密码为 AES-256，忘记密码无法找回
- 右键菜单在 Windows 10 经典右键菜单中直接显示；Windows 11 需点「显示更多选项」（或按 Shift+F10）
- 接收方**不需要安装本软件**：第一个分卷 `.exe` 自带解压功能
- 但要求：**Windows 7 SP1 及以上、64 位（x64）**。不支持 32 位系统（含 32 位 Win10），
  也不支持 ARM64 原生运行（Win11 ARM 可通过 x64 模拟层运行）
- 所有分卷必须放在**同一个文件夹**、且**不能改名**（元数据里写死了分卷文件名和大小）
