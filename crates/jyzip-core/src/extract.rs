//! 解压：把 SFX exe 中的第一块数据与后续分卷拼成完整的 ZIP 流后解压。
//!
//! 使用支持 Seek 的 `ConcatReader` 随机访问"逻辑拼接"的 ZIP 数据，
//! 无需把所有分卷合并成临时文件。

use crate::compress::check_cancel;
use crate::errors::{CoreError, CoreResult};
use crate::sfx;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use zip::ZipArchive;

#[derive(Debug, Clone)]
pub struct ExtractOptions {
    /// 第一个分卷（自解压 exe）路径。
    pub sfx_path: PathBuf,
    /// 解压目标目录。
    pub dest: PathBuf,
    /// 密码（加密包必填）。
    pub password: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ExtractProgress {
    pub files_done: u64,
    pub total_files: u64,
    pub bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct ExtractReport {
    pub files: u64,
    pub bytes: u64,
}

struct Part {
    path: PathBuf,
    offset: u64,
    len: u64,
}

/// 把多个物理文件按 [offset, offset+len) 拼接成一个逻辑只读流。
struct ConcatReader {
    parts: Vec<Part>,
    starts: Vec<u64>,
    total: u64,
    pos: u64,
    cur: Option<(usize, fs::File)>,
}

impl ConcatReader {
    fn new(parts: Vec<Part>) -> Self {
        let mut starts = Vec::with_capacity(parts.len());
        let mut acc = 0u64;
        for p in &parts {
            starts.push(acc);
            acc += p.len;
        }
        ConcatReader {
            parts,
            starts,
            total: acc,
            pos: 0,
            cur: None,
        }
    }

    fn part_for(&self, pos: u64) -> usize {
        match self.starts.iter().rposition(|&s| s <= pos) {
            Some(i) => i,
            None => 0,
        }
    }
}

impl Read for ConcatReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos >= self.total {
                return Ok(0);
            }
            let idx = self.part_for(self.pos);
            let (start, plen) = (self.starts[idx], self.parts[idx].len);
            let within = self.pos - start;
            if within >= plen {
                // 恰好落在本卷末尾，跳到下一卷
                self.pos = start + plen;
                continue;
            }
            let can_read = ((plen - within) as usize).min(buf.len());
            if self.cur.as_ref().map(|(i, _)| *i) != Some(idx) {
                let path = self.parts[idx].path.clone();
                let f = fs::File::open(path)?;
                self.cur = Some((idx, f));
            }
            let f = &mut self.cur.as_mut().unwrap().1;
            f.seek(SeekFrom::Start(self.parts[idx].offset + within))?;
            let mut filled = 0usize;
            while filled < can_read {
                let n = f.read(&mut buf[filled..can_read])?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            self.pos += filled as u64;
            return Ok(filled);
        }
    }
}

impl Seek for ConcatReader {
    fn seek(&mut self, s: SeekFrom) -> std::io::Result<u64> {
        let target: i128 = match s {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
            SeekFrom::End(d) => self.total as i128 + d as i128,
        };
        self.pos = target.clamp(0, self.total as i128) as u64;
        Ok(self.pos)
    }
}

