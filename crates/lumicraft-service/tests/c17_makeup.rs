//! C17 · 本地美妆的规范覆盖、共享成像与冻结出片回归。
//! 真实识别只在显式 ignored 的 T01／T11 探针中跑；样片与证据留本机。

#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::too_many_lines
)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{CoverageMap, MakeupParams};
use lumicraft_service::makeup::{MakeupProvider, RawMakeup, vision_provider};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ExportSpec, ExportStart, OutputFormat, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c17-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// C17-01 T01 探针：真实代理上生成唇／颊候选并落规范覆盖，不跑正式 Release 判据。
#[test]
#[ignore = "requires local authorized single-person samples"]
fn real_makeup_probe() {
    let sample = std::env::var_os("LUMICRAFT_MAKEUP_SAMPLE")
        .expect("set LUMICRAFT_MAKEUP_SAMPLE to a local single-person photo");
    let debug = std::env::var_os("LUMICRAFT_MAKEUP_DEBUG_DIR").map(PathBuf::from);
    let root = dir("real");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[PathBuf::from(sample)]).unwrap();
    if let Some(dir) = debug.clone() {
        service
            .set_makeup_provider_for_test(Arc::new(CapturingMakeup {
                inner: vision_provider(),
                dir,
            }))
            .unwrap();
    }
    let person = service.request_person_candidates().unwrap();
    assert_eq!(person.candidates.len(), 1, "必须唯一单人");
    service.confirm_person("person-1", 0.0).unwrap();
    let detected = service.request_makeup_candidates().unwrap();
    println!(
        "provider={} reason={} candidates={:?}",
        detected.provider, detected.reason, detected.candidates
    );
    assert!(
        !detected.candidates.is_empty(),
        "必须给出可确认候选或明确原因: {}",
        detected.reason
    );
    let confirmed = service
        .confirm_makeup(MakeupParams {
            lip: 1.0,
            blush: 1.0,
        })
        .unwrap();
    let document = service.document().unwrap();
    println!(
        "object={} revision={} schema={} slot={:?}",
        confirmed.object_id, confirmed.revision, document.schema, document.makeup
    );
    assert_eq!(document.schema, 9);
    assert!(document.makeup.is_some());
    let target = root.join("c17-original.png");
    let snapshot = service.committed().expect("已提交快照");
    let start = service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .expect("出片接纳");
    let ExportStart::Accepted(task) = start else {
        panic!("首个出片不该忙");
    };
    service.run_export(task.id).expect("出片应成功");
    let bytes = fs::read(&target).expect("读成片");
    let image = image::load_from_memory(&bytes).expect("解码成片");
    println!(
        "export={} size={}x{}",
        target.display(),
        image.width(),
        image.height()
    );
    assert!(image.width() > 0 && image.height() > 0);
    service.disable_makeup().expect("显式移除美妆槽");
    let neutral_target = root.join("c17-neutral.png");
    let neutral_snapshot = service.committed().expect("移除后快照");
    let start = service
        .submit_export(ExportSpec {
            snapshot: neutral_snapshot,
            format: OutputFormat::Png,
            target: neutral_target.clone(),
            encode: None,
        })
        .expect("中性出片接纳");
    let ExportStart::Accepted(task) = start else {
        panic!("中性出片不该忙");
    };
    service.run_export(task.id).expect("中性出片应成功");
    let neutral = image::open(&neutral_target)
        .expect("解码中性成片")
        .to_rgba8();
    let madeup = image.to_rgba8();
    assert_eq!(madeup.dimensions(), neutral.dimensions());
    let mut max_diff = 0u8;
    let mut changed = 0usize;
    for (a, b) in madeup.pixels().zip(neutral.pixels()) {
        let diff = (0..3)
            .map(|channel| a[channel].abs_diff(b[channel]))
            .max()
            .unwrap_or(0);
        max_diff = max_diff.max(diff);
        if diff >= 2 {
            changed += 1;
        }
    }
    println!("pixel_diff max={max_diff} changed={changed}");
    assert!(max_diff >= 2 && changed > 100, "同包成片必须可辨妆效");
}

#[derive(Debug)]
struct CapturingMakeup {
    inner: Arc<dyn MakeupProvider>,
    dir: PathBuf,
}

impl MakeupProvider for CapturingMakeup {
    fn version(&self) -> String {
        self.inner.version()
    }

    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawMakeup, ServiceError> {
        let raw = self.inner.analyze(proxy, person)?;
        fs::create_dir_all(&self.dir).ok();
        let mut proxy_image = image::RgbaImage::new(proxy.width, proxy.height);
        proxy_image.copy_from_slice(&proxy.rgba);
        proxy_image.save(self.dir.join("proxy.png")).ok();
        let mut image = image::RgbaImage::new(raw.width, raw.height);
        for y in 0..raw.height {
            for x in 0..raw.width {
                let at = y as usize * raw.width as usize + x as usize;
                let lip = raw.lip.as_ref().map_or(0.0, |samples| samples[at]);
                let blush = raw.blush.as_ref().map_or(0.0, |samples| samples[at]);
                let lip_excluded = raw.lip_exclusion[at] != 0;
                let blush_excluded = raw.blush_exclusion[at] != 0;
                let pixel = if lip > 0.02 {
                    image::Rgba([255, 30, 80, (lip * 210.0) as u8])
                } else if blush > 0.02 {
                    image::Rgba([255, 140, 20, (blush * 170.0) as u8])
                } else if lip_excluded || blush_excluded {
                    image::Rgba([30, 220, 220, 90])
                } else {
                    image::Rgba([0, 0, 0, 0])
                };
                image.put_pixel(x, y, pixel);
            }
        }
        image.save(self.dir.join("makeup-coverage.png")).ok();
        let stats = serde_json::json!({
            "lip_available": raw.lip_available,
            "blush_available": raw.blush_available,
            "lip_reason": raw.lip_reason,
            "blush_reason": raw.blush_reason,
            "lip_core": raw.lip.as_ref().map(|s| s.iter().filter(|v| **v >= 0.75).count()),
            "blush_core": raw.blush.as_ref().map(|s| s.iter().filter(|v| **v >= 0.5).count()),
            "lip_excluded": raw.lip_exclusion.iter().filter(|v| **v != 0).count(),
            "blush_excluded": raw.blush_exclusion.iter().filter(|v| **v != 0).count(),
            "rect": raw.rect,
            "source_size": person.request().source_size,
            "proxy_size": [proxy.width, proxy.height],
            "size": [raw.width, raw.height],
        });
        fs::write(
            self.dir.join("makeup-coverage.json"),
            serde_json::to_string_pretty(&stats).unwrap(),
        )
        .ok();
        Ok(raw)
    }
}
