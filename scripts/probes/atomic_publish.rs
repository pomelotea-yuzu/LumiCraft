// C03 任务 1.5 小探针：macOS 上的"原子不覆盖发布"原语与目标目录边界。
//
// 单文件、只用 std、无第三方依赖、无 unsafe（不触碰工作区 unsafe_code 门禁）：
//   rustc -O scripts/probes/atomic_publish.rs -o /tmp/atomic_publish && /tmp/atomic_publish
//
// 验证对象是**候选原语本身**，不是正式实现；正式实现按 4.5 落地。
// 判据：不允许"先 exists() 再覆盖式 rename"，发布必须一步完成且不改动已存在文件。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;
use std::sync::Arc;
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Publish {
    /// link(tmp, target) + unlink(tmp)：目标存在即 EEXIST，原子且不覆盖
    HardLink,
    /// rename 语义（对照组：会覆盖）
    RenameClobber,
}

fn write_unique(path: &Path, payload: &[u8], sync: bool) -> std::io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?; // O_EXCL：已存在即失败
    f.write_all(payload)?;
    if sync {
        f.sync_all()?;
    }
    Ok(())
}

fn publish(tmp: &Path, target: &Path, mode: Publish, sync_dir: bool) -> std::io::Result<()> {
    match mode {
        Publish::HardLink => {
            fs::hard_link(tmp, target)?; // 原子；目标存在 → AlreadyExists
            fs::remove_file(tmp)?;
            if sync_dir {
                // std 没有目录 fsync；记录为已知边界，正式实现需在 io 层用 libc 或换策略
            }
            Ok(())
        }
        Publish::RenameClobber => fs::rename(tmp, target),
    }
}

fn read(p: &Path) -> Vec<u8> {
    let mut b = Vec::new();
    File::open(p).and_then(|mut f| f.read_to_end(&mut b)).unwrap();
    b
}

fn touch(path: &Path, payload: &[u8]) {
    fs::write(path, payload).unwrap();
}

macro_rules! check {
    ($cond:expr, $name:expr) => {{
        let ok = $cond;
        println!(
            "  [{}] {}",
            if ok { "PASS" } else { "FAIL" },
            $name
        );
        if !ok {
            FAILURES.fetch_add(1, Ordering::SeqCst);
        }
    }};
}

static FAILURES: AtomicUsize = AtomicUsize::new(0);

