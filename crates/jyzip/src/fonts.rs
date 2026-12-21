//! 给 egui 加载系统中文字体（微软雅黑等），否则中文会显示为方块。

use eframe::egui;
use std::path::PathBuf;

pub fn install_cjk_fonts(ctx: &egui::Context) {
    let names = [
        "msyh.ttc",
        "msyhl.ttc",
        "simhei.ttf",
        "Deng.ttf",
        "simsun.ttc",
        "simkai.ttf",
        "msjh.ttc",
    ];
    let dir = std::env::var("WINDIR")
        .map(|w| PathBuf::from(w).join("Fonts"))
        .unwrap_or_else(|_| PathBuf::from("C:\\Windows\\Fonts"));
    for name in names {
        let p = dir.join(name);
        if let Ok(data) = std::fs::read(&p) {
            let mut defs = egui::FontDefinitions::default();
            defs.font_data
                .insert("cjk".into(), egui::FontData::from_owned(data).into());
            // 追加到字体回退列表末尾：默认字体没有的字形用 CJK 补齐
            if let Some(fam) = defs.families.get_mut(&egui::FontFamily::Proportional) {
                fam.push("cjk".into());
            }
            if let Some(fam) = defs.families.get_mut(&egui::FontFamily::Monospace) {
                fam.push("cjk".into());
            }
            ctx.set_fonts(defs);
            return;
        }
    }
}
