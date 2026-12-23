//! FIX06-02：真 RAW 正式 Region 预览与冻结 Current/Original PNG 像素对照。
//! 原片只由环境指向、不会改动；输出保留在隔离验收目录。

#![cfg(target_os = "macos")]
#![allow(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::similar_names
)]

use lumicraft_core::{
    BrushStroke, Domain, GradientEnd, LocalRegion, ParamKey, ParamSet, PixelRegion, RegionGeometry,
    RenderTarget,
};
use lumicraft_service::batch_export::{
    BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
};
use lumicraft_service::{
    EditPatch, EditorService, Observation, OutputFormat, ParamValue, PreviewDecision, PreviewEvent,
    ViewportSignature,
};
use std::path::Path;

#[test]
#[ignore = "需要本机已准入的真 RAW、独立验收目录和 Core Image"]
fn raw_brush_region_matches_frozen_png_across_tiles() {
    let raw = std::env::var_os("FIX06_RAW").expect("设置 FIX06_RAW 指向本机已准入的真 NEF");
    let out = std::path::PathBuf::from(
        std::env::var_os("FIX06_OUT").expect("设置 FIX06_OUT 指向尚未创建的隔离验收目录"),
    );
    std::fs::create_dir(&out).unwrap();
    let service = EditorService::new();
    service.attach_archive(&out.join("data")).unwrap();
    let opened = service.open(Path::new(&raw)).unwrap();
    assert_eq!(opened.source_kind, lumicraft_core::SourceKind::Raw);
    assert_eq!(opened.effective_size, (5568, 3712), "固定验收构图与块索引");
    let geo = service.composition(&Observation::After).unwrap();
    assert_eq!(geo.source, geo.output, "no crop or rotate in this probe");
    let seam_x = (geo.output.width / 2 / 256) * 256;
    let center_y = geo.output.height / 2;
    let roi = PixelRegion {
        x: seam_x - 80,
        y: center_y - 48,
        width: 160,
        height: 96,
    };
    let capture = |seq| {
        let v = ViewportSignature {
            width: roi.width,
            height: roi.height,
            pan_x: i32::try_from(roi.x).unwrap(),
            pan_y: i32::try_from(roi.y).unwrap(),
            dpr_milli: 1000,
        };
        let task = match service
            .request_preview(seq, v, RenderTarget::Region(roi))
            .unwrap()
        {
            PreviewDecision::Start(task) => task,
            other @ PreviewDecision::Queue(_) => panic!("unexpected preview decision {other:?}"),
        };
        let snap = service.committed().unwrap();
        assert_eq!(task.snapshot.imaging_id(), snap.imaging_id());
        let frame = service.execute_preview(&task).unwrap();
        let bytes = frame.pixels.rgba.clone();
        assert_eq!(
            (frame.pixels.width, frame.pixels.height),
            (roi.width, roi.height)
        );
        assert!(
            service
                .complete_preview(task.token, Ok(frame))
                .events
                .iter()
                .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
        );
        bytes
    };
    let mut params = ParamSet::new();
    params
        .insert(
            &ParamKey::new(Domain::Exposure, "ev"),
            ParamValue::F32(1.25),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    let point = |dx: i32| GradientEnd {
        x: (i32::try_from(seam_x).unwrap() + dx) as f32,
        y: center_y as f32,
    };
    let region = LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Brush {
            strokes: vec![BrushStroke {
                erase: false,
                radius: 18.0,
                feather: 0.5,
                paths: vec![vec![point(-49), point(0), point(49)]],
            }],
        },
        params,
    };
    let set_brush = |enabled| {
        let gesture = service.begin_gesture().unwrap();
        service
            .draft_apply(
                gesture,
                &[EditPatch::LocalRegion(LocalRegion {
                    enabled,
                    ..region.clone()
                })],
            )
            .unwrap();
        service.draft_commit(gesture).unwrap();
        service.commit().unwrap();
    };
    set_brush(true);
    let before_blocks = service.block_cache_stats();
    let edited = capture(1);
    let after_blocks = service.block_cache_stats();
    let block_misses = after_blocks.misses - before_blocks.misses;
    let block_inserts = after_blocks.inserts - before_blocks.inserts;
    println!(
        "FIX06-02 actual block_misses={block_misses} block_inserts={block_inserts} block_resident_bytes={}",
        after_blocks.bytes
    );
    assert_eq!(
        (block_misses, block_inserts),
        (2, 2),
        "expected the fixed-grid ROI to cross two tiles"
    );
    assert_eq!(after_blocks.bytes - before_blocks.bytes, 2 * 256 * 256 * 16);
    let rev = service.revision().unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let variant = service.variant_info();
    let target = out.join("painted.png");
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.unwrap(),
        activation_id: service.activation_id(),
        base_revision: rev,
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: Some(target.clone()),
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let BatchStart::Accepted(batch) = service.export_begin(&req).unwrap() else {
        panic!("busy")
    };
    let done = service.export_drive(batch.id).unwrap();
    assert!(
        done.done
            && done.items.len() == 1
            && matches!(done.items[0].state, BatchItemState::Published { .. }),
        "{done:?}"
    );
    let image = image::open(&target).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (geo.output.width, geo.output.height));
    set_brush(false);
    let disabled = capture(2);
    let (mut max_diff, mut painted_left, mut painted_right, mut outside_diff) = (0, 0, 0, 0);
    for y in 0..roi.height {
        for x in 0..roi.width {
            let i = ((y * roi.width + x) * 4) as usize;
            for (a, b) in edited[i..i + 4]
                .iter()
                .zip(image.get_pixel(roi.x + x, roi.y + y).0)
            {
                max_diff = max_diff.max(a.abs_diff(b));
            }
            if edited[i..i + 4] != disabled[i..i + 4] {
                if !(22..=74).contains(&y) {
                    outside_diff += 1;
                } else if x < 80 {
                    painted_left += 1;
                } else {
                    painted_right += 1;
                }
            }
        }
    }
    println!(
        "FIX06-02 dimensions={}x{} rev={rev} batch={} roi=({},{},{},{}) seam_x={seam_x} compared_px={} max_rgba_diff={max_diff} painted_left={painted_left} painted_right={painted_right} outside_diff={outside_diff}",
        image.width(),
        image.height(),
        batch.id,
        roi.x,
        roi.y,
        roi.width,
        roi.height,
        roi.width * roi.height
    );
    assert_eq!(
        max_diff, 0,
        "accurate ROI differs from independently decoded frozen Original PNG"
    );
    assert_eq!(outside_diff, 0, "pixels well outside brush changed");
    assert!(
        painted_left > 0 && painted_right > 0,
        "brush effect must be observable on both sides of seam"
    );
}
