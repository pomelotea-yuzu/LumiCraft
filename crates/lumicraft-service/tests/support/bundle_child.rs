//! V4-02 完整恢复与启动裁决子进程脚手架（只在测试构建存在，产品与桌面壳不链接）。
//!
//! 用法：
//! ```text
//! bundle-child boot <data_root>
//! bundle-child restore <data_root> <bundle_dir> <originals_dir|-> <breakpoint|none>
//! ```
//! `restore` 在指定中断点 `abort()`（after-prepare / after-provenance / after-publish /
//! after-install / after-commit），父进程据此在重启后核对启动裁决与文件状态。

use std::path::PathBuf;

use lumicraft_service::EditorService;
use lumicraft_service::backup::bundle::restore::{RestoreBreakpoint, RestoreHooks};

fn parse_break(text: &str) -> Option<RestoreBreakpoint> {
    match text {
        "after-prepare" => Some(RestoreBreakpoint::AfterPrepare),
        "after-provenance" => Some(RestoreBreakpoint::AfterProvenance),
        "after-publish" => Some(RestoreBreakpoint::AfterPublishBeforeAttribution),
        "after-install" => Some(RestoreBreakpoint::AfterInstall),
        "after-commit" => Some(RestoreBreakpoint::AfterCommit),
        "none" => None,
        other => {
            eprintln!("unknown breakpoint: {other}");
            std::process::exit(2);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("boot") => {
            if args.len() != 2 {
                eprintln!("usage: bundle-child boot <data_root>");
                std::process::exit(2);
            }
            let service = EditorService::new();
            match service.boot_and_attach(&PathBuf::from(&args[1])) {
                Ok(report) => {
                    println!(
                        "attached recovered={} upgraded={}",
                        report.recovered, report.upgraded
                    );
                }
                Err(error) => {
                    println!("blocked {}", error.stable_code());
                    std::process::exit(3);
                }
            }
        }
        Some("restore") => {
            if args.len() != 5 {
                eprintln!(
                    "usage: bundle-child restore <data_root> <bundle_dir> <originals_dir|-> <breakpoint>"
                );
                std::process::exit(2);
            }
            let data_root = PathBuf::from(&args[1]);
            let bundle_dir = PathBuf::from(&args[2]);
            let originals = (args[3] != "-").then(|| PathBuf::from(&args[3]));
            let hooks = RestoreHooks {
                break_at: parse_break(&args[4]),
                fail_at: None,
            };
            let service = EditorService::new();
            service.set_data_root(data_root);
            service.set_restore_hooks_for_test(hooks);
            let summary = match service.bundle_precheck(&bundle_dir) {
                Ok(summary) => summary,
                Err(error) => {
                    println!("precheck {}", error.stable_code());
                    std::process::exit(4);
                }
            };
            match service.bundle_confirm_at(
                &summary.ticket,
                &summary.snapshot_digest,
                originals.as_deref(),
            ) {
                Ok(outcome) => {
                    println!(
                        "restored batches={} published={} reused={}",
                        outcome.migration_batches, outcome.published_files, outcome.reused_files
                    );
                }
                Err(error) => {
                    println!("confirm {}", error.stable_code());
                    std::process::exit(5);
                }
            }
        }
        _ => {
            eprintln!("usage: bundle-child <boot|restore> ...");
            std::process::exit(2);
        }
    }
}
