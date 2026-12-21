//! 端到端集成测试：压缩 → 分卷 → 解压（含密码 / 缺卷 / 损坏场景）。

use jyzip_core::compress::{run_compression, CompressOptions};
use jyzip_core::extract::{run_extraction, ExtractOptions};
use jyzip_core::CoreError;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "jyzip-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    ));
    fs::create_dir_all(&d).unwrap();
    d
}

fn cleanup(p: &Path) {
    let _ = fs::remove_dir_all(p);
}

/// 在 cargo build 之后 target/debug（或 release）里会生成 jyzip_sfx.exe。
fn stub_path() -> Option<PathBuf> {
    let manifest = env!("CARGO_MANIFEST_DIR");
    for prof in ["debug", "release"] {
        let p = Path::new(manifest).join(format!("../../target/{prof}/jyzip_sfx.exe"));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn make_test_tree(root: &Path) -> Vec<PathBuf> {
    fs::create_dir_all(root.join("子目录/深层")).unwrap();
    fs::create_dir(root.join("空目录")).unwrap();
    fs::write(root.join("hello.txt"), b"hello jyzip").unwrap();
    fs::write(root.join("中文文件-测试.txt"), "中文内容测试✔".repeat(1000)).unwrap();
    // 伪随机（不可压缩）数据，确保 zip 超过 1MB 产生多个分卷
    let mut state = 0x1234_5678u32;
    let big: Vec<u8> = (0..2_000_000u32)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 16) as u8
        })
        .collect();
    fs::write(root.join("big.bin"), &big).unwrap();
    fs::write(root.join("子目录/inner.txt"), b"inner file").unwrap();
    fs::write(root.join("子目录/深层/deep.txt"), b"deep").unwrap();
    vec![
        root.join("hello.txt"),
        root.join("中文文件-测试.txt"),
        root.join("子目录"),
        root.join("空目录"),
        root.join("big.bin"),
    ]
}

#[test]
fn roundtrip_with_password_and_volumes() {
    let Some(stub) = stub_path() else {
        eprintln!("跳过：未找到 jyzip_sfx.exe（先执行 cargo build）");
        return;
    };
    let src = temp_dir("src");
    let out = temp_dir("out");
    let dest = temp_dir("dest");
    let items = make_test_tree(&src);
    let cancel = AtomicBool::new(false);

    let opts = CompressOptions {
        items: items.clone(),
        out_dir: out.clone(),
        archive_name: "测试包".into(),
        volume_size: 1024 * 1024,
        password: Some("密码123".into()),
        stub_path: Some(stub.clone()),
    };
    let mut cb = |_: jyzip_core::compress::Progress| {};
    let volumes = run_compression(&opts, &mut cb, &cancel).expect("压缩失败");
    assert_eq!(volumes[0], out.join("测试包.exe"));
    assert!(volumes.len() >= 2, "应产生多个分卷");
    for v in &volumes {
        assert!(v.exists(), "缺少分卷 {}", v.display());
    }

    // SFX 自身可解析
    let info = jyzip_core::sfx::parse_sfx(&volumes[0]).unwrap();
    assert!(info.meta.encrypted);
    assert_eq!(info.meta.total_volumes as usize, volumes.len());
    // exe 自身大小应回填正确
    let exe_size = fs::metadata(&volumes[0]).unwrap().len();
    assert_eq!(info.meta.volumes[0].size, exe_size);
    // 分卷齐全性检查
    jyzip_core::sfx::check_volumes(&info.meta, volumes[0].parent().unwrap()).unwrap();

    // 正常解压
    let mut cb2 = |_: jyzip_core::extract::ExtractProgress| {};
    let eo = ExtractOptions {
        sfx_path: volumes[0].clone(),
        dest: dest.clone(),
        password: Some("密码123".into()),
    };
    let rep = run_extraction(&eo, &mut cb2, &cancel).unwrap();
    assert!(rep.files >= 5);
    assert_eq!(fs::read(dest.join("hello.txt")).unwrap(), b"hello jyzip");
    assert_eq!(fs::read(dest.join("子目录/inner.txt")).unwrap(), b"inner file");
    assert_eq!(fs::read(dest.join("子目录/深层/deep.txt")).unwrap(), b"deep");
    let zh = fs::read_to_string(dest.join("中文文件-测试.txt")).unwrap();
    assert!(zh.contains("中文内容测试"));
    assert!(dest.join("空目录").is_dir());

    // 错误密码 → WrongPassword
    let eo_bad = ExtractOptions {
        sfx_path: volumes[0].clone(),
        dest: dest.join("bad"),
        password: Some("错的密码".into()),
    };
    match run_extraction(&eo_bad, &mut cb2, &cancel) {
        Err(CoreError::WrongPassword) => {}
        other => panic!("期望 WrongPassword，实际 {:?}", other.map(|_| ())),
    }

    // 缺卷 → MissingVolumes
    let missing_part = volumes[1].clone();
    let _ = fs::remove_file(&missing_part);
    let eo_missing = ExtractOptions {
        sfx_path: volumes[0].clone(),
        dest: dest.join("m"),
        password: Some("密码123".into()),
    };
    match run_extraction(&eo_missing, &mut cb2, &cancel) {
        Err(CoreError::MissingVolumes { missing, .. }) => {
            assert!(missing.iter().any(|m| m.contains("part")))
        }
        other => panic!("期望 MissingVolumes，实际 {:?}", other.map(|_| ())),
    }

    cleanup(&src);
    cleanup(&out);
    cleanup(&dest);
}

