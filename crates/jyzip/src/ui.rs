//! 压缩设置界面（egui）。

use eframe::egui;
use jyzip_core::compress::{run_compression, CompressOptions, Progress, Stage};
use jyzip_core::CoreError;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

#[derive(PartialEq, Clone, Copy)]
enum SizeUnit {
    KB,
    MB,
    GB,
}

impl SizeUnit {
    fn mult(&self) -> u64 {
        match self {
            SizeUnit::KB => 1024,
            SizeUnit::MB => 1024 * 1024,
            SizeUnit::GB => 1024 * 1024 * 1024,
        }
    }
    fn label(&self) -> &'static str {
        match self {
            SizeUnit::KB => "KB",
            SizeUnit::MB => "MB",
            SizeUnit::GB => "GB",
        }
    }
}

#[derive(PartialEq)]
enum Mode {
    Settings,
    Working,
    Done,
    Fail,
}

enum WorkerMsg {
    Progress(Progress),
    Done(Vec<PathBuf>),
    Fail(String),
    Cancelled,
}

pub struct CompressApp {
    items: Vec<PathBuf>,
    name: String,
    out_dir: String,
    size_text: String,
    unit: SizeUnit,
    use_password: bool,
    pw1: String,
    pw2: String,
    show_password: bool,
    mode: Mode,
    frac: f32,
    status: String,
    error_text: String,
    result_paths: Vec<PathBuf>,
    rx: Option<mpsc::Receiver<WorkerMsg>>,
    cancel: Option<Arc<AtomicBool>>,
    close_at: Option<Instant>,
}

fn defaults(items: &[PathBuf]) -> (String, PathBuf) {
    if let Some(first) = items.first() {
        let dir = first
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let name = if items.len() == 1 {
            if first.is_dir() {
                first.file_name().map(|s| s.to_string_lossy().into_owned())
            } else {
                first.file_stem().map(|s| s.to_string_lossy().into_owned())
            }
            .unwrap_or_else(|| "压缩包".into())
        } else {
            dir.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "压缩包".into())
        };
        (name, dir)
    } else {
        ("压缩包".into(), PathBuf::from("."))
    }
}

