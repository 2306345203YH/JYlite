//! 安装 / 卸载：复制文件到 `%LOCALAPPDATA%\Programs\JYZip`，并把右键菜单
//! COM 组件注册到 HKCU（不需要管理员权限）。

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

const INSTALL_FILES: [&str; 3] = ["jyzip.exe", "jyzip_sfx.exe", "jyzip_menu.dll"];

fn install_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("C:"));
    base.join("Programs").join("JYZip")
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

pub fn do_install() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("定位自身失败: {e}"))?;
    let src = exe
        .parent()
        .ok_or_else(|| "无法定位程序目录".to_string())?
        .to_path_buf();

    // 1) 复制文件
    let dst = install_dir();
    fs::create_dir_all(&dst).map_err(|e| format!("创建目录失败: {e}"))?;
    for f in INSTALL_FILES {
        let s = src.join(f);
        if !s.exists() {
            return Err(format!("缺少组件文件: {}\n请使用完整的安装包运行安装。", s.display()));
        }
        let d = dst.join(f);
        if !same_file(&s, &d) {
            if let Err(e) = fs::copy(&s, &d) {
                return Err(format!(
                    "复制 {} 失败: {e}\n若程序正在运行，请先关闭或重启后重试。",
                    f
                ));
            }
        }
    }

    // 2) 注册 COM 组件（HKCU，无需管理员）
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let clsid = jyzip_core::clsid_string();
    let clsid_path = format!(r"Software\Classes\CLSID\{clsid}");
    let (key, _) = hkcu
        .create_subkey(&clsid_path)
        .map_err(|e| format!("写注册表失败: {e}"))?;
    key.set_value("", &"JYZip 分卷压缩")
        .map_err(|e| format!("写注册表失败: {e}"))?;
    let (inproc, _) = key
        .create_subkey("InprocServer32")
        .map_err(|e| format!("写注册表失败: {e}"))?;
    let dll = dst.join("jyzip_menu.dll");
    inproc
        .set_value("", &dll.to_string_lossy().to_string())
        .map_err(|e| format!("写注册表失败: {e}"))?;
    inproc
        .set_value("ThreadingModel", &"Apartment")
        .map_err(|e| format!("写注册表失败: {e}"))?;

    // 3) 挂到文件与文件夹的右键菜单
    for root in [r"*\shellex\ContextMenuHandlers\JYZip", r"Directory\shellex\ContextMenuHandlers\JYZip"] {
        let (k, _) = hkcu
            .create_subkey(format!(r"Software\Classes\{root}"))
            .map_err(|e| format!("写注册表失败: {e}"))?;
        k.set_value("", &clsid)
            .map_err(|e| format!("写注册表失败: {e}"))?;
    }

    // 4) 登记“已批准的 shell 扩展”（否则资源管理器可能不加载）
    let (approved, _) = hkcu
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Approved")
        .map_err(|e| format!("写注册表失败: {e}"))?;
    approved
        .set_value(&clsid, &"JYZip 分卷压缩")
        .map_err(|e| format!("写注册表失败: {e}"))?;

    // 5) 记录安装目录
    let (k, _) = hkcu
        .create_subkey(r"Software\JYZip")
        .map_err(|e| format!("写注册表失败: {e}"))?;
    k.set_value("InstallDir", &dst.to_string_lossy().to_string())
        .map_err(|e| format!("写注册表失败: {e}"))?;

    // 6) HKLM 注册（需管理员）。资源管理器在某些系统上只加载 HKLM 注册的
    //    shell 扩展，因此与 7-Zip 一样写入 HKLM；无管理员权限时静默跳过，
    //    此时仍保留 HKCU 注册。
    let dll = dst.join("jyzip_menu.dll");
    let hklm = RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let _ = (|| -> Result<(), String> {
        let clsid_path = format!(r"SOFTWARE\Classes\CLSID\{clsid}");
        let (key, _) = hklm.create_subkey(&clsid_path).map_err(|e| e.to_string())?;
        key.set_value("", &"JYZip 分卷压缩").map_err(|e| e.to_string())?;
        let (inproc, _) = key.create_subkey("InprocServer32").map_err(|e| e.to_string())?;
        inproc
            .set_value("", &dll.to_string_lossy().to_string())
            .map_err(|e| e.to_string())?;
        inproc
            .set_value("ThreadingModel", &"Apartment")
            .map_err(|e| e.to_string())?;
        for root in [r"*\shellex\ContextMenuHandlers\JYZip", r"Directory\shellex\ContextMenuHandlers\JYZip"] {
            let (k, _) = hklm
                .create_subkey(format!(r"SOFTWARE\Classes\{root}"))
                .map_err(|e| e.to_string())?;
            k.set_value("", &clsid).map_err(|e| e.to_string())?;
        }
        let (approved, _) = hklm
            .create_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Approved")
            .map_err(|e| e.to_string())?;
        approved
            .set_value(&clsid, &"JYZip 分卷压缩")
            .map_err(|e| e.to_string())?;
        Ok(())
    })();

    refresh_shell();
    Ok(dst)
}

