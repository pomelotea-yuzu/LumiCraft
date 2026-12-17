//! V3-09 · 显影预设的有界读取与结构识别。
//!
//! 只做"文件是什么、含哪些原始键值"这一半；把键值转成 `LumiCraft` 参数、判定兼容性的
//! 另一半在 service 层。这样 io 不依赖成像规格，转换规则可独立演进（design §2）。
//!
//! 边界固定：文件字节、解析深度、字段数、字符串字节都有上限；超限与损坏按整文件拒绝，
//! 批内其它文件继续。XML 禁用 DTD 与外部实体；Lua 只解析 `s = { … }` 字面量表，
//! 不运行表达式、不调用外部程序。

use std::collections::BTreeMap;

/// 单份预设文件字节上限。
pub const PRESET_MAX_FILE_BYTES: u64 = 256 * 1024;
/// 解析嵌套深度上限。
pub const PRESET_MAX_DEPTH: usize = 16;
/// 单个文件解析出的字段数上限。
pub const PRESET_MAX_FIELDS: usize = 512;
/// 单个字符串字面量字节上限。
pub const PRESET_MAX_STRING_BYTES: usize = 4096;
/// 单个数值字面量字符数上限。
pub const PRESET_MAX_NUMBER_CHARS: usize = 64;

/// 识别出的预设文件格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetFormat {
    Lrtemplate,
    Xmp,
}

impl PresetFormat {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lrtemplate => "lrtemplate",
            Self::Xmp => "xmp",
        }
    }
}

/// 一个原始设置值：数值字面量或字符串字面量；bool 也编码成数值 0/1。
#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    Number(f64),
    Text(String),
    /// 嵌套字面量表；解析阶段用，扁平化后不存在于最终设置表。
    Table(BTreeMap<String, SettingValue>),
}

impl SettingValue {
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(v) => Some(*v),
            Self::Text(_) | Self::Table(_) => None,
        }
    }

    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(v) => Some(v),
            Self::Number(_) | Self::Table(_) => None,
        }
    }

    #[must_use]
    pub fn as_table(&self) -> Option<&BTreeMap<String, SettingValue>> {
        match self {
            Self::Table(v) => Some(v),
            Self::Number(_) | Self::Text(_) => None,
        }
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&SettingValue> {
        self.as_table()?.get(key)
    }
}

/// 一份被识别的显影预设：格式、标题、处理版本与原始设置表。
#[derive(Debug, Clone, PartialEq)]
pub struct DevelopPreset {
    pub format: PresetFormat,
    pub title: String,
    /// `ProcessVersion`，如 `11.0`；缺失为 `None`（只允许双边核实的近似量转换）。
    pub process_version: Option<String>,
    /// 原始键值；键保留源命名（如 `Exposure2012`），排序稳定。
    pub settings: BTreeMap<String, SettingValue>,
}

/// 文件级拒绝原因，稳定码不携带原文或数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetError {
    TooLarge,
    BadSyntax,
    DepthExceeded,
    TooManyFields,
    StringTooLong,
    UnsupportedType,
    MissingIdentity,
    PerPhotoBinding,
    DtdForbidden,
    LineTooLong,
}

impl PresetError {
    #[must_use]
    pub const fn stable_code(self) -> &'static str {
        match self {
            Self::TooLarge => "preset.too_large",
            Self::BadSyntax => "preset.bad_syntax",
            Self::DepthExceeded => "preset.depth",
            Self::TooManyFields => "preset.fields",
            Self::StringTooLong => "preset.string",
            Self::UnsupportedType => "preset.type",
            Self::MissingIdentity => "preset.identity",
            Self::PerPhotoBinding => "preset.per_photo",
            Self::DtdForbidden => "preset.dtd",
            Self::LineTooLong => "preset.line",
        }
    }
}

impl core::fmt::Display for PresetError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.stable_code())
    }
}

impl std::error::Error for PresetError {}

fn check_size(bytes: &[u8]) -> Result<(), PresetError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > PRESET_MAX_FILE_BYTES {
        Err(PresetError::TooLarge)
    } else {
        Ok(())
    }
}

