//! V3-14 · 2.5/2.6：脸↔人归属的服务层装配与逐人部位候选。
//!
//! 平台脸观测（脸框 + 关键点在 S 坐标）与逐人规范覆盖在权威边界装配，
//! 交给 core 的 `attribute_face_to_person` 做唯一判定；交叠/冲突/漏脸列待确认，
//! 不按画面次序猜人。纯装配函数用合成覆盖测试，无需真机 Vision。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "脸框坐标先钳到源范围再转整数，源尺寸远小于 2^24"
)]

use std::sync::Arc;

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, CoverageMap, CoverageRect, FaceAttribution, FaceBox,
    RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
    attribute_face_to_person, face_oval_samples,
};

use crate::archive::StoredRangeObject;
use crate::error::ServiceError;
use crate::manual_mask_range::RangeConfirmWire;

/// 一处脸观测：定位框与关键点都在 S 像素坐标（像素中心口径，左上原点）。
/// `face` 是脸序号（仅本次命中的临时编号，不进存档）；`truncated` 表示列表被容量截断。
#[derive(Debug, Clone)]
pub struct FaceObservation {
    pub face: u32,
    pub box_s: FaceBox,
    pub landmarks: Vec<(f32, f32)>,
    pub truncated: bool,
}

/// 一处脸归属结果：脸序号、归属人物序号（None=待确认/未判）、状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacePersonWire {
    pub face: u32,
    pub person: Option<usize>,
    pub status: &'static str,
}

/// 逐脸归属结果集：含待确认项与整体截断标记。
#[derive(Debug, Clone)]
pub struct FacePersonAssignment {
    pub faces: Vec<FacePersonWire>,
    pub truncated: bool,
}

impl FacePersonAssignment {
    /// 是否所有脸都唯一归属（无待确认项）。
    #[must_use]
    pub fn all_unique(&self) -> bool {
        !self.faces.is_empty() && self.faces.iter().all(|f| f.status == "unique") && !self.truncated
    }
}

/// 把逐脸观测与逐人覆盖装配成归属结果。
///
/// `people` 顺序即人物序号；`weight(person, x, y)` 由调用方从该人的 `CoverageMap`
/// 取权重。归属唯一写 `person`，歧义/未判写 `None` 并分别标注 `ambiguous`/`unresolved`，
/// 列表截断时整体 `truncated=true` 且所有归属降级为待确认（不能误认完整结果）。
#[must_use]
pub fn assign_faces_to_people<F>(
    observations: &[FaceObservation],
    people: usize,
    weight: F,
) -> FacePersonAssignment
where
    F: Fn(usize, f32, f32) -> f32,
{
    let truncated = observations.iter().any(|o| o.truncated);
    let faces = observations
        .iter()
        .map(|obs| {
            let attribution = if truncated {
                FaceAttribution::Ambiguous
            } else {
                attribute_face_to_person(&obs.box_s, &obs.landmarks, people, &weight)
            };
            match attribution {
                FaceAttribution::Unique(person) => FacePersonWire {
                    face: obs.face,
                    person: Some(person),
                    status: "unique",
                },
                FaceAttribution::Ambiguous => FacePersonWire {
                    face: obs.face,
                    person: None,
                    status: "ambiguous",
                },
                FaceAttribution::Unresolved => FacePersonWire {
                    face: obs.face,
                    person: None,
                    status: "unresolved",
                },
            }
        })
        .collect();
    FacePersonAssignment { faces, truncated }
}

/// 从逐人覆盖构造归属用的权重取函数：矩形外为 0，内部按覆盖图双线性取值。
/// 借用覆盖引用，不拷贝栅格。
pub fn person_weight_fn(coverages: &[Arc<CoverageMap>]) -> impl Fn(usize, f32, f32) -> f32 + '_ {
    move |person, x, y| {
        coverages
            .get(person)
            .map_or(0.0, |coverage| coverage.weight_at(x, y))
    }
}