impl CompressApp {
    pub fn new(items: Vec<PathBuf>, self_exit_secs: Option<u64>) -> Self {
        let (name, out_dir) = defaults(&items);
        CompressApp {
            items,
            name,
            out_dir: out_dir.to_string_lossy().into_owned(),
            size_text: "100".into(),
            unit: SizeUnit::MB,
            use_password: false,
            pw1: String::new(),
            pw2: String::new(),
            show_password: false,
            mode: Mode::Settings,
            frac: 0.0,
            status: String::new(),
            error_text: String::new(),
            result_paths: Vec::new(),
            rx: None,
            cancel: None,
            close_at: self_exit_secs.map(|s| Instant::now() + std::time::Duration::from_secs(s)),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let mut updated = false;
        if let Some(rx) = self.rx.take() {
            let mut keep = true;
            while let Ok(msg) = rx.try_recv() {
                updated = true;
                match msg {
                    WorkerMsg::Progress(p) => {
                        self.frac = if p.total > 0 {
                            (p.done as f32 / p.total as f32).min(1.0)
                        } else {
                            0.0
                        };
                        self.status = match p.stage {
                            Stage::Collect => "正在收集文件信息…".into(),
                            Stage::Compress => format!("正在压缩… {:.0}%", self.frac * 100.0),
                            Stage::Split => format!("正在生成分卷… {:.0}%", self.frac * 100.0),
                        };
                    }
                    WorkerMsg::Done(v) => {
                        self.result_paths = v;
                        keep = false;
                        self.mode = Mode::Done;
                    }
                    WorkerMsg::Fail(e) => {
                        self.error_text = e;
                        keep = false;
                        self.mode = Mode::Fail;
                    }
                    WorkerMsg::Cancelled => {
                        keep = false;
                        self.mode = Mode::Settings;
                        self.status = "已取消".into();
                    }
                }
            }
            if keep {
                self.rx = Some(rx);
            }
        }
        if updated {
            ctx.request_repaint();
        }
    }

    fn start(&mut self) {
        self.error_text.clear();
        if self.items.is_empty() {
            self.error_text = "尚未选择要压缩的文件".into();
            return;
        }
        if self.name.trim().is_empty() {
            self.error_text = "请填写压缩包名称".into();
            return;
        }
        if self.out_dir.trim().is_empty() {
            self.error_text = "请填写保存位置".into();
            return;
        }
        let size_v: f64 = self.size_text.trim().parse().unwrap_or(0.0);
        if !(size_v > 0.0) || !size_v.is_finite() {
            self.error_text = "分卷大小必须为正数".into();
            return;
        }
        let volume_size = (size_v * self.unit.mult() as f64) as u64;
        if volume_size < 1024 {
            self.error_text = "分卷大小至少为 1 KB".into();
            return;
        }
        let password = if self.use_password {
            if self.pw1.is_empty() {
                self.error_text = "请输入密码".into();
                return;
            }
            if self.pw1 != self.pw2 {
                self.error_text = "两次输入的密码不一致".into();
                return;
            }
            Some(self.pw1.clone())
        } else {
            None
        };

        let opts = CompressOptions {
            items: self.items.clone(),
            out_dir: PathBuf::from(&self.out_dir),
            archive_name: self.name.trim().to_string(),
            volume_size,
            password,
            stub_path: None,
        };
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.rx = Some(rx);
        self.frac = 0.0;
        self.status = "准备中…".into();
        self.mode = Mode::Working;
        std::thread::spawn(move || {
            let mut prog = |p: Progress| {
                let _ = tx.send(WorkerMsg::Progress(p));
            };
            match run_compression(&opts, &mut prog, &cancel) {
                Ok(v) => {
                    let _ = tx.send(WorkerMsg::Done(v));
                }
                Err(CoreError::Cancelled) => {
                    let _ = tx.send(WorkerMsg::Cancelled);
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Fail(e.to_string()));
                }
            }
        });
    }
}

impl eframe::App for CompressApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        if let Some(t) = self.close_at {
            if self.mode != Mode::Working && Instant::now() >= t {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        egui::TopBottomPanel::bottom("footer").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.small_button("安装到右键菜单").clicked() {
                    std::thread::spawn(crate::install::install_cli);
                }
                if ui.small_button("卸载").clicked() {
                    std::thread::spawn(crate::install::uninstall_cli);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("JYZip v{}", jyzip_core::APP_VERSION)).weak(),
                    );
                });
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.mode {
            Mode::Settings => self.settings_ui(ui),
            Mode::Working => self.working_ui(ui),
            Mode::Done => self.done_ui(ctx, ui),
            Mode::Fail => self.fail_ui(ui),
        });
    }
}

impl CompressApp {
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("分卷压缩");
        ui.add_space(6.0);

        if self.items.is_empty() {
            ui.label("尚未选择文件。");
            if ui.button("选择文件…").clicked() {
                if let Some(v) = rfd::FileDialog::new().pick_files() {
                    let (name, dir) = defaults(&v);
                    self.items = v;
                    self.name = name;
                    self.out_dir = dir.to_string_lossy().into_owned();
                }
            }
            return;
        }

        ui.label(format!("已选择 {} 个文件/文件夹：", self.items.len()));
        egui::ScrollArea::vertical()
            .max_height(96.0)
            .show(ui, |ui| {
                for p in self.items.iter().take(200) {
                    ui.label(format!("• {}", p.display()));
                }
                if self.items.len() > 200 {
                    ui.label(format!("… 共 {} 项", self.items.len()));
                }
            });
        ui.add_space(6.0);