/// 按后缀选择候选读入器；内容必须通过检查才入库。
///
/// # Errors
///
/// 后缀未知、文件或结构不合法。
pub fn parse_preset(bytes: &[u8], file_name: &str) -> Result<DevelopPreset, PresetError> {
    let ext = std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "lrtemplate" {
        parse_lrtemplate(bytes)
    } else if ext == "xmp" {
        parse_xmp(bytes)
    } else {
        Err(PresetError::UnsupportedType)
    }
}

// ---------------- .lrtemplate：Lua 字面量表 ----------------

/// 只接受 `s = { … }`，`type = "Develop"`，`value.settings` 参数表。
/// 拒绝任何控制结构、函数调用与表达式；只解析字符串/数值/bool/嵌套表这四种字面量。
///
/// # Errors
///
/// 见 [`PresetError`]。
pub fn parse_lrtemplate(bytes: &[u8]) -> Result<DevelopPreset, PresetError> {
    check_size(bytes)?;
    let text = std::str::from_utf8(bytes).map_err(|_| PresetError::BadSyntax)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // 正向识别 `s = {`：只取第一个赋值，表体必须由扫描器界定。
    let assign = find_top_level_assign(text, "s")?;
    let body = table_body(text, assign)?;
    let mut parser = LuaScanner::new(body);
    let root = parser.parse_table(0)?;
    parser.skip_ws_comments();
    if !parser.at_end() {
        return Err(PresetError::BadSyntax);
    }
    // 类型核对：type = "Develop"（其它预设类型整份拒绝）。
    let preset_type = root
        .get("type")
        .and_then(SettingValue::as_text)
        .ok_or(PresetError::UnsupportedType)?;
    if preset_type != "Develop" {
        return Err(PresetError::UnsupportedType);
    }
    let value = root.get("value").ok_or(PresetError::BadSyntax)?;
    let settings = match value {
        SettingValue::Table(map) => map.get("settings").cloned().ok_or(PresetError::BadSyntax)?,
        _ => return Err(PresetError::BadSyntax),
    };
    let SettingValue::Table(settings) = settings else {
        return Err(PresetError::BadSyntax);
    };
    let mut flat = BTreeMap::new();
    flatten_numeric(&settings, &mut flat)?;
    let title = root
        .get("title")
        .and_then(SettingValue::as_text)
        .or_else(|| root.get("internalName").and_then(SettingValue::as_text))
        .unwrap_or("未命名预设")
        .to_string();
    let process_version = flat
        .get("ProcessVersion")
        .and_then(SettingValue::as_f64)
        .map(|v| format!("{v}"));
    Ok(DevelopPreset {
        format: PresetFormat::Lrtemplate,
        title,
        process_version,
        settings: flat,
    })
}

fn find_top_level_assign(text: &str, name: &str) -> Result<usize, PresetError> {
    let needle = name.to_string();
    let mut from = 0;
    while let Some(pos) = text[from..].find(&needle) {
        let idx = from + pos;
        let after = text[idx + needle.len()..].trim_start();
        if after.starts_with('=') {
            return Ok(idx + needle.len());
        }
        from = idx + needle.len();
    }
    Err(PresetError::BadSyntax)
}

fn table_body(text: &str, assign_end: usize) -> Result<&str, PresetError> {
    // assign_end 指向变量名之后；从它开始找 '=' 与随后的 '{'。
    let eq_rel = text[assign_end..].find('=').ok_or(PresetError::BadSyntax)?;
    let after_eq = assign_end + eq_rel + 1;
    let open_rel = text[after_eq..]
        .char_indices()
        .find(|(_, c)| !c.is_ascii_whitespace())
        .map(|(i, _)| i)
        .ok_or(PresetError::BadSyntax)?;
    let open_pos = after_eq + open_rel;
    if !text[open_pos..].starts_with('{') {
        return Err(PresetError::BadSyntax);
    }
    // 从 '{' 起找匹配的右花括号（忽略字符串里的花括号）。
    let bytes = &text.as_bytes()[open_pos..];
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                depth += 1;
                if depth > PRESET_MAX_DEPTH {
                    return Err(PresetError::DepthExceeded);
                }
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(&text[open_pos..=open_pos + i]);
                }
            }
            _ => {}
        }
    }
    Err(PresetError::BadSyntax)
}

