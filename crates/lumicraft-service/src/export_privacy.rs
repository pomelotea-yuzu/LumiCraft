//! V3-10 · 导出隐私白名单：默认移除来源元数据，可选只保留四项可读取的拍摄参数。
//!
//! 这里只做**白名单投影**：从已读取的可信字段按固定白名单取子集，缺失字段略过，
//! 并给出实际保留范围供确认面板显示。定位、拍摄时间、设备身份、原片缩略图与来源
//! 自由文本一律不复制；必要的色彩标记由编码末端固定写入，不受此选项影响。
//!
//! 值类型用字符串保存：服务层只搬运已解析的稳定值，不重新解释来源字节。真正的
//! EXIF 段写入由编码层按此投影结果追加；当前编码入口尚未暴露元数据注入点，
//! 因此本模块的行为规范与测试覆盖投影本身，写回限制在 Change 任务中如实记录。

use serde::{Deserialize, Serialize};

/// 可保留的拍摄参数（四项白名单）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PhotoTag {
    Shutter,
    Aperture,
    Iso,
    FocalLength,
}

impl PhotoTag {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shutter => "shutter",
            Self::Aperture => "aperture",
            Self::Iso => "iso",
            Self::FocalLength => "focalLength",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "shutter" => Some(Self::Shutter),
            "aperture" => Some(Self::Aperture),
            "iso" => Some(Self::Iso),
            "focalLength" => Some(Self::FocalLength),
            _ => None,
        }
    }
}

/// 隐私策略：默认移除全部；可显式选择保留白名单中的若干项。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacySpec {
    /// 保留的拍摄参数；空集合表示移除全部来源元数据。
    pub keep: Vec<PhotoTag>,
}

impl PrivacySpec {
    #[must_use]
    pub fn strip_all() -> Self {
        Self { keep: Vec::new() }
    }

    /// 从稳定 tag 字符串构造；表外值忽略、重复去重，保持白名单顺序。
    #[must_use]
    pub fn from_keys(keys: &[String]) -> Self {
        let mut keep = Vec::new();
        for tag in PhotoTag::ALL {
            if keys.iter().any(|key| PhotoTag::parse(key) == Some(*tag)) {
                keep.push(*tag);
            }
        }
        Self { keep }
    }
}

impl PhotoTag {
    /// 白名单顺序，投影与摘要都按此顺序，保证稳定。
    pub const ALL: &'static [Self] = &[Self::Shutter, Self::Aperture, Self::Iso, Self::FocalLength];
}

/// 一条来源元数据候选。未读取的字段为 `None`，投影时略过。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceMeta {
    pub shutter: Option<String>,
    pub aperture: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
}

/// 投影结果：实际保留的字段及值，供确认面板显示"实际保留范围"。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeptMeta {
    pub shutter: Option<String>,
    pub aperture: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
}

impl KeptMeta {
    /// 实际保留的 tag 名（按白名单顺序），供 Wire 与队列记录。
    #[must_use]
    pub fn retained_tags(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.shutter.is_some() {
            out.push(PhotoTag::Shutter.as_str());
        }
        if self.aperture.is_some() {
            out.push(PhotoTag::Aperture.as_str());
        }
        if self.iso.is_some() {
            out.push(PhotoTag::Iso.as_str());
        }
        if self.focal_length.is_some() {
            out.push(PhotoTag::FocalLength.as_str());
        }
        out
    }
}

/// 按白名单投影来源元数据；`strip_all` 时结果全空。缺失字段略过，不伪造值。
#[must_use]
pub fn project(spec: &PrivacySpec, source: &SourceMeta) -> KeptMeta {
    let pick = |tag: PhotoTag| -> Option<String> {
        if spec.keep.contains(&tag) {
            match tag {
                PhotoTag::Shutter => source.shutter.clone(),
                PhotoTag::Aperture => source.aperture.clone(),
                PhotoTag::Iso => source.iso.clone(),
                PhotoTag::FocalLength => source.focal_length.clone(),
            }
        } else {
            None
        }
    };
    KeptMeta {
        shutter: pick(PhotoTag::Shutter),
        aperture: pick(PhotoTag::Aperture),
        iso: pick(PhotoTag::Iso),
        focal_length: pick(PhotoTag::FocalLength),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn strip_all_never_keeps_any_source_field() {
        let source = SourceMeta {
            shutter: Some("1/125".into()),
            iso: Some("200".into()),
            ..SourceMeta::default()
        };
        let kept = project(&PrivacySpec::strip_all(), &source);
        assert_eq!(kept.retained_tags(), Vec::<&str>::new());
    }

    #[test]
    fn whitelist_keeps_only_selected_and_present_fields() {
        let source = SourceMeta {
            shutter: Some("1/250".into()),
            aperture: Some("f/2.8".into()),
            iso: None,
            focal_length: Some("35mm".into()),
        };
        let spec = PrivacySpec::from_keys(&[
            "shutter".into(),
            "iso".into(),
            "focalLength".into(),
            "location".into(),
        ]);
        assert_eq!(
            spec.keep,
            vec![PhotoTag::Shutter, PhotoTag::Iso, PhotoTag::FocalLength]
        );
        let kept = project(&spec, &source);
        assert_eq!(kept.shutter.as_deref(), Some("1/250"));
        assert_eq!(kept.aperture, None, "未选字段不保留");
        assert_eq!(kept.iso, None, "缺失字段略过");
        assert_eq!(kept.focal_length.as_deref(), Some("35mm"));
        assert_eq!(kept.retained_tags(), vec!["shutter", "focalLength"]);
    }
}
