//! V3-05/3.1 真实 RAW+JPEG 配对证据端到端（本机登记样片，不入库）。
//!
//! 从真实同拍文件的字节读取 EXIF 拍摄时间与机身，构造配对候选，验证规则引擎
//! 在证据一致时配成一对、矛盾时拒绝。样片：`datasets/proto-photos/_DSC3073.*`。
//!
//! ```text
//! cargo test -p lumicraft-service --test v305_pairing_e2e -- --ignored
//! ```

use lumicraft_io::tiff::jpeg_exif_meta;
use lumicraft_io::{Container, ReadOnlyInput, VerifiedBytes, probe};
use lumicraft_service::pairing::{PairCandidate, PairKind, suggest_pairs};

fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn verified(rel: &str) -> VerifiedBytes {
    let path = repo_root().join(rel);
    let input = ReadOnlyInput::open(&path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES)
        .unwrap_or_else(|e| panic!("{rel} 读不出去（{e}）——本机样片缺失"));
    VerifiedBytes::establish(input)
}

/// 从任一 RAW/JPEG 字节取 (日期, 机身标识)。RAW 走 probe 的 TIFF meta，JPEG 走 EXIF。
fn evidence(bytes: &VerifiedBytes, container: Container) -> (Option<String>, Option<String>) {
    let meta = if container == Container::Jpeg {
        jpeg_exif_meta(bytes.bytes())
    } else {
        probe(bytes.bytes()).meta
    };
    let m = meta.expect("样片应带 EXIF meta");
    let camera = m
        .body_serial
        .or_else(|| match (m.make.as_deref(), m.model.as_deref()) {
            (Some(make), Some(model)) => Some(format!("{make} {model}")),
            _ => None,
        });
    (m.date_time_original, camera)
}

#[test]
#[ignore = "需要本机许可双格式样片（不入库）"]
fn real_raw_jpeg_pair_by_capture_time_and_camera() {
    let raw_bytes = verified("datasets/proto-photos/_DSC3073.NEF");
    let jpg_bytes = verified("datasets/proto-photos/_DSC3073.JPG");
    assert!(probe(raw_bytes.bytes()).container.is_raw());
    assert_eq!(probe(jpg_bytes.bytes()).container, Container::Jpeg);

    let (raw_time, raw_cam) = evidence(&raw_bytes, Container::Raw(lumicraft_io::RawFlavor::Nikon));
    let (jpg_time, jpg_cam) = evidence(&jpg_bytes, Container::Jpeg);
    assert!(raw_time.is_some() && raw_cam.is_some(), "RAW 应有拍摄证据");
    assert_eq!(raw_time, jpg_time, "同拍文件时间应一致");
    assert_eq!(raw_cam, jpg_cam, "同拍文件机身应一致");

    let cs = vec![
        PairCandidate {
            photo_id: "raw".into(),
            stem: "dsc3073".into(),
            rel_dir: String::new(),
            kind: PairKind::Raw,
            date_time: raw_time,
            camera: raw_cam,
        },
        PairCandidate {
            photo_id: "jpg".into(),
            stem: "dsc3073".into(),
            rel_dir: String::new(),
            kind: PairKind::Jpeg,
            date_time: jpg_time,
            camera: jpg_cam,
        },
    ];
    let suggestions = suggest_pairs(&cs);
    assert_eq!(suggestions.len(), 1, "真实同拍应自动配成一对");
    assert_eq!(suggestions[0].raw_id, "raw");
    assert_eq!(suggestions[0].jpeg_id, "jpg");
}

#[test]
#[ignore = "需要本机许可双格式样片（不入库）"]
fn browse_list_reports_pair_suggestion_for_real_pair() {
    use lumicraft_service::OpenSource;

    let d = std::env::temp_dir().join(format!(
        "lumicraft-v305-browse-pair-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    // 复制同拍 RAW + JPEG 到一个独立目录（按自然名同名）。
    std::fs::copy(
        repo_root().join("datasets/proto-photos/_DSC3073.NEF"),
        d.join("_DSC3073.NEF"),
    )
    .unwrap();
    std::fs::copy(
        repo_root().join("datasets/proto-photos/_DSC3073.JPG"),
        d.join("_DSC3073.JPG"),
    )
    .unwrap();

    let service = lumicraft_service::EditorService::new();
    let browsed = service
        .accept_browse(std::slice::from_ref(&d), OpenSource::Directory)
        .expect("接纳浏览清单");
    let ws_id = browsed["workspace"]["workspaceId"].as_str().unwrap();
    let out = service.browse_pair_suggestions(ws_id).expect("配对建议");
    let pairs = out["pairs"].as_array().expect("pairs 数组");
    assert_eq!(pairs.len(), 1, "真实同拍一对应给出一条配对建议");
    assert!(pairs[0]["rawId"].as_str().is_some_and(|s| s.contains('p')));
    assert!(pairs[0]["jpegId"].as_str().is_some_and(|s| s.contains('p')));
    assert_ne!(pairs[0]["rawId"], pairs[0]["jpegId"]);

    std::fs::remove_dir_all(&d).unwrap();
}
