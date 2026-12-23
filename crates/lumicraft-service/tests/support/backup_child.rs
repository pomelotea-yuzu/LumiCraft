//! C29 切换阶段崩溃脚手架（对应 C29-02 的进程定向）。
//!
//! 只在测试构建由父进程参数化调用；产品与桌面壳都不链接。把切换中断点变成**观察到的
//! 事实**：子进程在指定 `Breakpoint` 处 `abort()`，父进程据此在重启后从记录裁决。
//!
//! 用法：`backup-child <workspace_dir> <staged_snapshot> <candidate_sha> <had_original> <original_sha|-> <breakpoint>`
//! `breakpoint` 取 `after-prepare` / `after-install` / `commit-before-sync` / `after-commit` /
//! `after-rollback-install` / `none`。

use std::path::PathBuf;

use lumicraft_service::backup::switch::{self, Breakpoint, SwitchHooks, SwitchOutcome, SwitchPlan};

fn parse_break(s: &str) -> Breakpoint {
    match s {
        "after-prepare" => Breakpoint::AfterPrepare,
        "after-install" => Breakpoint::AfterInstall,
        "commit-before-sync" => Breakpoint::CommitBeforeSync,
        "after-commit" => Breakpoint::AfterCommit,
        "after-rollback-install" => Breakpoint::AfterRollbackInstall,
        other => {
            eprintln!("unknown breakpoint: {other}");
            std::process::exit(2);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 6 {
        eprintln!(
            "usage: backup-child <workspace> <staged> <sha> <had_original> <original_sha|-> <breakpoint>"
        );
        std::process::exit(2);
    }
    let workspace = PathBuf::from(&args[0]);
    let staged = PathBuf::from(&args[1]);
    let candidate_sha = args[2].clone();
    let had_original = args[3] == "1";
    let original_sha = if args[4] == "-" {
        None
    } else {
        Some(args[4].clone())
    };
    let break_at = parse_break(&args[5]);

    let plan = SwitchPlan {
        op_id: "child-op".to_string(),
        workspace_dir: workspace.clone(),
        staged_snapshot: staged,
        candidate_sha,
        had_original,
        original_sha,
        checkpoint_verified: true,
    };

    // 准备阶段自带 after-prepare 断点（它不收 hooks，命中即 abort）。
    // 这里用 vs 独立 hooks 追踪：after-prepare 由 prepare 内部的默认钩子不触发，
    // 所以用环境变量驱动 prepare 自身在落记录后 abort。
    if break_at == Breakpoint::AfterPrepare {
        // prepare 内部没有 hooks 参数；用 signal 文件让父进程在记录出现后强杀。
        // 子进程完成 prepare 后停留，由父进程 kill -9。
        switch::prepare(&plan).expect("prepare");
        println!("prepared");
        loop {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    switch::prepare(&plan).expect("prepare");
    let hooks = SwitchHooks {
        break_at: Some(break_at),
        ..SwitchHooks::default()
    };
    match switch::install(&plan, &hooks).expect("install") {
        SwitchOutcome::Committed => println!("committed"),
        SwitchOutcome::PendingDecision => println!("pending"),
        SwitchOutcome::RolledBack => println!("rolled-back"),
    }
}
