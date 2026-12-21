//! 右键菜单 COM 组件的本地集成测试：模拟资源管理器的完整调用链
//! （CoCreateInstance → IShellExtInit::Initialize → IContextMenu → InvokeCommand），
//! 不依赖资源管理器即可验证菜单 DLL 是否正常工作。

use jyzip_core::SHELL_EXT_CLSID;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use windows::core::{implement, IUnknown, Interface, GUID};
use windows::Win32::Foundation::{BOOL, POINT, E_FAIL, E_NOTIMPL, HGLOBAL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    DVASPECT_CONTENT, FORMATETC, IDataObject, IDataObject_Impl, STGMEDIUM, STGMEDIUM_0,
    TYMED_HGLOBAL, IAdviseSink, IEnumFORMATETC, IEnumSTATDATA,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::System::Registry::HKEY;
use windows::Win32::UI::Shell::{CMINVOKECOMMANDINFO, DROPFILES, HDROP, IContextMenu, IShellExtInit};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, SW_SHOWNORMAL};

/// 仅实现 CF_HDROP 的最小 IDataObject，供 IShellExtInit::Initialize 使用。
#[implement(IDataObject)]
struct FakeDataObject {
    hdrop: HGLOBAL,
    size: usize,
}

impl IDataObject_Impl for FakeDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        unsafe {
            if (*pformatetcin).cfFormat != CF_HDROP.0 {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            // 复制一份（调用方会通过 ReleaseStgMedium 释放它）
            let h = GlobalAlloc(GMEM_MOVEABLE, self.size)
                .map_err(|_| windows::core::Error::from_hresult(E_FAIL))?;
            let src = GlobalLock(self.hdrop);
            if src.is_null() {
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            let dst = GlobalLock(h);
            std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, self.size);
            let _ = GlobalUnlock(h);
            let _ = GlobalUnlock(self.hdrop);
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: h },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            })
        }
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> windows::core::HRESULT {
        unsafe {
            if (*pformatetc).cfFormat == CF_HDROP.0 {
                windows::core::HRESULT(0)
            } else {
                E_FAIL
            }
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        _pformatectin: *const FORMATETC,
        _pformatetcout: *mut FORMATETC,
    ) -> windows::core::HRESULT {
        E_NOTIMPL
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, _dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Option<&IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }
}

unsafe fn build_hdrop(paths: &[PathBuf]) -> Result<(HGLOBAL, usize), String> {
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.as_os_str().encode_wide());
        wide.push(0);
    }
    wide.push(0);
    let data_bytes = wide.len() * 2;
    let total = 20 + data_bytes; // DROPFILES 头部 20 字节
    let h = GlobalAlloc(GMEM_MOVEABLE, total).map_err(|e| e.to_string())?;
    let p = GlobalLock(h);
    if p.is_null() {
        return Err("GlobalLock 失败".into());
    }
    std::ptr::write_bytes(p as *mut u8, 0, total);
    let df = p as *mut DROPFILES;
    (*df).pFiles = 20;
    (*df).pt = POINT::default();
    (*df).fNC = BOOL::default();
    (*df).fWide = BOOL(1);
    let dst = (p as *mut u8).add(20) as *mut u16;
    std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
    let _ = GlobalUnlock(h);
    Ok((h, total))
}

pub fn run(paths: &[String]) -> i32 {
    let items: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    if items.is_empty() {
        eprintln!("用法: jyzip.exe --test-menu <文件...>");
        return 2;
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        // 1) 构造 CF_HDROP 数据对象（模拟资源管理器的选择）
        let (hdrop, size) = match build_hdrop(&items) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("构造 HDROP 失败: {e}");
                return 1;
            }
        };
        let data_obj: IDataObject = FakeDataObject { hdrop, size }.into();

        // 2) CoCreateInstance 菜单组件（需先用 jyzip.exe --install 注册）
        let clsid = GUID::from_u128(SHELL_EXT_CLSID);
        let unk: IUnknown = match CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) {
            Ok(u) => u,
            Err(e) => {
                eprintln!("创建 COM 对象失败（菜单 DLL 未注册？先运行 jyzip.exe --install）: {e}");
                return 1;
            }
        };

        // 3) IShellExtInit::Initialize
        let sei: IShellExtInit = match unk.cast() {
            Ok(x) => x,
            Err(e) => {
                eprintln!("查询 IShellExtInit 失败: {e}");
                return 1;
            }
        };
        if let Err(e) = sei.Initialize(None, Some(&data_obj), HKEY::default()) {
            eprintln!("Initialize 失败: {e}");
            return 1;
        }

        // 4) QueryContextMenu（构造弹出菜单）
        let icm: IContextMenu = match unk.cast() {
            Ok(x) => x,
            Err(e) => {
                eprintln!("查询 IContextMenu 失败: {e}");
                return 1;
            }
        };
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(e) => {
                eprintln!("CreatePopupMenu 失败: {e}");
                return 1;
            }
        };
        if let Err(e) = icm.QueryContextMenu(menu, 0, 1, 0x7FFF, 0) {
            eprintln!("QueryContextMenu 失败: {e}");
            let _ = DestroyMenu(menu);
            return 1;
        }
        let _ = DestroyMenu(menu);

        // 5) InvokeCommand → 应启动 jyzip.exe 压缩界面
        let mut ici = CMINVOKECOMMANDINFO {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // lpVerb 高 16 位为 0 → 按命令偏移调用，偏移 0 = 我们的菜单项
        ici.lpVerb = windows_core::PCSTR(std::ptr::null());
        if let Err(e) = icm.InvokeCommand(&ici) {
            eprintln!("InvokeCommand 失败: {e}");
            return 1;
        }
    }

    println!("MENU-TEST PASS（已通过 COM 调用链启动压缩界面）");
    // 等窗口起来后清理测试进程
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "jyzip.exe"])
        .creation_flags(0x08000000)
        .output();
    0
}