pub fn do_uninstall() -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let clsid = jyzip_core::clsid_string();
    let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\CLSID\{clsid}"));
    let _ = hkcu.delete_subkey_all(r"Software\Classes\*\shellex\ContextMenuHandlers\JYZip");
    let _ = hkcu.delete_subkey_all(r"Software\Classes\Directory\shellex\ContextMenuHandlers\JYZip");
    let _ = hkcu.delete_subkey_all(r"Software\JYZip");
    let hklm = RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let _ = hklm.delete_subkey_all(format!(r"SOFTWARE\Classes\CLSID\{clsid}"));
    let _ = hklm.delete_subkey_all(r"SOFTWARE\Classes\*\shellex\ContextMenuHandlers\JYZip");
    let _ = hklm.delete_subkey_all(r"SOFTWARE\Classes\Directory\shellex\ContextMenuHandlers\JYZip");
    if let Ok(approved) = hklm.open_subkey_with_flags(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Approved",
        winreg::enums::KEY_WRITE,
    ) {
        let _ = approved.delete_value(&clsid);
    }
    if let Ok(approved) = hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Approved",
        winreg::enums::KEY_WRITE,
    ) {
        let _ = approved.delete_value(jyzip_core::clsid_string());
    }
    refresh_shell();

    // 删除安装目录里的文件。运行中的 exe 无法直接删除，先重命名再删
    // （重命名运行中的 exe 是允许的）。同步执行，避免与重新安装产生竞态。
    let dst = install_dir();
    let script = format!(
        "ren \"{dst}\\jyzip.exe\" jyzip.exe.del 2>nul & ren \"{dst}\\jyzip_sfx.exe\" jyzip_sfx.exe.del 2>nul & ren \"{dst}\\jyzip_menu.dll\" jyzip_menu.dll.del 2>nul & del /f /q \"{dst}\\*.del\" 2>nul & rmdir \"{dst}\" 2>nul",
        dst = dst.to_string_lossy()
    );
    let _ = Command::new("cmd")
        .args(["/C", &script])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn();
    Ok(())
}

/// 通知资源管理器刷新关联缓存。
pub fn refresh_shell() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNF_IDLIST, SHCNE_ASSOCCHANGED};
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

pub fn restart_explorer() {
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "explorer.exe"])
        .creation_flags(0x08000000)
        .status();
    std::thread::sleep(std::time::Duration::from_millis(800));
    let _ = Command::new("explorer.exe").spawn();
}

fn msg_error(title: &str, text: &str) {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_level(rfd::MessageLevel::Error)
        .set_description(text)
        .show();
}

pub fn install_cli() {
    match do_install() {
        Ok(dir) => {
            let r = rfd::MessageDialog::new()
                .set_title("JYZip")
                .set_level(rfd::MessageLevel::Info)
                .set_buttons(rfd::MessageButtons::YesNo)
                .set_description(format!(
                    "JYZip 安装/更新完成！\n安装位置：{}\n\n在资源管理器中选中文件或文件夹后点击右键，即可看到「JYZip 分卷压缩」。\n\n是否立即重启资源管理器以激活右键菜单？（桌面会短暂消失后自动恢复）",
                    dir.display()
                ))
                .show();
            if r == rfd::MessageDialogResult::Yes {
                restart_explorer();
            }
        }
        Err(e) => msg_error("JYZip 安装失败", &e),
    }
}

pub fn uninstall_cli() {
    let r = rfd::MessageDialog::new()
        .set_title("JYZip")
        .set_level(rfd::MessageLevel::Info)
        .set_buttons(rfd::MessageButtons::YesNo)
        .set_description("确定要卸载 JYZip 吗？\n\n将移除右键菜单并删除程序文件（不影响已生成的压缩包）。")
        .show();
    if r != rfd::MessageDialogResult::Yes {
        return;
    }
    match do_uninstall() {
        Ok(()) => {
            rfd::MessageDialog::new()
                .set_title("JYZip")
                .set_level(rfd::MessageLevel::Info)
                .set_description("JYZip 已卸载完成。")
                .show();
        }
        Err(e) => msg_error("JYZip 卸载失败", &e),
    }
}