/// 执行解压。密码错误返回 `CoreError::WrongPassword`，缺卷返回 `MissingVolumes`。
pub fn run_extraction(
    opts: &ExtractOptions,
    progress: &mut dyn FnMut(ExtractProgress),
    cancel: &AtomicBool,
) -> CoreResult<ExtractReport> {
    let info = sfx::parse_sfx(&opts.sfx_path)?;
    let dir = opts.sfx_path.parent().unwrap_or(Path::new("."));
    sfx::check_volumes(&info.meta, dir)?;

    // 拼接读取器：第一块在 exe 内部，其余来自分卷文件
    let mut parts = Vec::with_capacity(info.meta.volumes.len());
    parts.push(Part {
        path: opts.sfx_path.clone(),
        offset: info.stub_len,
        len: info.data_len,
    });
    for v in info.meta.volumes.iter().skip(1) {
        parts.push(Part {
            path: dir.join(&v.name),
            offset: 0,
            len: v.size,
        });
    }
    let reader = ConcatReader::new(parts);
    let mut archive = ZipArchive::new(reader)?;

    let total_files = archive.len() as u64;
    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        if let Ok(f) = archive.by_index(i) {
            total_bytes += f.size();
        }
    }

    fs::create_dir_all(&opts.dest).map_err(CoreError::Io)?;
    let pw: Option<Vec<u8>> = opts.password.as_ref().map(|s| s.as_bytes().to_vec());

    let mut files_done = 0u64;
    let mut bytes = 0u64;
    for i in 0..archive.len() {
        check_cancel(cancel)?;
        let mut entry = if info.meta.encrypted {
            let pw_ref = pw.as_deref().unwrap_or(&[]);
            archive.by_index_decrypt(i, pw_ref)?
        } else {
            archive.by_index(i)?
        };
        let name: PathBuf = entry
            .enclosed_name()
            .ok_or_else(|| {
                CoreError::Message(format!("压缩包内包含不安全的路径: {}", entry.name()))
            })?
            .into();
        let out_path = opts.dest.join(&name);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(CoreError::Io)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(CoreError::Io)?;
            }
            let mut out = fs::File::create(&out_path).map_err(CoreError::Io)?;
            let mut buf = vec![0u8; 1 << 20];
            let mut left = entry.size();
            // 要点：zip crate 的 Crc32Reader 只在底层读取「返回 0 字节」时才比对 CRC32。
            // 因此解压循环必须一直读到真正的 EOF，不能因为 left == 0 就跳出；
            // 否则「分卷内容损坏但文件大小不变」的未加密包会被静默解压成坏文件。
            loop {
                check_cancel(cancel)?;
                // left > 0 时读剩余数据；left == 0 时做一次 1 字节的 EOF 探针触发 CRC 校验
                let want = if left > 0 {
                    left.min(buf.len() as u64) as usize
                } else {
                    1
                };
                let n = match entry.read(&mut buf[..want]) {
                    Ok(n) => n,
                    Err(e) => {
                        // 校验失败/数据流错误：删掉写了一半的文件，避免留下坏文件冒充成功
                        let _ = out.flush();
                        drop(out);
                        let _ = fs::remove_file(&out_path);
                        return Err(CoreError::Io(e));
                    }
                };
                if n == 0 {
                    if left > 0 {
                        // 数据流提前结束：分卷缺失/损坏/被截断，必须报错而不是静默成功
                        let _ = out.flush();
                        drop(out);
                        let _ = fs::remove_file(&out_path);
                        return Err(CoreError::Message(format!(
                            "文件数据不完整: {}（已解出 {}/{} 字节，分卷可能缺失或损坏）",
                            name.display(),
                            entry.size() - left,
                            entry.size()
                        )));
                    }
                    // 正常 EOF，CRC32 已在上面这次读取中校验通过
                    break;
                }
                if left == 0 {
                    // 声明大小之外还有多余数据，说明元数据与实际内容不一致
                    let _ = out.flush();
                    drop(out);
                    let _ = fs::remove_file(&out_path);
                    return Err(CoreError::Message(format!(
                        "文件数据异常: {}（实际内容多于声明的 {} 字节）",
                        name.display(),
                        entry.size()
                    )));
                }
                out.write_all(&buf[..n]).map_err(CoreError::Io)?;
                bytes += n as u64;
                left -= n as u64;
            }
            out.flush().map_err(CoreError::Io)?;
        }
        files_done += 1;
        progress(ExtractProgress {
            files_done,
            total_files,
            bytes,
            total_bytes,
        });
    }

    Ok(ExtractReport {
        files: files_done,
        bytes,
    })
}
