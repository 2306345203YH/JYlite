//! JYZip 自解压程序（第一个分卷）——纯 Win32 原生界面。
//!
//! 由压缩器把本程序的二进制 + 第一块数据 + 分卷元数据组合成一个 exe。
//! 运行时：解析自身 → 检查其余分卷（缺失/损坏提示）→ 密码输入（如加密）→ 解压。
//!
//! 为什么不用 egui/eframe：那套依赖 OpenGL 1.4+。在远程桌面、虚拟机、
//! 无显卡驱动的服务器、老集显机器上，窗口会直接创建失败或黑屏，而且没有任何提示。
//! 本文件只用 user32/gdi32/comctl32 的通用控件，任何 Windows 都能起来。
//!
//! 隐藏参数（用于自动化测试）：
//!   <第一个分卷>.exe --auto [--password <密码>] [--dest <目录>]
//!   <第一个分卷>.exe --info

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use jyzip_core::extract::{run_extraction, ExtractOptions, ExtractProgress};
use jyzip_core::sfx::{parse_sfx, VolumeMeta};
use jyzip_core::CoreError;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{CreateFontW, CreateSolidBrush, DeleteObject, HBRUSH, HFONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
    PBM_SETPOS, PBM_SETRANGE32,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BROWSEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetDlgItem,
    GetWindowLongPtrW, GetWindowTextW, LoadCursorW, MessageBoxW, MoveWindow, PeekMessageW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
    TranslateMessage, WaitMessage, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CW_USEDEFAULT,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_PASSWORD, ES_READONLY, GWLP_USERDATA, HMENU,
    IDC_ARROW, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MESSAGEBOX_STYLE, MSG,
    PM_REMOVE, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_QUIT, WM_SETFONT, WNDCLASSW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

// ---------------------------------------------------------------------------
// 命令行模式
// ---------------------------------------------------------------------------

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--auto") {
        std::process::exit(auto_mode(&args));
    }
    if args.iter().any(|a| a == "--info") {
        std::process::exit(info_mode());
    }
    // 兜底：任何 panic 都要让用户看见，绝不能因为 windows_subsystem="windows"
    // 而无声闪退——那会让接收方以为「exe 是坏的/中毒了」。
    std::panic::set_hook(Box::new(|info| {
        let detail = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知错误".to_string());
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        msg_box(
            HWND::default(),
            &format!("程序遇到意外错误，解压未完成：\n\n{detail}\n\n位置：{loc}"),
            "JYZip 自解压",
            MB_OK | MB_ICONERROR,
        );
    }));
    run_gui();
}

fn sfx_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jyzip_sfx.exe"))
}

/// 无界面自动解压（用于脚本/测试）。退出码：0 成功，1 失败，2 缺卷，3 密码错误。
fn auto_mode(args: &[String]) -> i32 {
    let exe = sfx_path();
    let info = match parse_sfx(&exe) {
        Ok(i) => i,
        Err(_) => {
            eprintln!("错误: 这不是有效的 JYZip 分卷压缩文件");
            return 1;
        }
    };
    println!("压缩包: {}", info.meta.archive_name);
    println!("分卷数: {}", info.meta.total_volumes);
    println!("加密: {}", if info.meta.encrypted { "是" } else { "否" });

    let password = args
        .iter()
        .position(|a| a == "--password")
        .and_then(|p| args.get(p + 1).cloned());
    let dest = args
        .iter()
        .position(|a| a == "--dest")
        .and_then(|p| args.get(p + 1).map(PathBuf::from))
        .unwrap_or_else(|| {
            exe.parent()
                .map(|d| d.join(&info.meta.archive_name))
                .unwrap_or_else(|| PathBuf::from(&info.meta.archive_name))
        });
    println!("解压到: {}", dest.display());

    let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut prog = |p: ExtractProgress| {
        if last.elapsed() >= std::time::Duration::from_millis(400) {
            last = std::time::Instant::now();
            eprintln!(
                "进度 {}/{} 文件, {}/{} 字节",
                p.files_done, p.total_files, p.bytes, p.total_bytes
            );
        }
    };
    let cancel = AtomicBool::new(false);
    let opts = ExtractOptions {
        sfx_path: exe,
        dest,
        password,
    };
    match run_extraction(&opts, &mut prog, &cancel) {
        Ok(r) => {
            println!("OK files={} bytes={}", r.files, r.bytes);
            0
        }
        Err(CoreError::MissingVolumes { missing, corrupt }) => {
            for m in &missing {
                println!("MISSING {m}");
            }
            for c in &corrupt {
                println!("CORRUPT {c}");
            }
            eprintln!("错误: 分卷缺失或不完整");
            2
        }
        Err(CoreError::WrongPassword) => {
            eprintln!("错误: 密码错误");
            3
        }
        Err(e) => {
            eprintln!("错误: {e}");
            1
        }
    }
}

