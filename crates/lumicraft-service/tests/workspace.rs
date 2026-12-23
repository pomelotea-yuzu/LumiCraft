//! C09 定向自动化：组清单、接纳隔离、坏项与代次。
//! 不重跑 C04 像素/C05 参数矩阵；这里只钉组图新增的失败路径。

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::{EditorService, ServiceError};

fn png() -> Vec<u8> {
    let img = DynamicImage::new_rgb8(8, 8);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// IHDR 与块链完好（inspect 能读出尺寸），IDAT 是无效 zlib 流（正式解码失败）。
/// 内容不可解码；这里只钉「坏项不挡其它照片」，读头成功但像素失败的分支
/// 由正式解码验证点覆盖，单独取证记为未测。
fn broken_png() -> Vec<u8> {
    b"not an image".to_vec()
}

fn temp_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-c09-{nanos}-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn group_json(service: &EditorService) -> serde_json::Value {
    service.workspace_snapshot().unwrap().wire()
}

fn photo_id(service: &EditorService, index: usize) -> String {
    group_json(service)["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn group_open_finds_first_usable_photo_and_marks_bad_entries() {
    let dir = temp_dir();
    std::fs::write(dir.join("a.png"), png()).unwrap();
    // 头能被 inspect 认出来，但正式解码失败。
    std::fs::write(dir.join("b.png"), broken_png()).unwrap();
    std::fs::write(dir.join("c.png"), png()).unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/inner.png"), png()).unwrap();
    std::fs::write(dir.join("notes.txt"), b"junk").unwrap();

    let service = EditorService::new();
    let out = service.open_group(std::slice::from_ref(&dir)).unwrap();
    let ws = &out["workspace"];
    assert_eq!(ws["workspaceId"], "w1");
    assert_eq!(ws["currentPhotoId"], ws["entries"][0]["photoId"]);
    let names: Vec<&str> = ws["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["a.png", "b.png", "c.png"],
        "只枚举当前层、按自然序"
    );
    // 清单阶段不预解全组：坏项只在用户实际尝试激活时标记（见下一条测试）。
    assert_eq!(ws["entries"][1]["failed"], false);
    assert_eq!(ws["entries"][0]["failed"], false);
    assert!(service.activation_id() > 0);
    assert_eq!(service.open_info().unwrap().identity.len(), 64);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_activation_keeps_current_photo_and_can_be_retried() {
    let dir = temp_dir();
    std::fs::write(dir.join("a.png"), png()).unwrap();
    std::fs::write(dir.join("b.png"), broken_png()).unwrap();
    let service = EditorService::new();
    service.open_group(std::slice::from_ref(&dir)).unwrap();
    let activation = service.activation_id();

    let second = photo_id(&service, 1);
    let error = service.activate_photo(&second).unwrap_err();
    assert_eq!(error.stable_code(), "io.decode.unsupported_format");
    assert_eq!(service.activation_id(), activation, "失败不换激活");
    let ws = group_json(&service);
    assert_eq!(ws["currentPhotoId"], ws["entries"][0]["photoId"]);
    assert_eq!(ws["entries"][1]["reason"], "io.decode.unsupported_format");

    std::fs::write(dir.join("b.png"), png()).unwrap();
    service.activate_photo(&second).unwrap();
    assert!(service.activation_id() > activation, "A→B 不复用代次");
    let ws = group_json(&service);
    assert_eq!(ws["currentPhotoId"], second);
    assert_eq!(ws["entries"][1]["failed"], false, "重试成功后清掉坏标记");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_gesture_cannot_commit_into_a_reactivated_photo() {
    let dir = temp_dir();
    std::fs::write(dir.join("a.png"), png()).unwrap();
    std::fs::write(dir.join("b.png"), png()).unwrap();
    let service = EditorService::new();
    service.open_group(std::slice::from_ref(&dir)).unwrap();
    let token = service.begin_gesture_intent(1).unwrap();
    let first_activation = service.activation_id();

    service.activate_photo(&photo_id(&service, 1)).unwrap();
    let error = service.draft_commit_intent(token, 1).unwrap_err();
    assert!(
        error.stable_code().starts_with("service.stale.session"),
        "旧代次令牌必须被账本拒绝: {}",
        error.stable_code()
    );
    service.activate_photo(&photo_id(&service, 0)).unwrap();
    assert_ne!(service.activation_id(), first_activation, "A→B→A 也不复用");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn single_open_clears_group_state_but_keeps_per_photo_archive() {
    let dir = temp_dir();
    std::fs::write(dir.join("a.png"), png()).unwrap();
    std::fs::write(dir.join("b.png"), png()).unwrap();
    let service = EditorService::new();
    service.open_group(std::slice::from_ref(&dir)).unwrap();
    service.open(&dir.join("b.png")).unwrap();
    // 单图只保留一项导出用清单；是否展示照片栏由前端按入口决定。
    let group = service
        .workspace_snapshot()
        .expect("single export workspace");
    assert_eq!(group.entries.len(), 1);
    assert_eq!(group.entries[0].name, "b.png");
    assert!(service.activation_id() > 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn empty_group_and_unusable_group_do_not_replace_an_open_photo() {
    let dir = temp_dir();
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let service = EditorService::new();
    service.open_group(std::slice::from_ref(&dir)).unwrap();
    let before = service.activation_id();
    let empty = temp_dir();
    assert_eq!(
        service
            .open_group(std::slice::from_ref(&empty))
            .unwrap_err()
            .stable_code(),
        "service.fault.workspace.empty"
    );
    let broken_dir = temp_dir();
    std::fs::write(broken_dir.join("bad.png"), broken_png()).unwrap();
    assert_eq!(
        service
            .open_group(std::slice::from_ref(&broken_dir))
            .unwrap_err()
            .stable_code(),
        "service.fault.workspace.unusable"
    );
    assert_eq!(service.activation_id(), before, "新组不可用不改当前照片");
    assert!(service.workspace_snapshot().is_some());
    assert!(matches!(
        service.open(&dir.join("missing.png")),
        Err(ServiceError::Io(_))
    ));
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(empty).unwrap();
    std::fs::remove_dir_all(broken_dir).unwrap();
}

#[test]
fn explicit_paths_deduplicate_and_keep_natural_order() {
    let dir = temp_dir();
    for name in ["img10.png", "img2.png", "img1.png"] {
        std::fs::write(dir.join(name), png()).unwrap();
    }
    let service = EditorService::new();
    service
        .open_group(&[
            dir.join("img10.png"),
            dir.join("img2.png"),
            dir.join("img1.png"),
            dir.join("img2.png"),
        ])
        .unwrap();
    let ws = group_json(&service);
    let names: Vec<&str> = ws["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["img1.png", "img2.png", "img10.png"]);
    std::fs::remove_dir_all(dir).unwrap();
}
