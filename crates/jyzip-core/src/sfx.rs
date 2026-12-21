//! SFX（自解压 EXE）文件布局：
//!
//! ```text
//! [解压桩程序 stub][第一块数据 chunk1][元数据 JSON][meta_len u64 LE][data_len u64 LE][MAGIC 16B]
//! ```
//!
//! 解压桩在运行时从文件末尾反向解析出元数据与第一块数据的位置。

use crate::errors::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// 追加在 SFX 文件末尾的 16 字节魔数。
pub const TRAILER_MAGIC: &[u8; 16] = b"JYZipSFX-VOL-01\0";
/// trailer 固定占用：meta_len(8) + data_len(8) + magic(16)。
pub const TRAILER_FIXED: u64 = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeFile {
    /// 分卷文件名（不含路径）。第一个分卷是 .exe。
    pub name: String,
    /// 分卷大小（字节）。第一个分卷的大小在生成 SFX 时回填。
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeMeta {
    pub version: u32,
    /// 压缩包显示名（不含扩展名）。
    pub archive_name: String,
    /// 是否使用密码（AES-256 加密的 ZIP）。
    pub encrypted: bool,
    pub total_volumes: u32,
    /// 所有分卷携带的数据总量（即原始 zip 大小，不含 stub/元数据开销）。
    pub total_size: u64,
    pub volumes: Vec<VolumeFile>,
    pub creator: String,
}

#[derive(Debug, Clone)]
pub struct SfxInfo {
    /// 解压桩占用的字节数（即第一块数据在文件中的起始偏移）。
    pub stub_len: u64,
    /// 第一块数据的长度。
    pub data_len: u64,
    pub meta: VolumeMeta,
}

/// 解析一个 SFX exe（或任何追加了 JYZip trailer 的文件）。
pub fn parse_sfx(path: &Path) -> CoreResult<SfxInfo> {
    let len = fs::metadata(path).map_err(CoreError::Io)?.len();
    if len < TRAILER_FIXED + 16 {
        return Err(CoreError::NotSfx);
    }
    let mut f = fs::File::open(path).map_err(CoreError::Io)?;

    // 末尾 16 字节魔数
    use std::io::{Seek, SeekFrom};
    f.seek(SeekFrom::End(-16)).map_err(CoreError::Io)?;
    let mut magic = [0u8; 16];
    f.read_exact(&mut magic).map_err(CoreError::Io)?;
    if &magic != TRAILER_MAGIC {
        return Err(CoreError::NotSfx);
    }

    // 倒数第 17~32 字节：meta_len + data_len
    f.seek(SeekFrom::End(-(TRAILER_FIXED as i64)))
        .map_err(CoreError::Io)?;
    let mut tail = [0u8; 32];
    f.read_exact(&mut tail).map_err(CoreError::Io)?;
    let meta_len = u64::from_le_bytes(tail[0..8].try_into().unwrap());
    let data_len = u64::from_le_bytes(tail[8..16].try_into().unwrap());

    if meta_len > len || data_len > len {
        return Err(CoreError::NotSfx);
    }
    if len < TRAILER_FIXED + meta_len + data_len {
        return Err(CoreError::NotSfx);
    }
    // 元数据不可能太大
    if meta_len > 8 * 1024 * 1024 {
        return Err(CoreError::NotSfx);
    }

    let meta_start = len - TRAILER_FIXED - meta_len;
    f.seek(SeekFrom::Start(meta_start)).map_err(CoreError::Io)?;
    let mut meta_bytes = vec![0u8; meta_len as usize];
    f.read_exact(&mut meta_bytes).map_err(CoreError::Io)?;
    let meta: VolumeMeta = serde_json::from_slice(&meta_bytes).map_err(|_| CoreError::NotSfx)?;

    let stub_len = len - TRAILER_FIXED - meta_len - data_len;
    Ok(SfxInfo {
        stub_len,
        data_len,
        meta,
    })
}

/// 生成 SFX exe：stub + 流式写入第一块数据 + 元数据 + trailer。
///
/// `meta.volumes[0].size`（exe 自身大小）通过定点迭代回填真实值。
pub fn build_sfx(
    stub_path: &Path,
    chunk1_src: &mut dyn Read,
    chunk1_len: u64,
    meta: &VolumeMeta,
    out: &Path,
    on_chunk: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> CoreResult<()> {
    let stub_len = fs::metadata(stub_path).map_err(CoreError::Io)?.len();
    let mut meta = meta.clone();
    for _ in 0..4 {
        let json_len = serde_json::to_vec(&meta)
            .map_err(|e| CoreError::Message(format!("生成分卷元数据失败: {e}")))?
            .len() as u64;
        let exe_size = stub_len + chunk1_len + json_len + TRAILER_FIXED;
        if meta.volumes[0].size == exe_size {
            break;
        }
        meta.volumes[0].size = exe_size;
    }
    let json = serde_json::to_vec(&meta)
        .map_err(|e| CoreError::Message(format!("生成分卷元数据失败: {e}")))?;

    let mut out_f = fs::File::create(out).map_err(CoreError::Io)?;

    // 1) 写入解压桩
    let mut stub_f = fs::File::open(stub_path).map_err(CoreError::Io)?;
    std::io::copy(&mut stub_f, &mut out_f).map_err(CoreError::Io)?;

    // 2) 流式写入第一块数据
    copy_exact(chunk1_src, &mut out_f, chunk1_len, on_chunk, cancel)?;

    // 3) 元数据 + trailer
    out_f.write_all(&json).map_err(CoreError::Io)?;
    out_f
        .write_all(&(json.len() as u64).to_le_bytes())
        .map_err(CoreError::Io)?;
    out_f
        .write_all(&chunk1_len.to_le_bytes())
        .map_err(CoreError::Io)?;
    out_f.write_all(TRAILER_MAGIC).map_err(CoreError::Io)?;
    out_f.flush().map_err(CoreError::Io)?;
    Ok(())
}

/// 检查所有分卷是否齐全且大小正确（第一个分卷是正在运行的 exe 自身，跳过）。
pub fn check_volumes(meta: &VolumeMeta, dir: &Path) -> CoreResult<()> {
    let mut missing = Vec::new();
    let mut corrupt = Vec::new();
    for (i, v) in meta.volumes.iter().enumerate() {
        if i == 0 {
            continue;
        }
        let p = dir.join(&v.name);
        match fs::metadata(&p) {
            Err(_) => missing.push(v.name.clone()),
            Ok(m) if m.len() != v.size => corrupt.push(v.name.clone()),
            Ok(_) => {}
        }
    }
    if !missing.is_empty() || !corrupt.is_empty() {
        return Err(CoreError::MissingVolumes { missing, corrupt });
    }
    Ok(())
}

/// 从 `src` 精确复制 `left` 字节到 `dst`，带进度回调与取消检查。
pub fn copy_exact(
    src: &mut dyn Read,
    dst: &mut dyn Write,
    mut left: u64,
    on_chunk: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> CoreResult<()> {
    let mut buf = vec![0u8; 1 << 20];
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::Cancelled);
        }
        let want = left.min(buf.len() as u64) as usize;
        let n = src.read(&mut buf[..want])?;
        if n == 0 {
            return Err(CoreError::Message("数据流意外结束，源文件可能已被修改".into()));
        }
        dst.write_all(&buf[..n]).map_err(CoreError::Io)?;
        left -= n as u64;
        on_chunk(n as u64);
    }
    Ok(())
}