impl crate::EditorService {
    /// 把调用方给出的逐脸观测（S 坐标）归属到当前代次的人物候选。
    ///
    /// 脸框/关键点由平台脸桥映射到 S 后传入；本方法只读取当前人物的只读覆盖，
    /// 代次失效时人物集为空，归属全为 `unresolved`（不误绑旧人）。不写文档、不进存档。
    #[must_use]
    pub fn assign_faces_to_current_people(
        &self,
        observations: &[FaceObservation],
    ) -> FacePersonAssignment {
        let people = self.current_person_coverages(None);
        let weight = person_weight_fn(&people);
        assign_faces_to_people(observations, people.len(), weight)
    }

    /// V3-14 · 2.6：从脸框生成面部范围（`auto_face`）覆盖对象，供挂到
    /// `ComponentGeometry::Automatic(selection=Face)`。只覆盖脸框内椭圆软边，
    /// 不复制整人/肤色阈值。`person` 为归属人物序号（可 `None` 表示手工补选，
    /// 由调用方记录到命名蒙版的 `person_id`，不影响范围本体）。
    ///
    /// # Errors
    /// 脸框无效、无会话、无档库或写失败。
    pub fn confirm_face_range(
        &self,
        face: &FaceBox,
        person: Option<usize>,
        feather: f32,
    ) -> Result<RangeConfirmWire, ServiceError> {
        use std::sync::atomic::Ordering;
        static OBJECT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

        if !face.is_valid() {
            return Err(ServiceError::Fault("face_range.bad_box"));
        }
        // 代理网格分辨率与源网格同口径；脸框在 S 坐标，直接按脸框像素跨度取栅格。
        let width = (face.x1 - face.x0).round().max(2.0) as u32;
        let height = (face.y1 - face.y0).round().max(2.0) as u32;
        let samples = face_oval_samples(face, width, height, feather);
        if samples.is_empty() || samples.iter().all(|&v| v <= 0.0) {
            return Err(ServiceError::Fault("face_range.empty"));
        }
        let (source_hex, source_size, develop_prefix) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (
                session.source.identity.as_hex(),
                session.source.effective_size,
                snapshot.develop_key(),
            )
        };
        let rect = CoverageRect {
            x0: face.x0.floor().max(0.0) as u32,
            y0: face.y0.floor().max(0.0) as u32,
            x1: (face.x1.ceil() as u32).min(source_size.0),
            y1: (face.y1.ceil() as u32).min(source_size.1),
        };
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            return Err(ServiceError::Fault("face_range.outside_source"));
        }
        let mut reference = RangeObjectRef {
            object_id: String::new(),
            kind: RangeKind::Auto(AutoSelectKind::Face),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex,
            source_size,
            rect,
            width,
            height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let coverage =
            lumicraft_core::build_range_coverage(&reference, width, height, samples.clone().into())
                .map_err(|_| ServiceError::Fault("face_range.coverage"))?;
        reference.content_id = coverage.content_id().to_string();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        reference.object_id = format!(
            "auto-face-{nanos:016x}-{}",
            OBJECT_SEQ.fetch_add(1, Ordering::SeqCst)
        );
        let _ = person; // 归属信息由调用方写入命名蒙版的 person_id，不进覆盖对象本体。
        let stored = StoredRangeObject {
            reference: reference.clone(),
            samples: samples.into(),
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive
            .put_range_object(&stored)
            .map_err(|_| ServiceError::Fault("face_range.persist"))?;
        Ok(RangeConfirmWire {
            object_id: reference.object_id,
            develop_prefix,
            content_id: reference.content_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::CoverageRect;

    fn coverage(object_id: &str, rect: CoverageRect, value: f32) -> Arc<CoverageMap> {
        let reference = lumicraft_core::manual_mask_range::RangeObjectRef {
            object_id: object_id.to_string(),
            kind: lumicraft_core::RangeKind::Auto(lumicraft_core::AutoSelectKind::Person),
            schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "cd".to_string(),
            source_size: (100, 100),
            rect,
            width: rect.width(),
            height: rect.height(),
            content_id: String::new(),
            geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
            object_version: lumicraft_core::AUTO_REGION_RULE_VERSION,
        };
        let samples = vec![value; (rect.width() * rect.height()) as usize];
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            rect.width(),
            rect.height(),
            samples.into(),
        )
        .unwrap();
        Arc::new(coverage)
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

    #[test]
    fn two_faces_assign_to_distinct_people() {
        // 两人各占左右半幅；左脸→人物0，右脸→人物1。
        let people = vec![
            coverage(
                "p0",
                CoverageRect {
                    x0: 0,
                    y0: 0,
                    x1: 50,
                    y1: 100,
                },
                1.0,
            ),
            coverage(
                "p1",
                CoverageRect {
                    x0: 50,
                    y0: 0,
                    x1: 100,
                    y1: 100,
                },
                1.0,
            ),
        ];
        let weight = person_weight_fn(&people);
        let observations = vec![
            face(
                1,
                10.0,
                &[(12.0, 15.0), (20.0, 20.0), (28.0, 25.0), (18.0, 30.0)],
            ),
            face(
                2,
                70.0,
                &[(72.0, 15.0), (80.0, 20.0), (88.0, 25.0), (78.0, 30.0)],
            ),
        ];
        let assignment = assign_faces_to_people(&observations, people.len(), weight);
        assert!(assignment.all_unique());
        assert_eq!(assignment.faces[0].person, Some(0));
        assert_eq!(assignment.faces[1].person, Some(1));
    }

    #[test]
    fn boundary_face_is_pending_not_guessed() {
        let people = vec![
            coverage(
                "p0",
                CoverageRect {
                    x0: 0,
                    y0: 0,
                    x1: 50,
                    y1: 100,
                },
                1.0,
            ),
            coverage(
                "p1",
                CoverageRect {
                    x0: 50,
                    y0: 0,
                    x1: 100,
                    y1: 100,
                },
                1.0,
            ),
        ];
        let weight = person_weight_fn(&people);
        // 脸框跨中线，关键点各半 → 待确认。
        let observations = vec![face(
            1,
            40.0,
            &[(42.0, 15.0), (58.0, 20.0), (45.0, 25.0), (55.0, 30.0)],
        )];
        let assignment = assign_faces_to_people(&observations, people.len(), weight);
        assert!(!assignment.all_unique());
        assert_eq!(assignment.faces[0].status, "ambiguous");
        assert_eq!(assignment.faces[0].person, None);
    }

    #[test]
    fn truncated_observation_downgrades_all_to_pending() {
        let people = vec![coverage(
            "p0",
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: 100,
                y1: 100,
            },
            1.0,
        )];
        let weight = person_weight_fn(&people);
        let mut obs = face(
            1,
            10.0,
            &[(12.0, 15.0), (20.0, 20.0), (28.0, 25.0), (18.0, 30.0)],
        );
        obs.truncated = true;
        let assignment = assign_faces_to_people(&[obs], people.len(), weight);
        assert!(assignment.truncated);
        assert_eq!(assignment.faces[0].status, "ambiguous");
        assert!(!assignment.all_unique());
    }

    #[test]
    fn missing_face_or_people_is_unresolved() {
        let people = vec![coverage(
            "p0",
            CoverageRect {
                x0: 0,
                y0: 0,
                x1: 100,
                y1: 100,
            },
            1.0,
        )];
        let weight = person_weight_fn(&people);
        let mut obs = face(1, 10.0, &[]);
        let assignment = assign_faces_to_people(&[obs.clone()], people.len(), &weight);
        assert_eq!(assignment.faces[0].status, "unresolved");
        obs.landmarks = vec![(12.0, 15.0)];
        let assignment = assign_faces_to_people(&[obs], 0, &weight);
        assert_eq!(assignment.faces[0].status, "unresolved");
    }
}