#[test]
fn single_volume_without_password() {
    let Some(stub) = stub_path() else {
        eprintln!("跳过：未找到 jyzip_sfx.exe（先执行 cargo build）");
        return;
    };
    let src = temp_dir("src2");
    let out = temp_dir("out2");
    let dest = temp_dir("dest2");
    fs::write(src.join("a.txt"), b"AAAA").unwrap();
    let cancel = AtomicBool::new(false);

    let opts = CompressOptions {
        items: vec![src.join("a.txt")],
        out_dir: out.clone(),
        archive_name: "single".into(),
        volume_size: 64 * 1024 * 1024, // 大分卷 → 只有 1 个
        password: None,
        stub_path: Some(stub),
    };
    let mut cb = |_: jyzip_core::compress::Progress| {};
    let volumes = run_compression(&opts, &mut cb, &cancel).unwrap();
    assert_eq!(volumes.len(), 1, "小数据只应有 1 个分卷");

    let mut cb2 = |_: jyzip_core::extract::ExtractProgress| {};
    let eo = ExtractOptions {
        sfx_path: volumes[0].clone(),
        dest: dest.clone(),
        password: None,
    };
    run_extraction(&eo, &mut cb2, &cancel).unwrap();
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"AAAA");

    cleanup(&src);
    cleanup(&out);
    cleanup(&dest);
}

#[test]
fn volume_size_too_small_rejected() {
    let cancel = AtomicBool::new(false);
    let opts = CompressOptions {
        items: vec![PathBuf::from("whatever")],
        out_dir: temp_dir("out3"),
        archive_name: "x".into(),
        volume_size: 100,
        password: None,
        stub_path: None,
    };
    let mut cb = |_: jyzip_core::compress::Progress| {};
    match run_compression(&opts, &mut cb, &cancel) {
        Err(e) => assert!(e.to_string().contains("1 KB")),
        Ok(_) => panic!("应拒绝过小的分卷大小"),
    }
}