fn flatten_numeric(
    map: &BTreeMap<String, SettingValue>,
    out: &mut BTreeMap<String, SettingValue>,
) -> Result<(), PresetError> {
    for (key, value) in map {
        match value {
            SettingValue::Table(inner) => flatten_numeric(inner, out)?,
            other => {
                if out.len() >= PRESET_MAX_FIELDS {
                    return Err(PresetError::TooManyFields);
                }
                out.insert(key.clone(), other.clone());
            }
        }
    }
    Ok(())
}

struct LuaScanner<'a> {
    src: &'a str,
    pos: usize,
    fields: usize,
}

impl<'a> LuaScanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            fields: 0,
        }
    }

    fn skip_ws_comments(&mut self) {
        loop {
            let rest = &self.src[self.pos..];
            let trimmed = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            self.pos = self.src.len() - trimmed.len();
            if self.src[self.pos..].starts_with("--") {
                // Lua 行注释：跳到行尾。块注释 `--[[ ]]` 直接拒绝（避免注释夹带表达式）。
                if self.src[self.pos..].starts_with("--[[") {
                    return;
                }
                if let Some(eol) = self.src[self.pos..].find('\n') {
                    self.pos += eol + 1;
                    continue;
                }
                self.pos = self.src.len();
            }
            break;
        }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn bump_field(&mut self) -> Result<(), PresetError> {
        self.fields += 1;
        if self.fields > PRESET_MAX_FIELDS {
            Err(PresetError::TooManyFields)
        } else {
            Ok(())
        }
    }

    fn parse_table(&mut self, depth: usize) -> Result<SettingValue, PresetError> {
        if depth > PRESET_MAX_DEPTH {
            return Err(PresetError::DepthExceeded);
        }
        self.skip_ws_comments();
        if !self.src[self.pos..].starts_with('{') {
            return Err(PresetError::BadSyntax);
        }
        if self.src[self.pos..].starts_with("--[[") {
            return Err(PresetError::BadSyntax);
        }
        self.pos += 1;
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws_comments();
            if self.at_end() {
                return Err(PresetError::BadSyntax);
            }
            if self.src[self.pos..].starts_with('}') {
                self.pos += 1;
                return Ok(SettingValue::Table(map));
            }
            // 字段 key：标识符或字符串字面量。
            let key = self.parse_key()?;
            self.skip_ws_comments();
            if !self.src[self.pos..].starts_with('=') {
                return Err(PresetError::BadSyntax);
            }
            self.pos += 1;
            self.skip_ws_comments();
            self.bump_field()?;
            let value = self.parse_value(depth + 1)?;
            map.insert(key, value);
            self.skip_ws_comments();
            if self.src[self.pos..].starts_with(',') || self.src[self.pos..].starts_with(';') {
                self.pos += 1;
            }
        }
    }

    fn parse_key(&mut self) -> Result<String, PresetError> {
        if self.src[self.pos..].starts_with('"') {
            return self.parse_string();
        }
        let rest = &self.src[self.pos..];
        let len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if len == 0 {
            return Err(PresetError::BadSyntax);
        }
        let key = rest[..len].to_string();
        self.pos += len;
        Ok(key)
    }

    fn parse_string(&mut self) -> Result<String, PresetError> {
        if !self.src[self.pos..].starts_with('"') {
            return Err(PresetError::BadSyntax);
        }
        self.pos += 1;
        let mut out = String::new();
        let mut escaped = false;
        while self.pos < self.src.len() {
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .ok_or(PresetError::BadSyntax)?;
            self.pos += ch.len_utf8();
            if escaped {
                out.push(match ch {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    other => other,
                });
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                if out.len() > PRESET_MAX_STRING_BYTES {
                    return Err(PresetError::StringTooLong);
                }
                return Ok(out);
            } else {
                out.push(ch);
                if out.len() > PRESET_MAX_STRING_BYTES {
                    return Err(PresetError::StringTooLong);
                }
            }
        }
        Err(PresetError::BadSyntax)
    }

    fn parse_value(&mut self, depth: usize) -> Result<SettingValue, PresetError> {
        self.skip_ws_comments();
        let rest = &self.src[self.pos..];
        if rest.starts_with('{') {
            return self.parse_table(depth);
        }
        if rest.starts_with('"') {
            return Ok(SettingValue::Text(self.parse_string()?));
        }
        if rest.starts_with("true") {
            self.pos += 4;
            return Ok(SettingValue::Number(1.0));
        }
        if rest.starts_with("false") {
            self.pos += 5;
            return Ok(SettingValue::Number(0.0));
        }
        // 数值字面量：仅允许数字、+、-、.、e/E；其它（函数、表达式）一律拒绝。
        let len = rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'))
            .count();
        if len == 0 || len > PRESET_MAX_NUMBER_CHARS {
            return Err(PresetError::BadSyntax);
        }
        let token = &rest[..len];
        let value = token.parse::<f64>().map_err(|_| PresetError::BadSyntax)?;
        if !value.is_finite() {
            return Err(PresetError::BadSyntax);
        }
        self.pos += len;
        Ok(SettingValue::Number(value))
    }
}

