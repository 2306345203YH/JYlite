//! JYZip 资源管理器右键菜单 Shell 扩展（COM in-proc server）。
//!
//! 与 7-Zip 相同的机制：实现 IShellExtInit + IContextMenu，在用户右键
//! 多选文件/文件夹时把所有路径传给主程序 jyzip.exe。
//!
//! 注册表由 jyzip.exe --install 写入 HKCU（无需管理员权限）：
//!   Software\Classes\CLSID\{...}\InprocServer32 = jyzip_menu.dll
//!   Software\Classes\*\shellex\ContextMenuHandlers\JYZip = {CLSID}
//!   Software\Classes\Directory\shellex\ContextMenuHandlers\JYZip = {CLSID}

#![allow(non_snake_case)]

use std::cell::RefCell;
use std::mem::size_of;
use std::path::PathBuf;
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, BOOL, E_FAIL, E_NOTIMPL, HGLOBAL,
};
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, IClassFactory, IClassFactory_Impl, STGMEDIUM, TYMED_HGLOBAL,
    IDataObject,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMINVOKECOMMANDINFO, CMF_DEFAULTONLY, DragQueryFileW, GCS_HELPTEXTW, GCS_VERBW, HDROP,
    IContextMenu, IContextMenu_Impl, IShellExtInit, IShellExtInit_Impl, SHELLEXECUTEINFOW,
    SEE_MASK_NOASYNC, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    InsertMenuItemW, MB_ICONERROR, MENUITEMINFOW, MIIM_ID, MIIM_STATE, MIIM_STRING, MFS_ENABLED,
    MFT_STRING, MessageBoxW, SW_SHOWNORMAL, HMENU,
};
use windows_core::{
    implement, Error as WError, GUID, HRESULT, IUnknown, Interface, PCWSTR,
    Result as WResult,
};

use jyzip_core::SHELL_EXT_CLSID;

const CLSID: GUID = GUID::from_u128(SHELL_EXT_CLSID);
const MENU_TEXT: &str = "JYZip 分卷压缩...";

/// QueryContextMenu 约定返回“已添加命令数”（放在 HRESULT 的 code 部分，
/// 严重级别为 SEVERITY_SUCCESS）。windows-rs 把该函数建模为 Result，
/// 因此通过带成功 HRESULT 的 Error 传出计数值。
fn hr_count(n: u32) -> WError {
    WError::from_hresult(HRESULT(n as i32))
}

#[implement(IShellExtInit, IContextMenu)]
struct MenuHandler {
    paths: RefCell<Vec<PathBuf>>,
}

impl IShellExtInit_Impl for MenuHandler_Impl {
    fn Initialize(
        &self,
        _pidlfolder: *const ITEMIDLIST,
        pdataobj: Option<&IDataObject>,
        _hkeyprogid: HKEY,
    ) -> WResult<()> {
        let dataobj = pdataobj.ok_or_else(|| WError::from_hresult(E_FAIL))?;
        let fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        unsafe {
            let mut medium: STGMEDIUM = dataobj.GetData(&fmt)?;
            let hglobal: HGLOBAL = medium.u.hGlobal;
            if hglobal.0.is_null() {
                ReleaseStgMedium(&mut medium);
                return Err(WError::from_hresult(E_FAIL));
            }
            let count = DragQueryFileW(HDROP(hglobal.0), u32::MAX, None);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(HDROP(hglobal.0), i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(HDROP(hglobal.0), i, Some(&mut buf));
                buf.truncate(len);
                paths.push(PathBuf::from(String::from_utf16_lossy(&buf)));
            }
            ReleaseStgMedium(&mut medium);
            *self.paths.borrow_mut() = paths;
        }
        Ok(())
    }
}

unsafe fn msg_box(text: &str) {
    let t = windows_core::HSTRING::from(text);
    let cap = windows_core::HSTRING::from("JYZip");
    let _ = MessageBoxW(
        None,
        PCWSTR::from_raw(t.as_ptr()),
        PCWSTR::from_raw(cap.as_ptr()),
        MB_ICONERROR,
    );
}

/// 通过 GetModuleHandleExW（按函数地址）拿到本 DLL 路径，再得到其目录。
unsafe fn self_dll_dir() -> Option<PathBuf> {
    let mut module = Default::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let addr = PCWSTR(self_dll_dir as *const u16);
    if GetModuleHandleExW(flags, addr, &mut module).is_ok() {
        let mut buf = [0u16; 1024];
        let n = GetModuleFileNameW(module, &mut buf);
        if n > 0 {
            let p = PathBuf::from(String::from_utf16_lossy(&buf[..n as usize]));
            return p.parent().map(|d| d.to_path_buf());
        }
    }
    None
}

fn write_list_file(paths: &[PathBuf]) -> WResult<PathBuf> {
    let mut s = String::new();
    for p in paths {
        s.push_str(&p.to_string_lossy());
        s.push('\n');
    }
    let name = format!(
        "jyzip-list-{}.txt",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, s).map_err(|_| WError::from_hresult(E_FAIL))?;
    Ok(path)
}

