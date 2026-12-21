//! 把应用清单（DPI 感知、Win10/11 兼容性声明）和版本信息编译进 exe。
//!
//! 清单的作用很实际：
//!  - 声明 PerMonitorV2 DPI 感知：在 125%/150% 缩放的笔记本和外接屏上界面不糊、不拉伸；
//!  - 显式声明支持 Win7~Win11 + 长路径，避免系统用兼容层（Shim）把程序拉进怪异状态；
//!  - via asInvoker 声明不需要管理员权限，UAC 不会弹不该弹的框。
//!
//! 注意：不加图标资源（本项目没有图标文件），但补上版本信息，
//! 让资源管理器属性页能显示名称/版本，降低「来路不明的 exe」被误删的概率。

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=jyzip.rc");
    println!("cargo:rerun-if-changed=jyzip.manifest");

    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }

    // 只有 MSVC 工具链能编 .rc；GNU 工具链会跳过（用 windres 的场景另行处理）
    if target.contains("msvc") {
        let res = embed_resource::compile("jyzip.rc", embed_resource::NONE);
        res.manifest_required().expect("嵌入资源失败");
    }
}
