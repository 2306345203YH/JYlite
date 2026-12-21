//! JYZip 核心引擎：ZIP 压缩 + 分卷 + SFX（自解压 EXE）生成与解压。
//!
//! 分卷布局：
//! - 第一个分卷：`<名称>.exe`（自解压程序 = 解压桩 + 第一块数据 + 元数据 trailer）
//! - 其余分卷：`<名称>.part002`、`<名称>.part003` …

pub mod compress;
pub mod errors;
pub mod extract;
pub mod sfx;

pub use errors::{CoreError, CoreResult};

pub const APP_NAME: &str = "JYZip";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// 解压桩程序文件名（与主程序同目录分发）。
pub const SFX_STUB_NAME: &str = "jyzip_sfx.exe";
/// 右键菜单 COM 组件的 CLSID（u128 形式）。
pub const SHELL_EXT_CLSID: u128 = 0xB6A4C3D2_91E7_4F8A_B2C5_3D9E8F7A6B54;

/// 把字节数格式化成易读的大小。
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0usize;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// 由 CLSID u128 生成注册表字符串形式，如 `{B6A4C3D2-...}`。
/// 字节序与 windows-core 的 `GUID::from_u128` 一致（data4 为大端）。
pub fn clsid_string() -> String {
    let v = SHELL_EXT_CLSID;
    let a = (v >> 96) as u32;
    let b = (v >> 80) as u16;
    let c = (v >> 64) as u16;
    let d = (v >> 56) as u8;
    let e = (v >> 48) as u8;
    let f = v as u64 & 0xFFFF_FFFF_FFFF;
    format!("{{{a:08X}-{b:04X}-{c:04X}-{d:02X}{e:02X}-{f:012X}}}")
}