// ---------------- .xmp：RDF/Camera Raw 显影预设 ----------------

/// Camera Raw 设置命名空间 URI。
pub const CRS_NAMESPACE: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";

/// 识别为显影预设所需的正向标识属性（同一描述内）。
const XMP_PRESET_TYPE: &str = "PresetType";
const XMP_PRESET_UUID: &str = "UUID";
/// 经样本证实的逐片绑定标记：出现即整份拒绝（单张照片的 XMP 附属文件）。
const PER_PHOTO_MARKERS: [&str; 4] = [
    "RawFileName",
    "DerivedFrom",
    "DocumentID",
    "OriginalDocumentID",
];

/// 属性名去命名空间前缀（crs:/xmp:），用于身份与逐片标记匹配。
fn local_name(k: &str) -> &str {
    k.rsplit(':').next().unwrap_or(k)
}

/// 解析 XMP 显影预设。
///
/// 首版准入：RDF 描述中同一节点同时带 `PresetType="Normal"` 与合法 `UUID`，并绑定
/// Camera Raw 命名空间；出现逐片绑定标记按文件拒绝。XML 的 DTD/外部实体一律拒绝。
/// 只抽取 `crs:` 前缀（绑定到 CRS 命名空间）的显影属性。
///
/// # Errors
///
/// 见 [`PresetError`]。
pub fn parse_xmp(bytes: &[u8]) -> Result<DevelopPreset, PresetError> {
    check_size(bytes)?;
    let text = std::str::from_utf8(bytes).map_err(|_| PresetError::BadSyntax)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let upper = text.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE")
        || upper.contains("<!ENTITY")
        || upper.contains("SYSTEM")
        || upper.contains("PUBLIC")
    {
        return Err(PresetError::DtdForbidden);
    }
    // 逐行长度上限，防止超长属性行绕过文件上限做二次放大。
    for line in text.lines() {
        if line.len() > PRESET_MAX_STRING_BYTES * 4 {
            return Err(PresetError::LineTooLong);
        }
    }
    // 找 rdf:Description 标签区（含自闭合），只在其中抽属性，不解析其它节点。
    let desc = find_rdf_description(text)?;
    // 正向标识：同一描述内 PresetType=Normal 且 UUID 非空。
    let attrs = parse_xml_attributes(desc)?;
    // 身份属性可能带命名空间前缀（crs:/xmp:），按去前缀后的属性名匹配。
    let preset_type = attrs
        .iter()
        .find(|(k, _)| local_name(k) == XMP_PRESET_TYPE)
        .map(|(_, v)| v.as_str());
    if preset_type != Some("Normal") {
        return Err(PresetError::MissingIdentity);
    }
    let uuid = attrs
        .iter()
        .find(|(k, _)| local_name(k) == XMP_PRESET_UUID)
        .map_or("", |(_, v)| v.as_str());
    if !valid_uuid(uuid) {
        return Err(PresetError::MissingIdentity);
    }
    // 逐片绑定标记：属性名去前缀后出现即拒绝。
    if attrs
        .keys()
        .any(|k| PER_PHOTO_MARKERS.iter().any(|m| local_name(k) == *m))
    {
        return Err(PresetError::PerPhotoBinding);
    }
    // Camera Raw 命名空间必须在同一文档内绑定；crs 前缀属性才被抽取。
    if !text.contains(CRS_NAMESPACE) {
        return Err(PresetError::MissingIdentity);
    }
    let mut settings = BTreeMap::new();
    for (key, value) in &attrs {
        if let Some(name) = key.strip_prefix("crs:") {
            let parsed = parse_xmp_value(value);
            if settings.len() >= PRESET_MAX_FIELDS {
                return Err(PresetError::TooManyFields);
            }
            settings.insert(name.to_string(), parsed);
        }
    }
    let process_version = settings
        .get("ProcessVersion")
        .and_then(SettingValue::as_f64)
        .map(|v| format!("{v}"));
    Ok(DevelopPreset {
        format: PresetFormat::Xmp,
        title: uuid.to_string(),
        process_version,
        settings,
    })
}

