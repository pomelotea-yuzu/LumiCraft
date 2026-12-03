//! 存档崩溃窗口子进程（任务 1.3 的 W03 取证入口）。
//!
//! 它是 `lumicraft-service` 的一个极小可执行文件，只为把"事务已写未提交"这个窗口
//! 变成可观察的事实而存在：父进程看到信号文件后再 `kill -9`，崩溃点就不是时序巧合。
//! 产品路径不会调用它，桌面壳也不链接它。
//!
//! 用法：
//! ```text
//! lumicraft-archive-child write <data_dir> <path_bytes_hex> <sha> <revision> <ev> [release]
//! lumicraft-archive-child probe <data_dir>
//! ```
//! `release` 表示"提交后再退出"；缺省时写完即停在事务里等外部杀掉。

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use lumicraft_service::archive::{Archive, ArchiveError, SourceBinding, TxBarrier};
use lumicraft_service::{Domain, EditDocument, ImageVersions, ParamKey, ParamValue, SourceKind};

fn versions() -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.to_string(),
        source_interpretation: lumicraft_io::SOURCE_INTERPRETATION_VERSION.to_string(),
        raw_mapping: Some("1".into()),
        codec_policy: lumicraft_io::CODEC_POLICY_VERSION.to_string(),
    }
}

fn document(ev: f32) -> EditDocument {
    let mut doc = EditDocument::baseline();
    doc.global
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(ev),
            SourceKind::Raw,
        )
        .expect("测试值在校验表内");
    doc
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(mode) = args.next() else {
        eprintln!("usage: archive-child <write|probe> ...");
        std::process::exit(2);
    };
    let mode = mode.to_string_lossy().into_owned();
    let mut rest = Vec::new();
    for arg in args {
        rest.push(PathBuf::from(arg));
    }
    match mode.as_str() {
        "probe" => {
            // 第二个持有同一数据目录的进程：必须被拒绝，且不改动数据库
            let dir = PathBuf::from(&rest[0]);
            match Archive::open(&dir) {
                Ok(_) => {
                    eprintln!("expected-busy");
                    std::process::exit(3);
                }
                Err(ArchiveError::Busy) => println!("busy"),
                Err(other) => {
                    eprintln!("unexpected: {other}");
                    std::process::exit(4);
                }
            }
        }
        "write" => {
            // write <dir> <path_hex> <sha> <revision> <ev> [release-marker]
            let dir = PathBuf::from(&rest[0]);
            let path = decode_path(&rest[1]);
            let sha = rest[2].to_string_lossy().into_owned();
            let revision: u64 = rest[3].to_string_lossy().parse().expect("修订号");
            let ev: f32 = rest[4].to_string_lossy().parse().expect("曝光值");
            let release = rest.get(5).is_some_and(|p| p == &PathBuf::from("release"));
            let barrier = TxBarrier::at(&dir);
            let archive = Archive::with_barrier(&dir, Some(barrier.clone())).expect("子进程取到锁");
            let binding = SourceBinding::new(path, sha);
            match archive.save(&binding, revision, &document(ev), &versions()) {
                Ok(_) if release => {
                    // 已提交：父进程看到 tx-committed 后再强杀，恢复必须读到这一版
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
                Ok(_) => {
                    // 屏障在事务内已经等过；走到这里说明外部放行了却又没要求提交
                    std::thread::sleep(std::time::Duration::from_secs(30));
                }
                Err(e) => {
                    eprintln!("save-failed: {e}");
                    std::process::exit(5);
                }
            }
        }
        other => {
            eprintln!("unknown mode {other}");
            std::process::exit(2);
        }
    }
}

/// 路径按原生字节传参：测试里用 hex，避免 shell 转义把非 UTF-8 名字压坏。
fn decode_path(hex: &Path) -> PathBuf {
    let text = hex.to_string_lossy();
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex 路径"))
        .collect();
    PathBuf::from(OsString::from_vec(bytes))
}