        egui::Grid::new("settings")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label("压缩包名称：");
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .hint_text("将生成 <名称>.exe + 分卷文件")
                        .desired_width(280.0),
                );
                ui.end_row();

                ui.label("保存位置：");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.out_dir).desired_width(230.0),
                    );
                    if ui.button("浏览…").clicked() {
                        if let Some(d) = rfd::FileDialog::new()
                            .set_directory(&self.out_dir)
                            .pick_folder()
                        {
                            self.out_dir = d.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.end_row();

                ui.label("每个分卷大小：");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.size_text)
                            .desired_width(80.0),
                    );
                    egui::ComboBox::from_id_source("unit")
                        .selected_text(self.unit.label())
                        .width(70.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.unit, SizeUnit::KB, "KB");
                            ui.selectable_value(&mut self.unit, SizeUnit::MB, "MB");
                            ui.selectable_value(&mut self.unit, SizeUnit::GB, "GB");
                        });
                    ui.label(
                        egui::RichText::new("第一个分卷为 .exe，其余为 .partNNN").weak(),
                    );
                });
                ui.end_row();
            });

        ui.add_space(4.0);
        ui.checkbox(
            &mut self.use_password,
            "使用密码保护（AES-256 加密）",
        );
        if self.use_password {
            ui.horizontal(|ui| {
                ui.label("密码：");
                ui.add(
                    egui::TextEdit::singleline(&mut self.pw1)
                        .password(!self.show_password)
                        .desired_width(140.0),
                );
                ui.label("确认：");
                ui.add(
                    egui::TextEdit::singleline(&mut self.pw2)
                        .password(!self.show_password)
                        .desired_width(140.0),
                );
                let eye = if self.show_password { "🙈" } else { "👁" };
                if ui.button(eye).clicked() {
                    self.show_password = !self.show_password;
                }
            });
        }

        ui.add_space(10.0);
        if !self.error_text.is_empty() {
            ui.label(egui::RichText::new(&self.error_text).color(egui::Color32::LIGHT_RED));
            ui.add_space(4.0);
        }
        if !self.status.is_empty() && self.status == "已取消" {
            ui.label(egui::RichText::new("上一次操作已取消").weak());
        }
        ui.add_space(4.0);
        if ui
            .add(
                egui::Button::new(egui::RichText::new("开始压缩").size(16.0))
                    .min_size(egui::vec2(120.0, 34.0)),
            )
            .clicked()
        {
            self.start();
        }
    }

    fn working_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(30.0);
        ui.label(egui::RichText::new(&self.status).size(14.0));
        ui.add_space(8.0);
        ui.add(
            egui::ProgressBar::new(self.frac)
                .show_percentage()
                .desired_width(ui.available_width() - 20.0),
        );
        ui.add_space(16.0);
        if ui.button("取消").clicked() {
            if let Some(c) = &self.cancel {
                c.store(true, Ordering::Relaxed);
            }
        }
    }

    fn done_ui(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("✔ 压缩完成")
                .size(20.0)
                .strong()
                .color(egui::Color32::from_rgb(120, 220, 130)),
        );
        ui.add_space(8.0);
        ui.label(format!(
            "共生成 {} 个分卷，保存在：\n{}",
            self.result_paths.len(),
            self.result_paths
                .first()
                .and_then(|p| p.parent())
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        ));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
            for p in &self.result_paths {
                ui.label(format!("• {}", p.display()));
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("打开所在文件夹").clicked() {
                if let Some(first) = self.result_paths.first() {
                    let _ = std::process::Command::new("explorer")
                        .arg(format!("/select,\"{}\"", first.display()))
                        .spawn();
                }
            }
            if ui.button("再压缩一批").clicked() {
                self.mode = Mode::Settings;
            }
            if ui.button("关闭").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn fail_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("✖ 压缩失败")
                .size(20.0)
                .strong()
                .color(egui::Color32::LIGHT_RED),
        );
        ui.add_space(8.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(egui::RichText::new(&self.error_text).color(egui::Color32::LIGHT_RED));
        });
        ui.add_space(12.0);
        if ui.button("返回").clicked() {
            self.mode = Mode::Settings;
        }
    }
}
