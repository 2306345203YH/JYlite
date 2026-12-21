//! JYZip 主程序：分卷压缩 GUI + 安装/卸载 + 右键菜单组件测试。
//!
//! 命令行：
//!   jyzip.exe                          弹出文件选择，然后压缩
//!   jyzip.exe --compress <路径...>     直接打开压缩界面（右键菜单调用入口）
//!   jyzip.exe --compress --list <文件> 从列表文件读取路径（选中项太多时）
//!   jyzip.exe --install                安装到本机（复制文件 + 注册右键菜单）
//!   jyzip.exe --uninstall              卸载
//!   jyzip.exe --refresh-shell          通知资源管理器刷新
//!   jyzip.exe --test-menu <路径...>    本地模拟 Explorer 调用右键菜单组件

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod comtest;
mod fonts;
mod install;
mod ui;

use eframe::egui;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(first) = args.first() {
        match first.as_str() {
            "--install" => {
                install::install_cli();
                return;
            }
            "--install-silent" => {
                match install::do_install() {
                    Ok(dir) => println!("INSTALL-OK {}", dir.display()),
                    Err(e) => {
                        println!("INSTALL-FAIL {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--uninstall" => {
                install::uninstall_cli();
                return;
            }
            "--uninstall-silent" => {
                match install::do_uninstall() {
                    Ok(()) => println!("UNINSTALL-OK"),
                    Err(e) => {
                        println!("UNINSTALL-FAIL {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            "--refresh-shell" => {
                install::refresh_shell();
                return;
            }
            "--test-menu" => {
                std::process::exit(comtest::run(&args[1..]));
            }
            _ => {}
        }
    }

    let mut items: Vec<PathBuf> = Vec::new();
    let mut self_exit_secs: Option<u64> = None;

    if let Some(pos) = args.iter().position(|a| a == "--compress") {
        let rest = &args[pos + 1..];
        let mut i = 0;
        while i < rest.len() {
            match rest[i].as_str() {
                "--list" => {
                    if let Some(listfile) = rest.get(i + 1) {
                        items.extend(read_list(std::path::Path::new(listfile)));
                    }
                    i += 2;
                }
                "--self-exit" => {
                    self_exit_secs = rest.get(i + 1).and_then(|s| s.parse().ok());
                    i += 2;
                }
                other => {
                    items.push(PathBuf::from(other));
                    i += 1;
                }
            }
        }
    } else {
        // 无参数：弹出文件选择对话框
        match rfd::FileDialog::new()
            .set_title("选择要压缩的文件或文件夹…")
            .pick_files()
        {
            Some(v) if !v.is_empty() => items = v,
            _ => return,
        }
    }

    run_gui(items, self_exit_secs);
}

fn read_list(path: &std::path::Path) -> Vec<PathBuf> {
    match std::fs::read_to_string(path) {
        Ok(s) => s
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn run_gui(items: Vec<PathBuf>, self_exit_secs: Option<u64>) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("JYZip 分卷压缩")
            .with_inner_size([560.0, 640.0])
            .with_min_inner_size([500.0, 540.0]),
        ..Default::default()
    };
    let res = eframe::run_native(
        "JYZip",
        options,
        Box::new(move |cc| {
            fonts::install_cjk_fonts(&cc.egui_ctx);
            Ok(Box::new(ui::CompressApp::new(items, self_exit_secs)))
        }),
    );
    if let Err(e) = res {
        eprintln!("GUI 启动失败: {e}");
    }
}
