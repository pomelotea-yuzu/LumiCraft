//! V3-14 · 2.5/2.6：脸↔人归属的服务层装配（当前代次人物覆盖）。
//! 用合成人物候选 + 直接构造的脸观测（S 坐标），无需真机 Vision。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::implicit_clone,
    reason = "服务集成测试，panic 即取证失败"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{CoverageRect, FaceBox};
use lumicraft_service::face_person::{FaceObservation, assign_faces_to_people};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lc-v314-fp-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn source(path: &Path) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([30 + x as u8 * 3, 40 + y as u8 * 4, 90, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// 两人各占左右半幅的合成人物供应者。
#[derive(Debug)]
struct TwoPeople;

impl PersonProvider for TwoPeople {
    fn version(&self) -> String {
        "synthetic.person.two.r1".into()
    }
    fn segment(
        &self,
        proxy: &ProxyImage,
        max_candidates: u32,
    ) -> Result<Vec<RawCandidate>, ServiceError> {
        // 蒙版栅格即整幅代理；rect 在蒙版网格内取左/右半幅，map_rect 回投到 S 的左右半。
        let w = proxy.width;
        let h = proxy.height;
        let half = w / 2;
        let raw = |instance, x0| {
            let mut samples = vec![0.0; (w * h) as usize];
            for y in 0..h as usize {
                for x in x0 as usize..(x0 + half) as usize {
                    samples[y * w as usize + x] = 1.0;
                }
            }
            RawCandidate {
                instance,
                width: w,
                height: h,
                rect: CoverageRect {
                    x0: 0,
                    y0: 0,
                    x1: w,
                    y1: h,
                },
                samples,
                fraction: 0.3,
            }
        };
        Ok(vec![raw(1, 0), raw(2, half)]
            .into_iter()
            .take(max_candidates as usize)
            .collect())
    }
}

fn face(face: u32, x0: f32, landmarks: &[(f32, f32)]) -> FaceObservation {
    FaceObservation {
        face,
        box_s: FaceBox {
            x0,
            y0: 10.0,
            x1: x0 + 20.0,
            y1: 34.0,
        },
        landmarks: landmarks.to_vec(),
        truncated: false,
    }
}

fn service(root: &Path) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&root.join("workspace")).unwrap();
    let img = root.join("sample.png");
    source(&img);
    s.open_group(&[img]).unwrap();
    s.install_person_provider_for_test(Arc::new(TwoPeople))
        .unwrap();
    s
}

#[test]
fn service_assigns_faces_to_current_people() {
    let root = dir("assign");
    let service = service(&root);
    service.request_person_candidates().unwrap();
    let observations = vec![
        face(
            1,
            10.0,
            &[(12.0, 15.0), (20.0, 20.0), (28.0, 25.0), (18.0, 30.0)],
        ),
        face(
            2,
            40.0,
            &[(42.0, 15.0), (50.0, 20.0), (58.0, 25.0), (48.0, 30.0)],
        ),
    ];
    let assignment = service.assign_faces_to_current_people(&observations);
    assert!(assignment.all_unique(), "faces={:?}", assignment.faces);
    assert_eq!(assignment.faces[0].person, Some(0));
    assert_eq!(assignment.faces[1].person, Some(1));
}

#[test]
fn stale_generation_has_no_people_to_assign() {
    let root = dir("stale");
    let service = service(&root);
    // 未请求人物候选 → 当前无人物覆盖 → 全 unresolved。
    let assignment = service.assign_faces_to_current_people(&[face(1, 10.0, &[(12.0, 15.0)])]);
    assert!(!assignment.all_unique());
    assert!(assignment.faces.iter().all(|f| f.status == "unresolved"));
}

#[test]
fn assignment_is_deterministic_across_calls() {
    let root = dir("pure");
    let service = service(&root);
    service.request_person_candidates().unwrap();
    let obs = vec![face(
        1,
        10.0,
        &[(12.0, 15.0), (20.0, 20.0), (28.0, 25.0), (18.0, 30.0)],
    )];
    let first = service.assign_faces_to_current_people(&obs);
    let second = service.assign_faces_to_current_people(&obs);
    assert_eq!(first.faces, second.faces, "同一输入归属须确定");
    // 纯函数入口：同名次的两人半幅覆盖，归属与服务入口一致。
    let people = 2;
    let weight = |person: usize, x: f32, _y: f32| -> f32 {
        if (person == 0 && x < 32.0) || (person == 1 && x >= 32.0) {
            1.0
        } else {
            0.0
        }
    };
    let pure = assign_faces_to_people(&obs, people, weight);
    assert_eq!(pure.faces, first.faces);
}

#[test]
fn confirm_face_range_writes_auto_face_object() {
    use lumicraft_core::{AutoSelectKind, RangeKind};
    let root = dir("face-range");
    let service = service(&root);
    let face = FaceBox {
        x0: 20.0,
        y0: 12.0,
        x1: 44.0,
        y1: 36.0,
    };
    let confirm = service.confirm_face_range(&face, Some(0), 0.2).unwrap();
    assert!(confirm.object_id.starts_with("auto-face-"));
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&confirm.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.reference.kind, RangeKind::Auto(AutoSelectKind::Face));
    assert!(stored.samples.iter().any(|&v| v > 0.9), "脸框内应有满覆盖");
    assert!(
        stored.samples.iter().any(|&v| v > 0.0 && v < 1.0),
        "边缘应有软过渡"
    );
    assert!(stored.samples.iter().all(|&v| (0.0..=1.0).contains(&v)));
    assert!(stored.binding().is_ok());
}

#[test]
fn confirm_face_range_rejects_invalid_and_outside_box() {
    let root = dir("face-guard");
    let service = service(&root);
    let bad = FaceBox {
        x0: 10.0,
        y0: 10.0,
        x1: 0.0,
        y1: 0.0,
    };
    assert!(matches!(
        service.confirm_face_range(&bad, None, 0.2),
        Err(ServiceError::Fault("face_range.bad_box"))
    ));
    // 脸框完全落在源外（源 64×48）→ 拒绝。
    let outside = FaceBox {
        x0: 200.0,
        y0: 200.0,
        x1: 220.0,
        y1: 220.0,
    };
    assert!(matches!(
        service.confirm_face_range(&outside, None, 0.2),
        Err(ServiceError::Fault("face_range.outside_source"))
    ));
}
