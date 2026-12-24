//! V4-07/2.2、2.6：无会话浏览比较备图与组内续修核对。

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::{
    BrowseCompareFrameReq, EditorService, ExpectedBrowseVariant, ServiceError,
};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = DynamicImage::new_rgb8(w, h);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn temp_dir() -> PathBuf {
    let n = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("lumicraft-v407-compare-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn frame_req(ws: &serde_json::Value, photo_id: &str) -> BrowseCompareFrameReq {
    BrowseCompareFrameReq {
        workspace_id: ws["workspaceId"].as_str().unwrap().to_string(),
        binding_generation: ws["bindingGeneration"].as_u64().unwrap(),
        photo_id: photo_id.to_string(),
        expected_sha256: None,
        expected_run_id: None,
        variant_id: None,
        revision_token: None,
        mode: "fit".to_string(),
        cx: 0.5,
        cy: 0.5,
        width: 320,
        height: 240,
        force_original: false,
    }
}

#[test]
fn browse_compare_frame_is_read_only_and_checks_expected_binding() {
    let dir = temp_dir();
    std::fs::write(dir.join("a.png"), png(24, 16)).unwrap();
    std::fs::write(dir.join("b.png"), png(32, 18)).unwrap();

    let service = EditorService::new();
    service.attach_archive(&dir.join("data")).unwrap();
    let opened = service.open_group(std::slice::from_ref(&dir)).unwrap();
    let ws = &opened["workspace"];
    let entries = ws["entries"].as_array().unwrap();
    let a = entries[0]["photoId"].as_str().unwrap();
    let b = entries[1]["photoId"].as_str().unwrap();
    let activation = service.activation_id();

    let (meta, bytes) = service.compare_browse_frame(&frame_req(ws, b)).unwrap();
    assert_eq!(meta.photo_id, b);
    assert_eq!(meta.source, "baseline", "无档时取明确基线画面");
    assert_eq!(meta.sha256.len(), 64);
    assert_eq!(meta.effective_width, 32);
    assert_eq!(meta.effective_height, 18);
    assert_eq!(meta.sample, [0, 0, 32, 18]);
    assert!(meta.original_available);
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(service.activation_id(), activation, "只读备图不激活会话");
    assert_eq!(
        service.workspace_snapshot().unwrap().current.as_deref(),
        Some(a),
        "只读备图不改当前编辑指针"
    );

    // 100% 取样走 Region，回执给出真实取样矩形。
    let mut full = frame_req(ws, b);
    full.mode = "full100".into();
    full.width = 8;
    full.height = 6;
    full.cx = 0.0;
    full.cy = 0.0;
    let (full_meta, full_png) = service.compare_browse_frame(&full).unwrap();
    assert_eq!(full_meta.sample, [0, 0, 8, 6]);
    assert_eq!(full_meta.output_width, 8);
    assert_eq!(full_meta.output_height, 6);
    assert_eq!(&full_png[..8], b"\x89PNG\r\n\x1a\n");

    // 比较格续修：错文件绑定拒绝且不标坏、不换当前照片。
    let wrong = ExpectedBrowseVariant {
        variant_id: String::new(),
        revision_token: None,
        sha256: Some("0".repeat(64)),
    };
    let err = service
        .activate_photo_verified(b, Some(&wrong))
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.source.mismatch");
    assert_eq!(service.activation_id(), activation);
    assert_eq!(
        service.workspace_snapshot().unwrap().current.as_deref(),
        Some(a)
    );
    assert!(
        service.workspace_snapshot().unwrap().entries[1]
            .failure
            .is_none(),
        "核对失败不把目标标坏"
    );

    // 正确绑定放行；即使目标已是当前照片也执行核对。
    let right = ExpectedBrowseVariant {
        variant_id: String::new(),
        revision_token: None,
        sha256: Some(meta.sha256.clone()),
    };
    service.activate_photo_verified(b, Some(&right)).unwrap();
    assert!(service.activation_id() > activation);
    assert_eq!(
        service.workspace_snapshot().unwrap().current.as_deref(),
        Some(b)
    );
    service.activate_photo_verified(b, Some(&right)).unwrap();
    assert_eq!(
        service.workspace_snapshot().unwrap().current.as_deref(),
        Some(b)
    );

    // 绑定代次不符必须 fail closed。
    let mut stale = frame_req(ws, b);
    stale.binding_generation += 1;
    let err = service.compare_browse_frame(&stale).unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.compare.workspace");
    assert!(
        matches!(err, ServiceError::Stale(_)),
        "过期绑定必须返回稳定过期码"
    );

    drop(service);
    let _ = std::fs::remove_dir_all(dir);
}