fn find_rdf_description(text: &str) -> Result<&str, PresetError> {
    let lower = text.to_ascii_lowercase();
    let start = lower
        .find("<rdf:description")
        .ok_or(PresetError::MissingIdentity)?;
    let tail = &text[start..];
    let end = tail.find('>').ok_or(PresetError::BadSyntax)?;
    let tag = &tail[..=end];
    // 自闭合 <rdf:Description .../> 才算预设节点；含子元素的描述首版拒绝。
    if !tag.trim_end().ends_with("/>") {
        return Err(PresetError::BadSyntax);
    }
    Ok(tag)
}

/// 解析一个开始标签的属性名/值对。只处理双引号字面量，单引号按坏语法拒绝。
fn parse_xml_attributes(tag: &str) -> Result<BTreeMap<String, String>, PresetError> {
    let mut attrs = BTreeMap::new();
    let bytes = tag.as_bytes();
    // 跳过起始 '<' 与标签名（rdf:Description），从第一个属性开始。
    let mut i = 0;
    if bytes.first() == Some(&b'<') {
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' || bytes[i] == b'>' {
            break;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if start == i {
            return Err(PresetError::BadSyntax);
        }
        let name = &tag[start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            return Err(PresetError::BadSyntax);
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'"' {
            return Err(PresetError::BadSyntax);
        }
        i += 1;
        let vstart = i;
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i >= bytes.len() {
            return Err(PresetError::BadSyntax);
        }
        let value = &tag[vstart..i];
        if value.len() > PRESET_MAX_STRING_BYTES {
            return Err(PresetError::StringTooLong);
        }
        if attrs.len() >= PRESET_MAX_FIELDS {
            return Err(PresetError::TooManyFields);
        }
        attrs.insert(name.to_string(), value.to_string());
        i += 1;
    }
    Ok(attrs)
}

/// 合法 UUID：8-4-4-4-12 十六进制。
fn valid_uuid(uuid: &str) -> bool {
    let groups: Vec<&str> = uuid.split('-').collect();
    if groups.len() != 5
        || [8, 4, 4, 4, 12]
            .iter()
            .zip(groups.iter())
            .any(|(len, g)| g.len() != *len)
    {
        return false;
    }
    groups
        .iter()
        .all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// XMP 属性值：带符号数值（如 `+0.50`、`-25`）转数值；其它留字符串（无法转换项）。
fn parse_xmp_value(value: &str) -> SettingValue {
    let trimmed = value.trim();
    if trimmed.len() > PRESET_MAX_NUMBER_CHARS {
        return SettingValue::Text(trimmed.to_string());
    }
    match trimmed.parse::<f64>() {
        Ok(v) if v.is_finite() => SettingValue::Number(v),
        _ => SettingValue::Text(trimmed.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn lrtemplate_recognizes_develop_settings() {
        let src = br#"
s = {
  id = "abc",
  title = "Warm Look",
  type = "Develop",
  value = {
    settings = {
      ProcessVersion = 11.0,
      Exposure2012 = 0.5,
      Contrast2012 = 25,
      CameraProfile = "Linear",
    },
  },
}
"#;
        let preset = parse_lrtemplate(src).unwrap();
        assert_eq!(preset.format, PresetFormat::Lrtemplate);
        assert_eq!(preset.title, "Warm Look");
        assert_eq!(preset.process_version.as_deref(), Some("11"));
        assert_eq!(
            preset.settings.get("Exposure2012"),
            Some(&SettingValue::Number(0.5))
        );
        assert_eq!(
            preset.settings.get("CameraProfile"),
            Some(&SettingValue::Text("Linear".to_string()))
        );
    }

    #[test]
    fn lrtemplate_rejects_non_develop_and_expressions() {
        let wrong_type =
            br#"s = { type = "CameraRaw", value = { settings = { Exposure2012 = 1 } } }"#;
        assert_eq!(
            parse_lrtemplate(wrong_type),
            Err(PresetError::UnsupportedType)
        );
        let expr = br#"s = { type = "Develop", value = { settings = { Exposure2012 = 1+2 } } }"#;
        assert_eq!(parse_lrtemplate(expr), Err(PresetError::BadSyntax));
        let call = br#"s = { type = "Develop", value = { settings = { x = os.time() } } }"#;
        assert!(parse_lrtemplate(call).is_err());
    }

    #[test]
    fn lrtemplate_enforces_file_and_field_limits() {
        let big = vec![b' '; usize::try_from(PRESET_MAX_FILE_BYTES).unwrap() + 1];
        assert_eq!(parse_lrtemplate(&big), Err(PresetError::TooLarge));
    }

    #[test]
    fn xmp_recognizes_develop_preset_with_uuid() {
        let src = format!(
            r#"<?xpacket begin=""?><x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:crs="{CRS_NAMESPACE}">
<rdf:Description rdf:about="" crs:PresetType="Normal" crs:UUID="12345678-1234-1234-1234-123456789012" crs:ProcessVersion="11.0" crs:Exposure2012="+0.50" crs:Contrast2012="+25"/>
</rdf:RDF></x:xmpmeta>"#
        );
        let preset = parse_xmp(src.as_bytes()).unwrap();
        assert_eq!(preset.format, PresetFormat::Xmp);
        assert_eq!(
            preset.settings.get("Exposure2012"),
            Some(&SettingValue::Number(0.5))
        );
        assert_eq!(preset.process_version.as_deref(), Some("11"));
    }

    #[test]
    fn xmp_rejects_per_photo_missing_identity_and_dtd() {
        let per_photo = format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:crs="{CRS_NAMESPACE}"><rdf:Description rdf:about="" crs:PresetType="Normal" crs:UUID="12345678-1234-1234-1234-123456789012" crs:RawFileName="IMG_001.CR3" crs:Exposure2012="+0.5"/></rdf:RDF>"#
        );
        assert_eq!(
            parse_xmp(per_photo.as_bytes()),
            Err(PresetError::PerPhotoBinding)
        );
        let no_uuid = format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:crs="{CRS_NAMESPACE}"><rdf:Description rdf:about="" crs:PresetType="Normal" crs:Exposure2012="+0.5"/></rdf:RDF>"#
        );
        assert_eq!(
            parse_xmp(no_uuid.as_bytes()),
            Err(PresetError::MissingIdentity)
        );
        let dtd = b"<!DOCTYPE foo [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><rdf:RDF/>";
        assert_eq!(parse_xmp(dtd), Err(PresetError::DtdForbidden));
    }

    #[test]
    fn parse_preset_routes_by_extension() {
        assert_eq!(
            parse_preset(b"x", "a.txt"),
            Err(PresetError::UnsupportedType)
        );
    }
}
