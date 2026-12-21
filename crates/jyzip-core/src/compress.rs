//! 压缩 + 分卷 + SFX 生成。
//!
//! 流程：收集文件 → 生成临时 ZIP（可选 AES-256 加密）→ 切分为分卷
//! （第一个分卷 = 解压桩 + 第一块数据 + 元数据，即自解压 EXE）。

use crate::errors::{CoreError, CoreResult};
use crate::sfx::{self, VolumeFile, VolumeMeta};
use crate::{APP_NAME, APP_VERSION, SFX_STUB_NAME};
use std::collections::HashSet;
use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone)]
pub struct CompressOptions {
    /// 要压缩的文件 / 文件夹。
    pub items: Vec<PathBuf>,
    /// 输出目录。
    pub out_dir: PathBuf,
    /// 压缩包名称（不含扩展名）。
    pub archive_name: String,
    /// 每个分卷的大小（字节），最小 1 KiB。
    pub volume_size: u64,
    /// 密码（None = 不加密）。
    pub password: Option<String>,
    /// 解压桩路径覆盖（默认在主程序目录查找 jyzip_sfx.exe）。
    pub stub_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Collect,
    Compress,
    Split,
}

#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub stage: Stage,
    pub done: u64,
    pub total: u64,
}

pub fn check_cancel(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(CoreError::Cancelled)
    } else {
        Ok(())
    }
}

struct Entry {
    src: PathBuf,
    arc: String,
    is_dir: bool,
    size: u64,
}

fn sanitize_name(name: &str) -> CoreResult<String> {
    let mut s: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() {
        return Err(CoreError::Message("压缩包名称不能为空".into()));
    }
    if s.len() > 180 {
        s.truncate(180);
    }
    Ok(s)
}

/// 选择一个不与现有文件冲突的 exe 输出路径（重名时追加 _2、_3…）。
fn unique_target(out_dir: &Path, name: &str) -> (PathBuf, String) {
    let mut base = name.to_string();
    let mut n = 2u32;
    loop {
        let candidate = out_dir.join(format!("{base}.exe"));
        if !candidate.exists() {
            return (candidate, base);
        }
        base = format!("{name}_{n}");
        n += 1;
    }
}

/// 在主程序目录查找解压桩。
pub fn find_stub() -> CoreResult<PathBuf> {
    let exe = std::env::current_exe().map_err(CoreError::Io)?;
    let dir = exe
        .parent()
        .ok_or_else(|| CoreError::Message("无法定位程序目录".into()))?;
    let stub = dir.join(SFX_STUB_NAME);
    if stub.exists() {
        return Ok(stub);
    }
    Err(CoreError::StubMissing(stub))
}

fn collect_entries(
    items: &[PathBuf],
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> CoreResult<(Vec<Entry>, u64)> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut total = 0u64;
    for item in items {
        check_cancel(cancel)?;
        let meta = fs::metadata(item)
            .map_err(|_| CoreError::Message(format!("路径不存在或不可访问: {}", item.display())))?;
        let item_name = item
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| CoreError::Message(format!("无效的路径: {}", item.display())))?;
        if meta.is_file() {
            entries.push(Entry {
                src: item.clone(),
                arc: item_name,
                is_dir: false,
                size: meta.len(),
            });
            total += meta.len();
        } else if meta.is_dir() {
            entries.push(Entry {
                src: item.clone(),
                arc: item_name.clone(),
                is_dir: true,
                size: 0,
            });
            for e in WalkDir::new(item).sort_by_file_name() {
                check_cancel(cancel)?;
                let e = e.map_err(|se| CoreError::Message(format!("遍历目录失败: {}", se)))?;
                if e.path() == item.as_path() {
                    continue;
                }
                let rel = e.path().strip_prefix(item.as_path()).unwrap();
                let rel_str = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                let em = e
                    .metadata()
                    .map_err(|se| CoreError::Message(format!("读取文件属性失败: {se}")))?;
                let is_dir = e.file_type().is_dir();
                if !is_dir {
                    total += em.len();
                }
                entries.push(Entry {
                    src: e.path().to_path_buf(),
                    arc: format!("{item_name}/{rel_str}"),
                    is_dir,
                    size: if is_dir { 0 } else { em.len() },
                });
            }
        } else {
            return Err(CoreError::Message(format!(
                "不支持的路径类型: {}",
                item.display()
            )));
        }
        progress(Progress {
            stage: Stage::Collect,
            done: entries.len() as u64,
            total: 0,
        });
    }
    if !entries.iter().any(|e| !e.is_dir) {
        return Err(CoreError::Message("没有可压缩的文件".into()));
    }
    Ok((entries, total))
}