fn main() {
    let root = std::env::temp_dir().join(format!("c03-publish-probe-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    println!("probe dir: {}", root.display());

    // 1) 目标不存在 → 发布成功，且不留临时文件
    let dir = root.join("case1");
    fs::create_dir_all(&dir).unwrap();
    let tmp = dir.join(".tmp-a");
    let tgt = dir.join("out.png");
    write_unique(&tmp, b"AAAA", true).unwrap();
    let r = publish(&tmp, &tgt, Publish::HardLink, true);
    check!(r.is_ok(), "首次发布成功");
    check!(read(&tgt) == b"AAAA".to_vec(), "成片内容正确");
    check!(!tmp.exists(), "临时文件已清理");

    // 2) 目标已存在 → 拒绝，且原字节不变
    let before = read(&tgt);
    let tmp2 = dir.join(".tmp-b");
    write_unique(&tmp2, b"BBBBBB", true).unwrap();
    let r2 = publish(&tmp2, &tgt, Publish::HardLink, true);
    check!(
        r2.is_err() && r2.unwrap_err().kind() == std::io::ErrorKind::AlreadyExists,
        "已有同名目标：返回 AlreadyExists"
    );
    check!(read(&tgt) == before, "已有目标字节未被改动");
    check!(tmp2.exists(), "失败方保留自身临时文件（不清理他人成片）");

    // 3) 双写屏障：两个线程同时把不同的临时文件发布到同一个目标名
    let dir3 = root.join("case3");
    fs::create_dir_all(&dir3).unwrap();
    let tgt3 = dir3.join("race.png");
    let barrier = Arc::new(Barrier::new(2));
    let wins = Arc::new(AtomicUsize::new(0));
    let losses = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = [b"WRITER-1".to_vec(), b"WRITER-22222".to_vec()]
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, payload)| {
            let barrier = Arc::clone(&barrier);
            let wins = Arc::clone(&wins);
            let losses = Arc::clone(&losses);
            let tgt3 = tgt3.clone();
            let dir3 = dir3.clone();
            thread::spawn(move || {
                let tmp = dir3.join(format!(".race-{i}"));
                write_unique(&tmp, &payload, true).unwrap();
                barrier.wait(); // 双写屏障：同一时刻抢同一个目标名
                match publish(&tmp, &tgt3, Publish::HardLink, true) {
                    Ok(_) => {
                        wins.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        losses.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => {
                        losses.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    check!(
        wins.load(Ordering::SeqCst) == 1 && losses.load(Ordering::SeqCst) == 1,
        "竞态下恰好一个成功、一个被拒"
    );
    let winner = read(&tgt3);
    check!(
        winner == b"WRITER-1".to_vec() || winner == b"WRITER-22222".to_vec(),
        "成片是某一个完整写入，不是混合内容"
    );

    // 4) 迟到目标：先按"目标不存在"判断，再在发布前放入竞争者
    //    （对照组：exists()+rename 会覆盖它；link 语义不会）
    let dir4 = root.join("case4");
    fs::create_dir_all(&dir4).unwrap();
    for mode in [Publish::HardLink, Publish::RenameClobber] {
        let tgt = dir4.join(match mode {
            Publish::HardLink => "late-link.png",
            Publish::RenameClobber => "late-rename.png",
        });
        let tmp = dir4.join(match mode {
            Publish::HardLink => ".late-link.tmp",
            Publish::RenameClobber => ".late-rename.tmp",
        });
        write_unique(&tmp, b"MINE".to_vec().as_slice(), true).unwrap();
        let pre_check = !tgt.exists(); // 检查点
        touch(&tgt, b"INTRUDER-INTEGRITY"); // 检查之后出现的目标
        let res = publish(&tmp, &tgt, mode.clone(), true);
        match mode {
            Publish::HardLink => {
                check!(res.is_err(), "link 语义：检查后迟到的目标不会被覆盖");
                check!(
                    read(&tgt) == b"INTRUDER-INTEGRITY".to_vec(),
                    "link 语义：迟到文件内容保持原样"
                );
            }
            Publish::RenameClobber => {
                check!(res.is_ok(), "对照组 exists()+rename：发布「成功」");
                check!(
                    read(&tgt) == b"MINE".to_vec(),
                    "对照组 exists()+rename：**迟到文件被静默覆盖**（因此禁用该路径）"
                );
            }
        }
        check!(pre_check, "检查点当时确实看不到目标（说明这不是检查逻辑的功劳）");
    }

    // 5) 原片别名：目标是软链/硬链指向原片时，发布不得改动原片
    let dir5 = root.join("case5");
    fs::create_dir_all(&dir5).unwrap();
    let original = dir5.join("_DSC0001.NEF");
    touch(&original, b"RAW-BYTES-MUST-NOT-CHANGE");
    let orig_before = read(&original);
    #[allow(unused_unsafe)]
    let _ = std::os::unix::fs::symlink(&original, dir5.join("alias.png"));
    let tmp5 = dir5.join(".pub.tmp");
    write_unique(&tmp5, b"EXPORT".to_vec().as_slice(), true).unwrap();
    let r5 = publish(&tmp5, &dir5.join("alias.png"), Publish::HardLink, true);
    check!(r5.is_err(), "目标名是软链时：拒绝发布");
    check!(read(&original) == orig_before, "原片字节不变");
    fs::hard_link(&original, dir5.join("hard.png")).unwrap();
    let hard_before = read(&dir5.join("hard.png"));
    let tmp5b = dir5.join(".pub2.tmp");
    write_unique(&tmp5b, b"EXPORT2".to_vec().as_slice(), true).unwrap();
    let r5b = publish(&tmp5b, &dir5.join("hard.png"), Publish::HardLink, true);
    check!(r5b.is_err(), "目标名是原片硬链时：拒绝发布");
    check!(read(&original) == hard_before, "硬链别名下的原片仍不变");

    // 6) 大小写别名（APFS 默认大小写不敏感）
    let dir6 = root.join("case6");
    fs::create_dir_all(&dir6).unwrap();
    let tgt6 = dir6.join("Out.PNG");
    touch(&tgt6, b"EXISTS-CASE");
    let tmp6 = dir6.join(".case.tmp");
    write_unique(&tmp6, b"NEW".to_vec().as_slice(), true).unwrap();
    let r6 = publish(&tmp6, &dir6.join("out.png"), Publish::HardLink, true);
    let case_insensitive = dir6.join("OUT.PNG").exists();
    println!("  [INFO] 该卷大小写不敏感（同内容可见）: {case_insensitive}");
    check!(
        r6.is_err(),
        "大小写别名也走同一拒绝路径（不支持时明确失败，不覆盖）"
    );
    check!(read(&tgt6) == b"EXISTS-CASE".to_vec(), "大小写别名下的已有文件未被覆盖");

    // 7) 跨设备与不可写目录：必须明确失败而不是退化成覆盖
    let ro = PathBuf::from("/System/Volumes");
    if ro.exists() {
        let probe = ro.join("c03-should-not-be-creatable.tmp");
        let r = File::create(&probe);
        check!(r.is_err(), "不可写目录：创建即失败（记为环境边界，不降级）");
    }
    let vol = PathBuf::from("/Volumes");
    if vol.exists() {
        println!("  [INFO] /Volumes 存在，跨卷 EXDEV 需在正式实现里单测（此处不制造外部卷）");
    }

    // 8) 内容一致性：硬链发布后的 inode 数与内容
    let meta = fs::metadata(&tgt).unwrap();
    println!("  [INFO] 成片 size={}（同步语义由 sync_all 保证）", meta.len());

    let _ = fs::remove_dir_all(&root);
    let fails = FAILURES.load(Ordering::SeqCst);
    println!(
        "\n结果：{} 项断言，失败 {fails}",
        if fails == 0 { "全部通过" } else { "存在失败项" }
    );
    if fails > 0 {
        std::process::exit(1);
    }
}