impl MenuHandler_Impl {
    fn launch(&self) -> WResult<()> {
        let paths = self.paths.borrow();
        if paths.is_empty() {
            return Err(WError::from_hresult(E_FAIL));
        }
        let exe = match unsafe { self_dll_dir() } {
            Some(d) => d.join("jyzip.exe"),
            None => return Err(WError::from_hresult(E_FAIL)),
        };
        if !exe.exists() {
            unsafe {
                msg_box(&format!("找不到主程序 {}，请重新安装 JYZip。", exe.display()));
            }
            return Err(WError::from_hresult(E_FAIL));
        }

        // 选中项太多时命令行放不下，改走临时列表文件
        let total_chars: usize = paths.iter().map(|p| p.as_os_str().len()).sum();
        let params = if total_chars > 8000 {
            let list = write_list_file(&paths)?;
            format!("--compress --list \"{}\"", list.display())
        } else {
            let quoted: Vec<String> = paths
                .iter()
                .map(|p| format!("\"{}\"", p.display()))
                .collect();
            format!("--compress {}", quoted.join(" "))
        };

        let exe_h = windows_core::HSTRING::from(exe.as_os_str());
        let params_h = windows_core::HSTRING::from(params);
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpFile: PCWSTR::from_raw(exe_h.as_ptr()),
            lpParameters: PCWSTR::from_raw(params_h.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let ok = unsafe { ShellExecuteExW(&mut sei) }.is_ok();
        if !ok {
            unsafe { msg_box("无法启动 JYZip 主程序。") };
            return Err(WError::from_hresult(E_FAIL));
        }
        Ok(())
    }
}

impl IContextMenu_Impl for MenuHandler_Impl {
    fn QueryContextMenu(
        &self,
        hmenu: HMENU,
        indexmenu: u32,
        idcmdfirst: u32,
        _idcmdlast: u32,
        uflags: u32,
    ) -> WResult<()> {
        if (uflags & CMF_DEFAULTONLY) != 0 {
            return Err(hr_count(0));
        }
        let paths = self.paths.borrow();
        if paths.is_empty() {
            return Err(hr_count(0));
        }
        let mut text: Vec<u16> = MENU_TEXT.encode_utf16().chain(std::iter::once(0)).collect();
        let mut mii = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_STRING | MIIM_STATE,
            fType: MFT_STRING,
            fState: MFS_ENABLED,
            wID: idcmdfirst, // 命令偏移 0
            dwTypeData: windows_core::PWSTR(text.as_mut_ptr()),
            cch: (text.len() as u32) - 1,
            ..Default::default()
        };
        let added = unsafe { InsertMenuItemW(hmenu, indexmenu, BOOL(1), &mii) }.is_ok();
        Err(hr_count(u32::from(added)))
    }

    fn InvokeCommand(&self, pici: *const CMINVOKECOMMANDINFO) -> WResult<()> {
        let verb = unsafe { (*pici).lpVerb.0 } as usize;
        // 高 16 位非 0 → 字符串动词，忽略；只支持我们的命令（偏移 0）
        if (verb & 0xFFFF_0000) != 0 || verb != 0 {
            return Err(WError::from_hresult(E_FAIL));
        }
        self.launch()
    }

    fn GetCommandString(
        &self,
        idcmd: usize,
        utype: u32,
        _preserved: *const u32,
        pszname: windows_core::PSTR,
        cchmax: u32,
    ) -> WResult<()> {
        if idcmd != 0 {
            return Err(WError::from_hresult(E_NOTIMPL));
        }
        let s = match utype {
            t if t == GCS_VERBW => "JYZip.Compress",
            t if t == GCS_HELPTEXTW => "使用 JYZip 分卷压缩所选文件",
            _ => return Err(WError::from_hresult(E_NOTIMPL)),
        };
        let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        if (cchmax as usize) < wide.len() {
            return Err(WError::from_hresult(E_NOTIMPL));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), pszname.0 as *mut u16, wide.len());
        }
        Ok(())
    }
}

#[implement(IClassFactory)]
struct ClassFactory;

impl IClassFactory_Impl for ClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Option<&IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut std::ffi::c_void,
    ) -> WResult<()> {
        if punkouter.is_some() {
            return Err(WError::from_hresult(
                windows::Win32::Foundation::CLASS_E_NOAGGREGATION,
            ));
        }
        let unknown: IUnknown = MenuHandler {
            paths: RefCell::new(Vec::new()),
        }
        .into();
        let hr = unsafe { unknown.query(riid, ppvobject) };
        if hr.is_ok() {
            Ok(())
        } else {
            Err(WError::from_hresult(hr))
        }
    }

    fn LockServer(&self, _flock: BOOL) -> WResult<()> {
        Ok(())
    }
}

#[no_mangle]
pub extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut std::ffi::c_void,
) -> HRESULT {
    unsafe {
        if ppv.is_null() {
            return HRESULT(-2147467261); // E_POINTER
        }
        *ppv = std::ptr::null_mut();
        if rclsid.is_null() || riid.is_null() {
            return HRESULT(-2147467261);
        }
        if *rclsid != CLSID {
            return HRESULT(CLASS_E_CLASSNOTAVAILABLE.0);
        }
        let unknown: IUnknown = ClassFactory.into();
        unknown.query(riid, ppv)
    }
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    HRESULT(1) // S_FALSE：保持加载，随宿主进程退出释放
}