fn info_mode() -> i32 {
    let exe = sfx_path();
    match parse_sfx(&exe) {
        Ok(info) => {
            let meta = serde_json::to_string_pretty(&info.meta).unwrap_or_default();
            println!("{meta}");
            println!("stub_len={}, data_len={}", info.stub_len, info.data_len);
            0
        }
        Err(_) => {
            eprintln!("错误: 不是有效的 JYZip 分卷压缩文件");
            1
        }
    }
}

// ---------------------------------------------------------------------------
// 工具函数
// ---------------------------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn msg_box(owner: HWND, text: &str, caption: &str, style: MESSAGEBOX_STYLE) {
    let t = wide(text);
    let c = wide(caption);
    unsafe {
        MessageBoxW(owner, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), style);
    }
}

fn read_text(h: HWND) -> String {
    if h.is_invalid() {
        return String::new();
    }
    let mut buf = vec![0u16; 1024];
    unsafe {
        let n = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

fn set_text(h: HWND, text: &str) {
    if h.is_invalid() {
        return;
    }
    let t = wide(text);
    unsafe {
        SetWindowTextW(h, PCWSTR(t.as_ptr())).ok();
    }
}

// ---------------------------------------------------------------------------
// GUI 状态
// ---------------------------------------------------------------------------

const ID_PASSWORD: i32 = 1001;
const ID_DEST: i32 = 1002;
const ID_BROWSE: i32 = 1003;
const ID_START: i32 = 1004;
const ID_PROGRESS: i32 = 1005;
const ID_STATUS: i32 = 1006;
const ID_DETAIL: i32 = 1007;
const ID_TITLE: i32 = 1008;
const ID_PW_LABEL: i32 = 1009;
const ID_DEST_LABEL: i32 = 1010;

#[derive(PartialEq)]
enum Screen {
    Ready,
    Working,
    Done,
}

enum Msg {
    Progress(ExtractProgress),
    Done(u64, u64),
    Fail(String),
    WrongPassword,
    Cancelled,
}

struct App {
    hwnd: HWND,
    sfx_path: PathBuf,
    meta: VolumeMeta,
    screen: Screen,
    encrypted: bool,
    pw_edit: HWND,
    dest_edit: HWND,
    browse_btn: HWND,
    start_btn: HWND,
    progress: HWND,
    status: HWND,
    detail: HWND,
    title: HWND,
    font: HFONT,
    bg: HBRUSH,
    rx: Option<mpsc::Receiver<Msg>>,
    cancel: Option<Arc<AtomicBool>>,
}

impl App {
    fn dest_text(&self) -> String {
        read_text(self.dest_edit)
    }

    /// 恢复可操作状态（Ready）。
    fn enable_inputs(&self) {
        unsafe {
            let _ = EnableWindow(self.start_btn, true);
            let _ = EnableWindow(self.dest_edit, true);
            let _ = EnableWindow(self.browse_btn, true);
            if !self.pw_edit.is_invalid() {
                let _ = EnableWindow(self.pw_edit, true);
            }
        }
    }

    fn disable_inputs(&self) {
        unsafe {
            let _ = EnableWindow(self.start_btn, false);
            let _ = EnableWindow(self.dest_edit, false);
            let _ = EnableWindow(self.browse_btn, false);
            if !self.pw_edit.is_invalid() {
                let _ = EnableWindow(self.pw_edit, false);
            }
        }
    }

    /// 缺卷/损坏时切换成提示状态并禁用解压。
    fn show_missing(&self, missing: &[String], corrupt: &[String]) {
        let mut s = String::from("请把所有分卷文件放到与本程序相同的文件夹中：\r\n");
        s.push_str(
            &self
                .sfx_path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        );
        s.push_str("\r\n\r\n");
        for m in missing {
            s.push_str(&format!("缺失: {m}\r\n"));
        }
        for c in corrupt {
            s.push_str(&format!("损坏: {c}\r\n"));
        }
        set_text(self.status, "⚠ 分卷不完整，无法解压");
        set_text(self.detail, &s);
        unsafe {
            let _ = EnableWindow(self.start_btn, false);
        }
    }

    fn start_extract(&mut self) {
        let dest = self.dest_text();
        if dest.trim().is_empty() {
            msg_box(
                self.hwnd,
                "请填写解压位置。",
                "JYZip 自解压",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        let password = if self.encrypted {
            let pw = read_text(self.pw_edit);
            if pw.is_empty() {
                msg_box(
                    self.hwnd,
                    "请输入密码。",
                    "JYZip 自解压",
                    MB_OK | MB_ICONWARNING,
                );
                return;
            }
            Some(pw)
        } else {
            None
        };

        let (tx, rx) = mpsc::channel::<Msg>();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.rx = Some(rx);
        self.screen = Screen::Working;
        set_text(self.status, "正在准备解压…");
        set_text(self.detail, "");
        unsafe {
            SendMessageW(self.progress, PBM_SETPOS, WPARAM(0), LPARAM(0));
        }
        self.disable_inputs();

        let opts = ExtractOptions {
            sfx_path: self.sfx_path.clone(),
            dest: PathBuf::from(&dest),
            password,
        };
        std::thread::spawn(move || {
            let mut prog = |p: ExtractProgress| {
                let _ = tx.send(Msg::Progress(p));
            };
            match run_extraction(&opts, &mut prog, &cancel) {
                Ok(r) => {
                    let _ = tx.send(Msg::Done(r.files, r.bytes));
                }
                Err(CoreError::WrongPassword) => {
                    let _ = tx.send(Msg::WrongPassword);
                }
                Err(CoreError::Cancelled) => {
                    let _ = tx.send(Msg::Cancelled);
                }
                Err(e) => {
                    let _ = tx.send(Msg::Fail(e.to_string()));
                }
            }
        });
    }

    /// 轮询工作线程消息。
    fn pump(&mut self) {
        let Some(rx) = self.rx.take() else {
            return;
        };
        let mut keep = true;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Progress(p) => {
                    let pos = if p.total_bytes > 0 {
                        (p.bytes as f64 / p.total_bytes as f64 * 100.0) as i32
                    } else {
                        0
                    };
                    unsafe {
                        SendMessageW(
                            self.progress,
                            PBM_SETPOS,
                            WPARAM(pos.max(0) as usize),
                            LPARAM(0),
                        );
                    }
                    set_text(
                        self.status,
                        &format!(
                            "正在解压 {}/{} 个文件（{}%）",
                            p.files_done, p.total_files, pos
                        ),
                    );
                }
                Msg::Done(files, bytes) => {
                    keep = false;
                    self.screen = Screen::Done;
                    unsafe {
                        SendMessageW(self.progress, PBM_SETPOS, WPARAM(100), LPARAM(0));
                    }
                    set_text(self.status, "✔ 解压完成");
                    set_text(
                        self.detail,
                        &format!(
                            "共 {} 个文件，{}\r\n解压到：{}\r\n\r\n可以关闭本程序了。",
                            files,
                            jyzip_core::human_size(bytes),
                            self.dest_text()
                        ),
                    );
                    self.enable_inputs();
                    unsafe {
                        let _ = EnableWindow(self.start_btn, false);
                    }
                    set_text(self.start_btn, "已完成");
                }
                Msg::WrongPassword => {
                    keep = false;
                    self.screen = Screen::Ready;
                    set_text(self.status, "✘ 密码错误");
                    set_text(self.detail, "密码错误，请重新输入。");
                    self.enable_inputs();
                    if !self.pw_edit.is_invalid() {
                        set_text(self.pw_edit, "");
                        unsafe {
                            let _ = SetFocus(self.pw_edit);
                        }
                    }
                }
                Msg::Cancelled => {
                    keep = false;
                    self.screen = Screen::Ready;
                    set_text(self.status, "已取消");
                    set_text(self.detail, "");
                    self.enable_inputs();
                }
                Msg::Fail(e) => {
                    keep = false;
                    self.screen = Screen::Ready;
                    set_text(self.status, "✘ 解压失败");
                    set_text(self.detail, &e);
                    self.enable_inputs();
                }
            }
        }
        if keep {
            self.rx = Some(rx);
        }
    }

    /// 选择解压目录：用系统原生文件夹选择框，不引入任何第三方对话框库。
    fn browse_dest(&self) {
        let title = wide("选择解压位置");
        let mut buf = [0u16; 260];
        let bi = BROWSEINFOW {
            hwndOwner: self.hwnd,
            pidlRoot: std::ptr::null_mut(),
            pszDisplayName: windows::core::PWSTR(buf.as_mut_ptr()),
            lpszTitle: PCWSTR(title.as_ptr()),
            ulFlags: 0x0000_0041, // BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE
            lpfn: None,
            lParam: LPARAM(0),
            iImage: 0,
        };
        unsafe {
            let pidl = SHBrowseForFolderW(&bi);
            if pidl.is_null() {
                return;
            }
            let mut path = [0u16; 260];
            if SHGetPathFromIDListW(pidl, &mut path).as_bool() {
                let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
                let s = String::from_utf16_lossy(&path[..end]);
                set_text(self.dest_edit, &s);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 窗口过程
// ---------------------------------------------------------------------------

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let notify = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            if !ptr.is_null() {
                let app = &mut *ptr;
                match id {
                    ID_START => {
                        if app.screen == Screen::Ready {
                            app.start_extract();
                        }
                    }
                    ID_BROWSE => app.browse_dest(),
                    ID_PASSWORD if notify == 1 => {
                        // 密码框里按回车 = 点开始解压
                        if app.screen == Screen::Ready {
                            app.start_extract();
                        }
                    }
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            if !ptr.is_null() {
                let app = &*ptr;
                if app.screen == Screen::Working {
                    // 解压中 → 先请求取消，等清理完成再关窗
                    if let Some(c) = &app.cancel {
                        c.store(true, Ordering::Relaxed);
                    }
                    msg_box(
                        hwnd,
                        "正在取消解压，请稍候…",
                        "JYZip 自解压",
                        MB_OK | MB_ICONINFORMATION,
                    );
                    return LRESULT(0);
                }
            }
            DestroyWindow(hwnd).ok();
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------------------
// GUI 主流程
// ---------------------------------------------------------------------------

fn run_gui() {
    let exe = sfx_path();
    // 解析失败：先用消息框讲清楚，不留白屏
    let info = match parse_sfx(&exe) {
        Ok(i) => i,
        Err(_) => {
            msg_box(
                HWND::default(),
                "这不是 JYZip 分卷压缩的主文件。\n\n\
                 JYZip 生成的第一个分卷（.exe）自带解压功能，请双击那个 .exe 文件。",
                "JYZip 自解压",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
    };

    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();

    let hinstance: HINSTANCE = unsafe {
        match GetModuleHandleW(None) {
            Ok(h) => h.into(),
            Err(_) => HINSTANCE::default(),
        }
    };

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_PROGRESS_CLASS,
        };
        let _ = InitCommonControlsEx(&icc);

        let cls = wide("JYZipSfxWindow");
        let wc = WNDCLASSW {
            style: Default::default(),
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: Default::default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(COLORREF(0x00F0_F0F0)),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(cls.as_ptr()),
        };
        if RegisterClassW(&wc) == 0 {
            msg_box(
                HWND::default(),
                "窗口注册失败，程序无法启动。",
                "JYZip 自解压",
                MB_OK | MB_ICONERROR,
            );
            return;
        }

        let title = wide("JYZip 自解压");
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            580,
            470,
            HWND::default(),
            HMENU::default(),
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(_) => {
                msg_box(
                    HWND::default(),
                    "创建窗口失败，程序无法启动。",
                    "JYZip 自解压",
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        };

        let font = CreateFontW(
            -15,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            134,
            0,
            0,
            0,
            0,
            windows::core::w!("Microsoft YaHei UI"),
        );

        let default_dest = dir
            .join(&info.meta.archive_name)
            .to_string_lossy()
            .into_owned();

        let mut app = Box::new(App {
            hwnd,
            sfx_path: exe.clone(),
            meta: info.meta.clone(),
            screen: Screen::Ready,
            encrypted: info.meta.encrypted,
            pw_edit: HWND::default(),
            dest_edit: HWND::default(),
            browse_btn: HWND::default(),
            start_btn: HWND::default(),
            progress: HWND::default(),
            status: HWND::default(),
            detail: HWND::default(),
            title: HWND::default(),
            font,
            bg: Default::default(),
            rx: None,
            cancel: None,
        });

        app.bg = CreateSolidBrush(COLORREF(0x00F0_F0F0));
        build_controls(&mut app, hinstance, &default_dest);

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app) as isize);

        {
            let app = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App);
            match jyzip_core::sfx::check_volumes(&info.meta, &dir) {
                Ok(()) => {
                    set_text(
                        app.detail,
                        &format!(
                            "{} 个分卷 · 原始数据 {} · 由 {} 创建",
                            info.meta.total_volumes,
                            jyzip_core::human_size(info.meta.total_size),
                            info.meta.creator
                        ),
                    );
                    set_text(app.status, "准备就绪");
                }
                Err(CoreError::MissingVolumes { missing, corrupt }) => {
                    app.show_missing(&missing, &corrupt);
                }
                Err(e) => {
                    set_text(app.status, "⚠ 无法读取分卷信息");
                    set_text(app.detail, &e.to_string());
                }
            }
            if !app.pw_edit.is_invalid() {
                let _ = SetFocus(app.pw_edit);
            }
        }

        let _ = ShowWindow(hwnd, SW_SHOW);
        layout(hwnd);

        // 消息循环：PeekMessage 非阻塞取消息 + 轮询工作线程
        let mut msg = MSG::default();
        loop {
            let got = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE);
            if got.as_bool() {
                if msg.message == WM_QUIT {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            } else {
                let app = &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App);
                if app.rx.is_some() {
                    app.pump();
                    std::thread::sleep(std::time::Duration::from_millis(40));
                } else {
                    let _ = WaitMessage();
                }
            }
        }

        // 清理
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if !p.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let boxed = Box::from_raw(p);
            let _ = DeleteObject(boxed.font);
            let _ = DeleteObject(boxed.bg);
        }
    }
}

/// 创建子控件。样式统一用 u32 组合，避免各处 newtype 混用。
fn build_controls(app: &mut App, hinstance: HINSTANCE, dest: &str) {
    let parent = app.hwnd;
    let font_w = app.font.0 as usize;

    unsafe {
        // 静态文本（SS_LEFT = 0）
        let mk = |text: &str, cls: PCWSTR, style: u32, id: i32| -> HWND {
            let t = wide(text);
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                cls,
                PCWSTR(t.as_ptr()),
                WINDOW_STYLE(style | WS_CHILD.0 | WS_VISIBLE.0),
                0,
                0,
                10,
                10,
                parent,
                HMENU(id as *mut core::ffi::c_void),
                hinstance,
                None,
            )
            .unwrap_or_default();
            SendMessageW(h, WM_SETFONT, WPARAM(font_w), LPARAM(1));
            h
        };

        app.title = mk(&app.meta.archive_name, windows::core::w!("STATIC"), 0, ID_TITLE);

        if app.encrypted {
            mk("密码：", windows::core::w!("STATIC"), 0, ID_PW_LABEL);
            app.pw_edit = mk(
                "",
                windows::core::w!("EDIT"),
                WS_BORDER.0 | WS_TABSTOP.0 | ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32,
                ID_PASSWORD,
            );
        }

        mk("解压到：", windows::core::w!("STATIC"), 0, ID_DEST_LABEL);
        app.dest_edit = mk(
            dest,
            windows::core::w!("EDIT"),
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            ID_DEST,
        );
        app.browse_btn = mk(
            "浏览…",
            windows::core::w!("BUTTON"),
            (BS_PUSHBUTTON as u32) | WS_TABSTOP.0,
            ID_BROWSE,
        );

        app.progress = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("msctls_progress32"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            0,
            0,
            10,
            10,
            parent,
            HMENU(ID_PROGRESS as *mut core::ffi::c_void),
            hinstance,
            None,
        )
        .unwrap_or_default();
        SendMessageW(app.progress, PBM_SETRANGE32, WPARAM(0), LPARAM(100));

        app.status = mk("准备就绪", windows::core::w!("STATIC"), 0, ID_STATUS);
        // 详情/错误用只读多行编辑框：能自动换行、可滚动、可复制错误信息
        app.detail = mk(
            "",
            windows::core::w!("EDIT"),
            WS_BORDER.0 | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
            ID_DETAIL,
        );
        app.start_btn = mk(
            "开始解压",
            windows::core::w!("BUTTON"),
            (BS_DEFPUSHBUTTON as u32) | WS_TABSTOP.0,
            ID_START,
        );
    }
}

/// 按客户区尺寸重新布局（固定布局：窗口不可缩放，避免文字截断）。
fn layout(hwnd: HWND) {
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_err() {
            return;
        }
        let w = rc.right - rc.left;
        let pad = 20;
        let content = w - pad * 2;
        let get = |id: i32| GetDlgItem(hwnd, id).unwrap_or_default();

        let mut y = 16;
        MoveWindow(get(ID_TITLE), pad, y, content, 28, true).ok();
        y += 36;

        if !get(ID_PASSWORD).is_invalid() {
            MoveWindow(get(ID_PW_LABEL), pad, y + 4, 56, 20, true).ok();
            MoveWindow(get(ID_PASSWORD), pad + 60, y, 260, 26, true).ok();
            y += 40;
        }

        MoveWindow(get(ID_DEST_LABEL), pad, y + 4, 70, 20, true).ok();
        y += 24;
        MoveWindow(get(ID_DEST), pad, y, content - 90, 26, true).ok();
        MoveWindow(get(ID_BROWSE), pad + content - 82, y, 82, 26, true).ok();
        y += 42;

        MoveWindow(get(ID_PROGRESS), pad, y, content, 20, true).ok();
        y += 32;

        MoveWindow(get(ID_STATUS), pad, y, content, 24, true).ok();
        y += 28;

        MoveWindow(get(ID_DETAIL), pad, y, content, 104, true).ok();
        y += 114;

        MoveWindow(get(ID_START), pad, y, 140, 36, true).ok();
    }
}
