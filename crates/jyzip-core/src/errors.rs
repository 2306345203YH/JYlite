//! 统一错误类型。

use std::fmt;
use std::io;
use std::path::PathBuf;

#[derive(Debug)]
pub enum CoreError {
    /// 不是有效的 JYZip 自解压文件（缺少分卷元数据）。
    NotSfx,
    /// 找不到解压桩程序（jyzip_sfx.exe）。
    StubMissing(PathBuf),
    /// 分卷缺失或大小不符。
    MissingVolumes {
        missing: Vec<String>,
        corrupt: Vec<String>,
    },
    /// 密码错误。
    WrongPassword,
    /// 用户取消。
    Cancelled,
    Io(io::Error),
    Zip(zip::result::ZipError),
    Message(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::NotSfx => {
                write!(f, "这不是有效的 JYZip 分卷压缩文件（缺少分卷信息）")
            }
            CoreError::StubMissing(p) => write!(
                f,
                "找不到解压组件 jyzip_sfx.exe（期望位置: {}），请重新安装 JYZip",
                p.display()
            ),
            CoreError::MissingVolumes { missing, corrupt } => {
                let mut s = String::new();
                if !missing.is_empty() {
                    s.push_str(&format!(
                        "缺少 {} 个分卷文件：\n{}",
                        missing.len(),
                        missing.join("\n")
                    ));
                }
                if !corrupt.is_empty() {
                    if !s.is_empty() {
                        s.push('\n');
                    }
                    s.push_str(&format!(
                        "以下分卷大小不符（可能不完整或已损坏）：\n{}",
                        corrupt.join("\n")
                    ));
                }
                s.push_str("\n\n请确保所有分卷与主程序位于同一个文件夹中。");
                write!(f, "{s}")
            }
            CoreError::WrongPassword => write!(f, "密码错误，或文件已损坏"),
            CoreError::Cancelled => write!(f, "操作已取消"),
            CoreError::Io(e) => write!(f, "文件读写错误: {e}"),
            CoreError::Zip(e) => write!(f, "压缩档案错误: {e}"),
            CoreError::Message(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CoreError::Io(e) => Some(e),
            CoreError::Zip(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for CoreError {
    fn from(e: io::Error) -> Self {
        CoreError::Io(e)
    }
}

impl From<zip::result::ZipError> for CoreError {
    fn from(e: zip::result::ZipError) -> Self {
        match e {
            zip::result::ZipError::InvalidPassword => CoreError::WrongPassword,
            zip::result::ZipError::Io(io) => CoreError::Io(io),
            other => CoreError::Zip(other),
        }
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
