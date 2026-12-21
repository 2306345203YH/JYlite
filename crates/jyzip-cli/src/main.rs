//! JYZip 命令行工具：调用与 GUI 完全相同的核心引擎，用于脚本化测试与自动化。
//!
//! 用法：
//!   jyzip-cli compress --out <目录> --name <名称> --size <100MB> [--password <密码>] <文件/文件夹...>
//!   jyzip-cli extract <第一个分卷.exe> --dest <目录> [--password <密码>]
//!   jyzip-cli info    <第一个分卷.exe>
//!   jyzip-cli check   <第一个分卷.exe>

use jyzip_core::compress::{run_compression, CompressOptions, Progress, Stage};
use jyzip_core::extract::{run_extraction, ExtractOptions};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn usage() -> i32 {
    eprintln!(
        "用法:\n  jyzip-cli compress --out <目录> --name <名称> --size <如100MB> [--password <密码>] <路径...>\n  jyzip-cli extract <第一个分卷.exe> --dest <目录> [--password <密码>]\n  jyzip-cli info <第一个分卷.exe>\n  jyzip-cli check <第一个分卷.exe>"
    );
    2
}

fn parse_size(s: &str) -> Option<u64> {
    let t = s.trim().to_uppercase();
    let (num, mult): (&str, u64) = if let Some(x) = t.strip_suffix("KB") {
        (x, 1024)
    } else if let Some(x) = t.strip_suffix("MB") {
        (x, 1024 * 1024)
    } else if let Some(x) = t.strip_suffix("GB") {
        (x, 1024 * 1024 * 1024)
    } else if let Some(x) = t.strip_suffix('K') {
        (x, 1024)
    } else if let Some(x) = t.strip_suffix('M') {
        (x, 1024 * 1024)
    } else if let Some(x) = t.strip_suffix('G') {
        (x, 1024 * 1024 * 1024)
    } else {
        (t.as_str(), 1)
    };
    let v: f64 = num.trim().parse().ok()?;
    if v < 0.0 {
        return None;
    }
    Some((v * mult as f64) as u64)
}

fn cmd_compress(rest: &[String]) -> i32 {
    let mut out = None;
    let mut name = None;
    let mut size = None;
    let mut pw = None;
    let mut items = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--out" => {
                out = rest.get(i + 1).cloned();
                i += 2;
            }
            "--name" => {
                name = rest.get(i + 1).cloned();
                i += 2;
            }
            "--size" => {
                size = rest.get(i + 1).cloned();
                i += 2;
            }
            "--password" => {
                pw = rest.get(i + 1).cloned();
                i += 2;
            }
            other => {
                items.push(PathBuf::from(other));
                i += 1;
            }
        }
    }
    let (Some(out), Some(name), Some(size)) = (out, name, size) else {
        return usage();
    };
    if items.is_empty() {
        eprintln!("错误: 没有指定要压缩的文件");
        return 2;
    }
    let Some(volume_size) = parse_size(&size) else {
        eprintln!("错误: 分卷大小无效: {size}");
        return 2;
    };

    let opts = CompressOptions {
        items,
        out_dir: PathBuf::from(out),
        archive_name: name,
        volume_size,
        password: pw,
        stub_path: None,
    };
    let cancel = AtomicBool::new(false);
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut cb = |p: Progress| {
        if last.elapsed() >= Duration::from_millis(400) || matches!(p.stage, Stage::Collect) {
            last = Instant::now();
            match p.stage {
                Stage::Collect => eprintln!("阶段: 收集文件…"),
                Stage::Compress => {
                    eprintln!("阶段: 压缩 {}/{}", p.done, p.total)
                }
                Stage::Split => eprintln!("阶段: 分卷 {}/{}", p.done, p.total),
            }
        }
    };
    match run_compression(&opts, &mut cb, &cancel) {
        Ok(v) => {
            println!("OK volumes={}", v.len());
            for p in &v {
                println!("  {}", p.display());
            }
            0
        }
        Err(e) => {
            eprintln!("失败: {e}");
            1
        }
    }
}

fn cmd_extract(rest: &[String]) -> i32 {
    let mut sfx = None;
    let mut dest = None;
    let mut pw = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--dest" => {
                dest = rest.get(i + 1).cloned();
                i += 2;
            }
            "--password" => {
                pw = rest.get(i + 1).cloned();
                i += 2;
            }
            other => {
                if sfx.is_none() {
                    sfx = Some(PathBuf::from(other));
                }
                i += 1;
            }
        }
    }
    let Some(sfx) = sfx else { return usage() };
    let Some(dest) = dest else { return usage() };

    let cancel = AtomicBool::new(false);
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut cb = |p: jyzip_core::extract::ExtractProgress| {
        if last.elapsed() >= Duration::from_millis(400) {
            last = Instant::now();
            eprintln!(
                "解压 {}/{} 文件, {}/{} 字节",
                p.files_done, p.total_files, p.bytes, p.total_bytes
            );
        }
    };
    let opts = ExtractOptions {
        sfx_path: sfx,
        dest: PathBuf::from(dest),
        password: pw,
    };
    match run_extraction(&opts, &mut cb, &cancel) {
        Ok(r) => {
            println!("OK files={} bytes={}", r.files, r.bytes);
            0
        }
        Err(jyzip_core::CoreError::MissingVolumes { missing, corrupt }) => {
            for m in &missing {
                println!("MISSING {m}");
            }
            for c in &corrupt {
                println!("CORRUPT {c}");
            }
            2
        }
        Err(e) => {
            eprintln!("失败: {e}");
            1
        }
    }
}

fn cmd_info(rest: &[String]) -> i32 {
    let Some(p) = rest.first() else { return usage() };
    match jyzip_core::sfx::parse_sfx(std::path::Path::new(p)) {
        Ok(info) => {
            let meta = serde_json::to_string_pretty(&info.meta).unwrap_or_default();
            println!("{meta}");
            println!("stub_len={}, data_len={}", info.stub_len, info.data_len);
            0
        }
        Err(e) => {
            eprintln!("失败: {e}");
            1
        }
    }
}

fn cmd_check(rest: &[String]) -> i32 {
    let Some(p) = rest.first() else { return usage() };
    let path = std::path::Path::new(p);
    match jyzip_core::sfx::parse_sfx(path) {
        Ok(info) => match jyzip_core::sfx::check_volumes(&info.meta, path.parent().unwrap_or_else(|| std::path::Path::new("."))) {
            Ok(()) => {
                println!("OK all {} volumes present", info.meta.total_volumes);
                0
            }
            Err(jyzip_core::CoreError::MissingVolumes { missing, corrupt }) => {
                for m in &missing {
                    println!("MISSING {m}");
                }
                for c in &corrupt {
                    println!("CORRUPT {c}");
                }
                2
            }
            Err(e) => {
                eprintln!("失败: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("失败: {e}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(|s| s.as_str()) {
        Some("compress") => cmd_compress(&args[1..]),
        Some("extract") => cmd_extract(&args[1..]),
        Some("info") => cmd_info(&args[1..]),
        Some("check") => cmd_check(&args[1..]),
        _ => usage(),
    };
    std::process::exit(code);
}