/// 防止重名条目：追加 " (n)"。
fn unique_arc(arc: String, used: &mut HashSet<String>) -> String {
    if used.insert(arc.clone()) {
        return arc;
    }
    let (stem, ext) = match arc.rfind('.') {
        Some(i) if i > 0 => (arc[..i].to_string(), arc[i..].to_string()),
        _ => (arc.clone(), String::new()),
    };
    for n in 2..10000u32 {
        let cand = format!("{stem} ({n}){ext}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    format!("{stem} (重复){ext}")
}

fn write_zip(
    entries: &[Entry],
    zip_path: &Path,
    opts: &CompressOptions,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> CoreResult<u64> {
    let file = fs::File::create(zip_path).map_err(CoreError::Io)?;
    let mut options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(6))
        .large_file(true);
    if let Some(pw) = &opts.password {
        options = options.with_aes_encryption(zip::AesMode::Aes256, pw);
    }
    let mut writer = zip::ZipWriter::new(file);
    let total: u64 = entries.iter().map(|e| e.size).sum();
    let mut done = 0u64;
    let mut used = HashSet::new();
    for e in entries {
        check_cancel(cancel)?;
        let arc = unique_arc(e.arc.clone(), &mut used);
        if e.is_dir {
            writer
                .add_directory(arc, options)
                .map_err(CoreError::Zip)?;
        } else {
            writer.start_file(arc, options).map_err(CoreError::Zip)?;
            let mut src = fs::File::open(&e.src).map_err(CoreError::Io)?;
            let mut buf = vec![0u8; 1 << 20];
            loop {
                check_cancel(cancel)?;
                let n = src.read(&mut buf).map_err(CoreError::Io)?;
                if n == 0 {
                    break;
                }
                writer
                    .write_all(&buf[..n])
                    .map_err(CoreError::Io)?;
                done += n as u64;
                progress(Progress {
                    stage: Stage::Compress,
                    done,
                    total,
                });
            }
        }
    }
    writer.finish().map_err(CoreError::Zip)?;
    let len = fs::metadata(zip_path).map_err(CoreError::Io)?.len();
    Ok(len)
}

/// 执行压缩。返回生成的分卷路径（第一个是自解压 exe）。
pub fn run_compression(
    opts: &CompressOptions,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> CoreResult<Vec<PathBuf>> {
    if opts.volume_size < 1024 {
        return Err(CoreError::Message("分卷大小至少为 1 KB".into()));
    }
    let name = sanitize_name(&opts.archive_name)?;
    fs::create_dir_all(&opts.out_dir).map_err(CoreError::Io)?;
    let (exe_path, final_name) = unique_target(&opts.out_dir, &name);

    let result = compress_inner(opts, &exe_path, &final_name, progress, cancel);
    if result.is_err() {
        cleanup_volumes(&opts.out_dir, &final_name);
    }
    result
}

fn cleanup_volumes(out_dir: &Path, name: &str) {
    let _ = fs::remove_file(out_dir.join(format!("{name}.exe")));
    for i in 2..1_000_000u32 {
        let p = out_dir.join(format!("{name}.part{i:03}"));
        if p.exists() {
            let _ = fs::remove_file(p);
        } else {
            break;
        }
    }
    let _ = fs::remove_file(out_dir.join(format!(".{name}.jytmp")));
}

fn compress_inner(
    opts: &CompressOptions,
    exe_path: &Path,
    final_name: &str,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> CoreResult<Vec<PathBuf>> {
    let (entries, total_uncompressed) = collect_entries(&opts.items, progress, cancel)?;

    // 1) 生成临时 ZIP
    let tmp_zip = opts.out_dir.join(format!(".{final_name}.jytmp"));
    progress(Progress {
        stage: Stage::Compress,
        done: 0,
        total: total_uncompressed,
    });
    let zip_len = write_zip(&entries, &tmp_zip, opts, progress, cancel)?;

    // 2) 计算分卷布局
    let stub_path = match &opts.stub_path {
        Some(p) => p.clone(),
        None => find_stub()?,
    };
    let n_volumes = zip_len.div_ceil(opts.volume_size).max(1);
    let mut volumes: Vec<VolumeFile> = vec![VolumeFile {
        name: format!("{final_name}.exe"),
        size: 0,
    }];
    for k in 1..n_volumes {
        let start = k * opts.volume_size;
        let end = ((k + 1) * opts.volume_size).min(zip_len);
        volumes.push(VolumeFile {
            name: format!("{final_name}.part{:03}", k + 1),
            size: end - start,
        });
    }
    let meta = VolumeMeta {
        version: 1,
        archive_name: final_name.to_string(),
        encrypted: opts.password.is_some(),
        total_volumes: n_volumes as u32,
        total_size: zip_len,
        volumes,
        creator: format!("{APP_NAME} {APP_VERSION}"),
    };

    // 3) 依次写第一个分卷（SFX exe）与后续分卷
    progress(Progress {
        stage: Stage::Split,
        done: 0,
        total: zip_len,
    });
    let mut reader = BufReader::new(fs::File::open(&tmp_zip).map_err(CoreError::Io)?);
    let chunk1_len = opts.volume_size.min(zip_len);
    let mut split_done: u64 = 0;
    sfx::build_sfx(
        &stub_path,
        &mut reader,
        chunk1_len,
        &meta,
        exe_path,
        &mut |n| {
            split_done += n;
            progress(Progress {
                stage: Stage::Split,
                done: split_done,
                total: zip_len,
            });
        },
        cancel,
    )?;
    for k in 1..n_volumes {
        check_cancel(cancel)?;
        let path = opts.out_dir.join(format!("{final_name}.part{:03}", k + 1));
        let mut out = fs::File::create(&path).map_err(CoreError::Io)?;
        sfx::copy_exact(
            &mut reader,
            &mut out,
            meta.volumes[k as usize].size,
            &mut |n| {
                split_done += n;
                progress(Progress {
                    stage: Stage::Split,
                    done: split_done,
                    total: zip_len,
                });
            },
            cancel,
        )?;
    }

    // 4) 清理临时文件
    let _ = fs::remove_file(&tmp_zip);

    let mut paths = vec![exe_path.to_path_buf()];
    for k in 1..n_volumes {
        paths.push(opts.out_dir.join(format!("{final_name}.part{:03}", k + 1)));
    }
    Ok(paths)
}