/// 未加密包 + 分卷内容被损坏（大小不变）必须报错，绝不能静默解出坏文件。
/// 这是分发场景的真实风险：网络传输/存盘损坏不会改变文件长度。
#[test]
fn corrupted_unencrypted_volume_is_detected() {
    let Some(stub) = stub_path() else {
        eprintln!("跳过：未找到 jyzip_sfx.exe（先执行 cargo build）");
        return;
    };
    let src = temp_dir("src4");
    let out = temp_dir("out4");
    let dest = temp_dir("dest4");
    let cancel = AtomicBool::new(false);

    // 造一份足够大、不可压缩的数据，确保产生多个分卷
    let mut state = 0xC0FF_EE00u32;
    let big: Vec<u8> = (0..3_000_000u32)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 16) as u8
        })
        .collect();
    fs::write(src.join("data.bin"), &big).unwrap();

    let opts = CompressOptions {
        items: vec![src.join("data.bin")],
        out_dir: out.clone(),
        archive_name: "损坏测试".into(),
        volume_size: 512 * 1024,
        password: None, // 关键：不加密，只能靠 CRC32 发现损坏
        stub_path: Some(stub),
    };
    let mut cb = |_: jyzip_core::compress::Progress| {};
    let volumes = run_compression(&opts, &mut cb, &cancel).unwrap();
    assert!(volumes.len() >= 2, "应产生多个分卷");

    // 翻转中间分卷的若干字节，保持文件大小完全不变
    let victim = &volumes[1];
    let mut bytes = fs::read(victim).unwrap();
    for b in bytes.iter_mut().take(200).skip(50) {
        *b ^= 0xFF;
    }
    fs::write(victim, &bytes).unwrap();
    assert_eq!(
        fs::metadata(victim).unwrap().len(),
        bytes.len() as u64,
        "大小必须保持不变，才能验证 CRC 而非大小检查"
    );

    let mut cb2 = |_: jyzip_core::extract::ExtractProgress| {};
    let eo = ExtractOptions {
        sfx_path: volumes[0].clone(),
        dest: dest.clone(),
        password: None,
    };
    match run_extraction(&eo, &mut cb2, &cancel) {
        Ok(_) => panic!("分卷已损坏，解压必须失败而不是静默返回成功"),
        Err(CoreError::Io(_)) | Err(CoreError::Message(_)) | Err(CoreError::Zip(_)) => {}
        Err(e) => panic!("期望数据校验类错误，实际 {e}"),
    }

    cleanup(&src);
    cleanup(&out);
    cleanup(&dest);
}

/// 分卷被截断（大小变小）也应被 check_volumes 拦截。
#[test]
fn truncated_volume_is_detected() {
    let Some(stub) = stub_path() else {
        eprintln!("跳过：未找到 jyzip_sfx.exe（先执行 cargo build）");
        return;
    };
    let src = temp_dir("src5");
    let out = temp_dir("out5");
    let cancel = AtomicBool::new(false);

    let mut state = 0xDEAD_BEEFu32;
    let big: Vec<u8> = (0..2_000_000u32)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 16) as u8
        })
        .collect();
    fs::write(src.join("data.bin"), &big).unwrap();

    let opts = CompressOptions {
        items: vec![src.join("data.bin")],
        out_dir: out.clone(),
        archive_name: "截断测试".into(),
        volume_size: 512 * 1024,
        password: None,
        stub_path: Some(stub),
    };
    let mut cb = |_: jyzip_core::compress::Progress| {};
    let volumes = run_compression(&opts, &mut cb, &cancel).unwrap();
    assert!(volumes.len() >= 2);

    let victim = &volumes[1];
    let bytes = fs::read(victim).unwrap();
    fs::write(victim, &bytes[..bytes.len() - 1000]).unwrap();

    let info = jyzip_core::sfx::parse_sfx(&volumes[0]).unwrap();
    match jyzip_core::sfx::check_volumes(&info.meta, volumes[0].parent().unwrap()) {
        Err(CoreError::MissingVolumes { corrupt, .. }) => {
            assert!(!corrupt.is_empty(), "应报告大小不符的分卷")
        }
        other => panic!("期望 MissingVolumes，实际 {:?}", other.map(|_| ())),
    }

    cleanup(&src);
    cleanup(&out);
}
