//! 本机 SQLite 存档（任务 1.3）。
//!
//! 为什么是 SQLite 而不是"一个原子写的 JSON 文件"：保存要同时锁定**身份、修订与文档**
//! 三件事——同图重开时判断"这份编辑属于哪份原片字节"、迟到写入时判断"这个修订还新不新"、
//! 强杀时判断"半截事务到底算不算写过"。这三条都是条件写，事务能把它们变成可验证的事实：
//! 要么完整落下，要么一点都没有（设计 §2）。
//!
//! 三条边界：
//! 1. **一个应用数据目录只有一个可写工作区**。用 `flock` 在固定锁文件上取进程级排他锁，
//!    覆盖"开档 → 初始化 → 写入 → 关闭"整个生命周期；不看 PID、不看锁文件是否存在，
//!    强杀由内核释放。第二个进程明确拒绝，不去打开存档，也不改库。
//! 2. **原片只读**。本模块从不读原片字节：绑定用的是会话在打开时已经验证过的
//!    （规范路径，SHA-256）二元组，路径解析与内容核对都在 [`lumicraft_io`] 完成。
//! 3. **不覆盖不猜**。未知 `user_version`、schema 不认识的文档、成像版本对不上的记录，
//!    一律报告并原样保留，绝不"用默认文档替换存档"。
//!
//! 错误文本不带路径、不带文档内容、不带用户数值（与 C03 同一条红线）。

use std::fs::{File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use fs2::FileExt;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use lumicraft_core::{
    C03_KEYS, C06_DOCUMENT_SCHEMA_VERSION, C06Document, DOCUMENT_SCHEMA_VERSION, DocumentError,
    EditDocument, ImageVersions, LEGACY_DOCUMENT_SCHEMA_VERSION, LegacyDocument,
    PREVIOUS_DOCUMENT_SCHEMA_VERSION, ParamValue, PreviousDocument, SourceKind,
};

use crate::patch::{self, AdjustmentPatch};

/// 存档文件名。缓存目录与数据库分开（设计 §2）。
pub const DB_FILE_NAME: &str = "lumicraft.edits.sqlite3";
/// 锁文件名：不删除，进程退出由内核释放。
pub const LOCK_FILE_NAME: &str = "workspace.lock";
/// `user_version`：C04 的 1 → C10 加预设表升到 2 → C26 加方案与修订身份升到 3
/// → C13 加本机 LUT 索引升到 4 → C14 加确认人物覆盖对象升到 5
/// → C15 加确认皮肤覆盖对象升到 6 → C16 加确认形变对象升到 7
/// → C17 加美妆覆盖表升到 8 → C18 加确认主体／天空表升到 9
/// → C27 加项目与成员表升到 10 → V3-02 加历史步骤／位置／保存点表升到 11
/// → V3-05 加配对关系／共享标记／解除记录表升到 12
/// → V3-06 加普通文件标记／撤回与命名组图表升到 13
/// → V3-23 加排版作品／模板／历史表升到 14
/// → V3-25 加生成式配置／不可变像素对象与分块表升到 15
/// → V4-02 加恢复身份／队列迁移状态与授权表升到 16
/// → V4-09 给组图加预览模式与成员预览取景中心升到 17。
/// 档库版本与文档版本彼此独立。
pub const ARCHIVE_USER_VERSION: i32 = 18;
/// C04 的库版本，只用于事务性升级判断。
const PRESET_MIGRATION_FROM: i32 = 1;

mod project;
pub(crate) use project::PROJECT_SCHEMA_SQL;
pub use project::{
    NewProjectMember, ProjectListEntry, ProjectMemberRecord, ProjectRecord, ProjectState,
    Relocation,
};

mod variants;
pub use variants::{
    DEFAULT_VARIANT_NAME, HeaderStatus, VariantEntry, VariantHeaderSnapshot, VariantSave,
};
pub(crate) use variants::{inspect_version, migrate_to_current};

mod lut_index;
pub(crate) mod selective_store;
pub use lut_index::{
    LUT_ASSET_DIR, LUT_INDEX_PAGE_SIZE, LutAsset, LutIssue, LutListEntry, LutQuery,
};

mod style_catalog;
pub(crate) use style_catalog::STYLE_META_SCHEMA_SQL;
pub use style_catalog::{StyleKind, StyleMeta};

mod resource_meta;
pub(crate) use resource_meta::RESOURCE_META_SCHEMA_SQL;
pub use resource_meta::WatermarkResource;

mod person_mask;
pub use person_mask::StoredPersonMask;

mod auto_mask;
pub(crate) use auto_mask::AUTO_SCHEMA_SQL;
pub use auto_mask::StoredAutoMask;

mod range_object;
pub(crate) use range_object::RANGE_SCHEMA_SQL;
pub use range_object::StoredRangeObject;

mod lens_depth;
pub(crate) use lens_depth::DEPTH_SCHEMA_SQL;
pub use lens_depth::StoredDepthObject;

mod makeup_mask;
pub use makeup_mask::{MakeupAttachment, StoredMakeupMask};
mod skin_mask;
pub use skin_mask::{SkinAttachment, StoredSkinMask};
mod warp_object;
pub use warp_object::{StoredWarpObject, WarpExpectedRef, assemble_warp_binding};

mod history;
pub(crate) use history::HISTORY_SCHEMA_SQL;
pub use history::{
    HistoryLoad, HistoryPosition, HistorySnapshot, HistoryStepLookup, HistoryStepRecord,
    SavePointRecord,
};

mod pairing;
pub(crate) use pairing::PAIRING_SCHEMA_SQL;
pub use pairing::{NewPairGroup, PairGroupRecord, PairWrite, SharedFlag};

mod curation;
pub(crate) use curation::CURATION_SCHEMA_SQL;
pub use curation::{
    MarkEntity, MarkItem, NewPhotoSetMember, PREVIEW_MODE_PAGES, PREVIEW_MODE_SMALL_ORIGINAL,
    PREVIEW_MODE_SMALL_SQUARE, PhotoMarkRecord, PhotoSetLayout, PhotoSetListEntry,
    PhotoSetMemberRecord, PhotoSetRecord,
};

mod batch_ops;
pub(crate) use batch_ops::{BATCH_OPS_SCHEMA_SQL, QueueState, SyncWrite};
pub use batch_ops::{
    ExportQueueRecord, QueueItem, QueueItemState, SyncRowSaved, SyncUndoActionKind, SyncUndoRecord,
    UndoAction, UndoEntry,
};

mod layout;
pub(crate) use layout::LAYOUT_SCHEMA_SQL;
pub use layout::{
    LayoutAssetEntry, LayoutAssetKind, LayoutAssetRecord, LayoutHistoryPosition,
    LayoutHistorySnapshot, LayoutNavigate, LayoutStepRecord,
};

mod generative;
pub(crate) use generative::GENERATIVE_SCHEMA_SQL;
pub use generative::{
    GENERATIVE_CHUNK_SIZE, GENERATIVE_PIXEL_FORMAT, GenerativeConfigRecord, GenerativeObjectMeta,
    StoredGenerativeObject,
};
pub(crate) mod queue_migration;
pub(crate) use queue_migration::QUEUE_MIGRATION_SCHEMA_SQL;
pub use queue_migration::{
    StoredMigrationBatch, StoredMigrationRow, StoredMigrationState,
    read_state_file as read_migration_state_file,
};
pub(crate) use variants::new_id;

/// 一次保存的绑定：打开时验证过的规范路径 + 内容摘要。
///
/// 路径是**已解析符号链接后的绝对路径**的原生字节，不用有损显示字符串：同一个文件从
/// 从档库文件只读列出最近完整保存；供冷启动（尚未接档）时的恢复列表使用。
/// 只读打开，不建库、不迁移；库不存在返回空列表。
///
/// # Errors
///
/// 库存在但无法查询时返回 [`ArchiveError`]。
pub fn recent_saved_from_db(workspace_dir: &Path) -> Result<Vec<RecentSaved>, ArchiveError> {
    let db = workspace_dir.join(DB_FILE_NAME);
    if !db.exists() {
        return Ok(Vec::new());
    }
    let conn = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| ArchiveError::Unavailable("recent_saved_open"))?;
    let rows: Vec<RecentSavedRow> = conn
        .prepare(
            "SELECT source_path, source_sha256, source_id, variant_id, variant_name, revision_token, revision, updated_at
              FROM photo_edit WHERE revision > 0 AND revision_token != ''
              ORDER BY updated_at DESC, photo_id DESC LIMIT 200",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ))
                })
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .map_err(|_| ArchiveError::Write("recent_saved_read"))?;
    Ok(rows.into_iter().map(recent_saved_row).collect())
}

/// `recent_saved` 冷启动与联机共用的原始行类型。
pub(crate) type RecentSavedRow = (Vec<u8>, String, i64, String, String, String, i64, i64);

pub(crate) fn recent_saved_row(
    (path, sha, source_id, variant_id, variant_name, revision_token, revision, updated_at): RecentSavedRow,
) -> RecentSaved {
    RecentSaved {
        file_name: Path::new(std::ffi::OsStr::from_bytes(&path))
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        source_path: PathBuf::from(std::ffi::OsStr::from_bytes(&path))
            .to_string_lossy()
            .to_string(),
        sha256: sha,
        source_id,
        variant_id,
        variant_name,
        revision_token,
        revision: u64::try_from(revision).unwrap_or(u64::MAX),
        updated_at,
    }
}

/// 最近一次完整保存的展示条目（异常退出恢复列表用）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentSaved {
    pub file_name: String,
    /// 档库记录的规范路径，供「继续」直接打开。
    pub source_path: String,
    pub sha256: String,
    /// 档库内重连不变的来源身份。
    pub source_id: i64,
    pub variant_id: String,
    pub variant_name: String,
    pub revision_token: String,
    pub revision: u64,
    pub updated_at: i64,
}

/// `/Volumes/X` 与 `/private/var/folders/...` 进来应当命中不同记录还是同一记录，必须由
/// 规范路径决定，而不是由字符串拼接决定。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceBinding {
    pub canonical_path: PathBuf,
    /// 64 位十六进制小写。
    pub sha256: String,
}

/// V3-04/2.6（R2）：另建版本时指定的起点已确认文档与版本组（存档形态）。
/// 三者来自同一步/同一副本，必须一起写进创建事务，避免内存与重开不一致。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOrigin {
    /// `EditDocument::to_json()` 的结果。
    pub document: String,
    pub document_schema: i64,
    /// `ImageVersions` 的 JSON。
    pub image_versions: String,
}

impl SourceBinding {
    #[must_use]
    pub fn new(canonical_path: PathBuf, sha256_hex: impl Into<String>) -> Self {
        Self {
            canonical_path,
            sha256: sha256_hex.into(),
        }
    }

    /// 存档里的主键第二列：原生字节，避免把非 UTF-8 文件名压成 `?`。
    fn path_bytes(&self) -> &[u8] {
        self.canonical_path.as_os_str().as_bytes()
    }
}

/// 落进存档的一条记录。
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRecord {
    pub photo_id: i64,
    pub revision: u64,
    /// 当前成功提交修订的不可复用标识。相同数字修订不得冒充同一份确认。
    pub revision_token: String,
    /// 该修订所属方案；空串只表示测试夹具里的旧默认行。
    pub variant_id: String,
    pub variant_name: String,
    pub document_schema: u32,
    pub image_versions: ImageVersions,
    pub document: EditDocument,
}

/// 一条本机预设：稳定 ID、已规范化的名称与冻结的参数补丁。
#[derive(Debug, Clone, PartialEq)]
pub struct PresetRecord {
    pub id: String,
    pub name: String,
    pub patch: AdjustmentPatch,
    /// V4-13：导入报告给出的默认选中项（目标键）；手工保存或旧导入为 `None`，
    /// 沿用「试全部＝整个补丁」的旧语义。
    pub default_keys: Option<Vec<String>>,
}

/// 预设目录的一行。坏记录只标不可用，不吞错、不清库、不封照片存档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetListEntry {
    pub id: String,
    pub name: String,
    pub usable: bool,
    pub reason: Option<&'static str>,
    /// 已规范化补丁的内容指纹：缩略图复用与迟到回包过滤都认它，不认列表下标。
    pub patch_id: String,
    /// 这条预设实际保存的键（有序），用于换项时允许把去掉的键重新选回。
    pub keys: Vec<String>,
    /// 由实际保存的键投影出的 C05 分组标题，坏项为空。
    pub categories: Vec<String>,
}

/// 预设条目的不可用原因（稳定码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetIssue {
    CorruptPatch,
    UnsupportedVersion,
    InvalidPatch,
}

impl PresetIssue {
    #[must_use]
    pub const fn stable_code(self) -> &'static str {
        match self {
            Self::CorruptPatch => "service.preset.corrupt",
            Self::UnsupportedVersion => "service.preset.version",
            Self::InvalidPatch => "service.preset.invalid",
        }
    }
}

/// 打开照片时的查档结果。四种情况必须**可区分**（W04）。
#[allow(
    clippy::large_enum_variant,
    reason = "查档结果每次打开只构造一次，命中的文档本来就是最大负载；装箱只换来一次堆分配"
)]
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    /// 精确命中：路径与内容身份都对上，直接继续编辑该修订。
    Matched(StoredRecord),
    /// 该路径存在记录，但内容摘要不同 ⇒ 原片被替换。不得加载也不得覆盖旧记录。
    SourceChanged { other_revisions: u64 },
    /// 无任何记录：建立可预览的默认基线，不写库。
    Clean,
    /// 记录存在但这份构建无法安全解释（坏 JSON、未知 schema、成像版本不符）。
    ///
    /// 保留记录、禁止自动重存，由调用方提示用户（设计 §2）。
    Incompatible(IncompatibleReason),
}

/// 一次只读事务截取的原始行。只含解释所需的列，不借连接、不持有事务。
///
/// C11 的非当前项在接纳时冻结这些行，释放锁后再探源并按（规范路径，摘要）精确匹配；
/// 后续写入的新值不会进入这张票。
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenRow {
    pub photo_id: i64,
    pub revision: i64,
    pub document_schema: i64,
    pub image_versions: String,
    pub document: String,
    /// 方案与确认修订标识随原始行一起冻结；出票后不追随当前指针。
    pub variant_id: String,
    pub variant_name: String,
    pub revision_token: String,
}

/// 一组路径的同一次只读事务快照。
#[derive(Debug, Clone, Default)]
pub struct FrozenArchive {
    /// `(规范路径原生字节, 摘要, 原始行)`；顺序按查询顺序稳定。
    rows: Vec<(Vec<u8>, String, FrozenRow)>,
    /// `(规范路径原生字节, 摘要, 当前方案 ID)`；同一只读视图截取。
    pointers: Vec<(Vec<u8>, String, String)>,
}

/// FIX05 严格查档的表头：不含正文，只给面板展示与接纳前核对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrictHeader {
    /// 当前指针与唯一方案行吻合，且 token 非空。
    Confirmed {
        variant_id: String,
        variant_name: String,
        revision: u64,
        revision_token: String,
    },
    /// 两张表在该完整绑定下都无记录：正常基线。
    NoRecord,
    /// 明确不可用（稳定码）。不回退最大修订、不按路径通配。
    Unavailable(&'static str),
}

/// FIX05 严格冻结行：在一次只读事务里按完整绑定与确切 token 唯一命中并解释。
#[allow(
    clippy::large_enum_variant,
    reason = "一次接纳只构造一组行，装箱只换来一次堆分配"
)]
#[derive(Debug, Clone, PartialEq)]
pub enum StrictFrozenRow {
    Matched(StoredRecord),
    NoRecord,
    Unavailable(&'static str),
}

/// 严格冻结请求：完整源绑定 + 清单展示过的确切方案与 token。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrictRequest {
    pub binding: SourceBinding,
    pub variant_id: String,
    pub revision_token: String,
    pub kind: SourceKind,
    pub extent: (u32, u32),
}

/// 不可解释的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncompatibleReason {
    /// `document_schema` 不是本版本认识的号。
    DocumentSchema,
    /// 文档 JSON 解析不出来（坏记录）。
    CorruptDocument,
    /// 存档里的成像版本与本构建不符：语义可能已变，不能按默认值重绘。
    ImageVersions,
    /// 记录里的修订号不合法（`CHECK` 之外的脏数据）。
    Revision,
    /// 行 `document_schema` 与 JSON 里的 `schema` 不一致：两边被单独改过。
    SchemaMismatch,
    /// 文档 schema 与成像版本混搭（旧文档配新引擎，或反之）。
    VersionCombination,
    /// C04 旧标签夹带了三个旧 key 之外的参数（含零值的新 key）。
    LegacyKey,
    /// C04 旧标签的普通图带了非零白平衡。
    LegacyWhiteBalance,
    /// 裁剪、渐变或局部曝光越出实际源几何。
    Geometry,
}

impl IncompatibleReason {
    #[must_use]
    pub const fn stable_code(self) -> &'static str {
        match self {
            Self::DocumentSchema => "archive.document_schema",
            Self::CorruptDocument => "archive.document_corrupt",
            Self::ImageVersions => "archive.image_versions",
            Self::Revision => "archive.revision_invalid",
            Self::SchemaMismatch => "archive.schema_mismatch",
            Self::VersionCombination => "archive.version_combination",
            Self::LegacyKey => "archive.legacy_key",
            Self::LegacyWhiteBalance => "archive.legacy_white_balance",
            Self::Geometry => "archive.geometry",
        }
    }
}

/// 存档层错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveError {
    /// 该数据目录已有可写工作区（第二进程／第二窗口）。
    Busy,
    /// 目录创建、打开、权限等 OS 层失败。
    Unavailable(&'static str),
    /// `user_version` 高于本构建认识的值。
    UnknownSchemaVersion(i32),
    /// 初始化／迁移失败。
    Init(&'static str),
    /// SQL 执行失败（不含绑定与内容）。
    Write(&'static str),
    /// 条件更新命中零行：**不算保存成功**（设计 §2）。
    Rejected,
    /// 历史或保存点等记录存在但无法解释（不得当成空表）。
    Corrupt(&'static str),
    /// 该目录的存档已被判定不可解释，禁止再写。
    Sealed,
    /// 预设名称为空、过长或含控制字符。
    PresetName,
    /// 精确同名已存在：不覆盖旧项。
    PresetDuplicate,
    /// 预设行内容损坏或信封版本不认识：按条标不可用。
    PresetCorrupt,
    /// C13 本机 LUT 索引的身份／对象诊断。
    Lut(LutIssue),
}

impl ArchiveError {
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::Busy => "service.archive.busy",
            Self::Unavailable(_) => "service.archive.unavailable",
            Self::UnknownSchemaVersion(_) => "service.archive.unknown_schema",
            Self::Init(_) => "service.archive.init_failed",
            Self::Write(_) => "service.archive.write_failed",
            Self::Rejected => "service.archive.stale_write",
            Self::Corrupt(_) => "service.archive.corrupt",
            Self::Sealed => "service.archive.sealed",
            Self::PresetName => "service.archive.preset_name",
            Self::PresetDuplicate => "service.archive.preset_duplicate",
            Self::PresetCorrupt => "service.archive.preset_corrupt",
            Self::Lut(issue) => issue.stable_code(),
        }
    }
}

impl core::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unavailable(what) | Self::Init(what) | Self::Write(what) => {
                write!(f, "{} ({what})", self.stable_code())
            }
            Self::UnknownSchemaVersion(v) => write!(f, "{} ({v})", self.stable_code()),
            other => f.write_str(other.stable_code()),
        }
    }
}

impl std::error::Error for ArchiveError {}

/// 进程级排他锁。
///
/// 用 `flock(LOCK_EX | LOCK_NB)` 而不是"锁文件存在即占用"或 PID 文件：前者在进程被强杀
/// 后由内核回收，不会留下需要人工清理的僵尸锁；PID 复用则会误放行第二个打开者。
#[derive(Debug)]
pub struct WorkspaceLock {
    file: File,
    path: PathBuf,
}

impl WorkspaceLock {
    /// 取得目录的可写所有权。锁文件保留不删（设计 §2）。
    ///
    /// # Errors
    ///
    /// 目录不可创建或锁已被占用。
    pub fn acquire(data_dir: &Path) -> Result<Self, ArchiveError> {
        std::fs::create_dir_all(data_dir)
            .map_err(|_| ArchiveError::Unavailable("create_data_dir"))?;
        let path = data_dir.join(LOCK_FILE_NAME);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|_| ArchiveError::Unavailable("open_lock_file"))?;
        // 非阻塞独占：拿不到就立刻拒绝，不去打开数据库，也不排队等前一个退出。
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Self { file, path }),
            Err(_) => Err(ArchiveError::Busy),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkspaceLock {
    fn drop(&mut self) {
        // 显式解锁再关闭：正常退出时让同进程的后续重建立刻可见；
        // 强杀路径根本不会走到这里，由内核随 fd 回收释放。
        let _ = self.file.unlock();
    }
}

/// 事务内的确定性屏障（只为 W03 的"已写未提交"窗口服务）。
///
/// 不用 sleep 碰运气：子进程在事务里写完数据后落 `written` 文件，父进程确认它存在再
/// `kill -9`，于是"崩溃点"是**观察到的事实**而不是时序巧合。
#[derive(Debug, Clone)]
pub struct TxBarrier {
    written: PathBuf,
    release: PathBuf,
    committed: PathBuf,
}

/// 屏障等待上限：超时说明对端没跑起来，测试应当失败而不是无限挂着。
const BARRIER_TIMEOUT: Duration = Duration::from_secs(10);

impl TxBarrier {
    #[must_use]
    pub fn at(dir: &Path) -> Self {
        Self {
            written: dir.join("tx-written"),
            release: dir.join("tx-release"),
            committed: dir.join("tx-committed"),
        }
    }

    /// 子进程侧：事务内写完后落信号，等外部放行。
    ///
    /// # Errors
    ///
    /// 信号文件写不出去（磁盘满／权限）。
    pub fn wait_inside_transaction(&self) -> Result<(), ArchiveError> {
        std::fs::write(&self.written, b"written")
            .map_err(|_| ArchiveError::Unavailable("barrier_signal"))?;
        let deadline = Instant::now() + BARRIER_TIMEOUT;
        while !self.release.exists() {
            if Instant::now() >= deadline {
                return Err(ArchiveError::Unavailable("barrier_timeout"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    /// 子进程侧：提交完成后落信号，供父进程"提交后强杀"分支确认。
    ///
    /// # Errors
    ///
    /// 信号文件写不出去。
    pub fn signal_committed(&self) -> Result<(), ArchiveError> {
        std::fs::write(&self.committed, b"committed")
            .map_err(|_| ArchiveError::Unavailable("barrier_committed"))
    }

    /// 父进程侧：确认事务已进入"已写未提交"窗口。
    #[must_use]
    pub fn is_inside_transaction(&self) -> bool {
        self.written.exists()
    }

    /// 父进程侧：放行提交。
    ///
    /// # Errors
    ///
    /// 无法写放行标记。
    pub fn release(&self) -> Result<(), ArchiveError> {
        std::fs::write(&self.release, b"release")
            .map_err(|_| ArchiveError::Unavailable("barrier_release"))
    }

    #[must_use]
    pub fn is_committed(&self) -> bool {
        self.committed.exists()
    }
}

/// 已打开的存档。一个进程内由可写工作区独占。
pub struct Archive {
    _lock: WorkspaceLock,
    conn: Mutex<Connection>,
    /// 判定为不可解释后封档：只读，不再写，也不覆盖旧记录。
    sealed: Mutex<Option<IncompatibleReason>>,
    barrier: Option<TxBarrier>,
    db_path: PathBuf,
}

impl std::fmt::Debug for Archive {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Archive")
            .field("sealed", &self.sealed)
            .field("barrier", &self.barrier)
            .finish_non_exhaustive()
    }
}

impl Archive {
    /// V4-03：当前绑定与方案的已提交版本头（修订号与更新时间）。
    /// 只读取真已落盘的记录；保存队列的在途与失败不会改变它。
    ///
    /// # Errors
    ///
    /// 档库连接或查询不可用时返回 [`ArchiveError`]。
    pub fn last_saved_header(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
    ) -> Result<Option<(u64, i64)>, ArchiveError> {
        let conn = self.connection()?;
        let bytes = binding.canonical_path.as_os_str().as_bytes();
        let read = |conn: &Connection, variant: &str| -> Result<Option<(i64, i64)>, ArchiveError> {
            conn.query_row(
                "SELECT revision, updated_at FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
                params![bytes, &binding.sha256, variant],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("last_saved_header_read"))
        };
        let found = read(&conn, variant_id)?;
        if found.is_some() || variant_id.is_empty() {
            return Ok(found.and_then(|(revision, updated_at)| {
                Some((u64::try_from(revision).ok()?, updated_at))
            }));
        }
        // 默认方案首次保存使用空键，之后才回填正式 ID：
        // 仅当该绑定没有非空方案记录时回退空键，避免把别的方案尾时间认作当前方案。
        let named: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id != ''",
                params![bytes, &binding.sha256],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("last_saved_header_count"))?;
        let found = if named == 0 { read(&conn, "")? } else { None };
        Ok(found
            .and_then(|(revision, updated_at)| Some((u64::try_from(revision).ok()?, updated_at))))
    }

    /// 打开（必要时初始化）存档。锁在开库**之前**取，取不到就完全不碰数据库（W03）。
    ///
    /// # Errors
    ///
    /// 见 [`ArchiveError`]。
    pub fn open(data_dir: &Path) -> Result<Self, ArchiveError> {
        Self::with_barrier(data_dir, None)
    }

    /// 带注入屏障的打开：仅测试与诊断使用。
    ///
    /// # Errors
    ///
    /// 见 [`ArchiveError`]。
    pub fn with_barrier(data_dir: &Path, barrier: Option<TxBarrier>) -> Result<Self, ArchiveError> {
        let lock = WorkspaceLock::acquire(data_dir)?;
        Self::open_with_lock(lock, data_dir, barrier)
    }

    /// V4-02：用调用方已取得的工作区独占锁打开存档。启动裁决、升级与接库共享同一把锁，
    /// 锁随档库句柄保留到关闭为止；调用方不得在其他地方重复取证同一目录的锁。
    ///
    /// # Errors
    ///
    /// 见 [`ArchiveError`]。
    pub fn open_with_lock(
        lock: WorkspaceLock,
        data_dir: &Path,
        barrier: Option<TxBarrier>,
    ) -> Result<Self, ArchiveError> {
        let db_path = data_dir.join(DB_FILE_NAME);
        // 先只读识别原版本：不能先设 WAL、先跑旧升级或先写任何持久状态，
        // 否则"备份的是原始旧库"就不成立（D2 / C26-01）。
        let (version, fresh) = variants::inspect_version(&db_path)?;
        let mut conn =
            Connection::open(&db_path).map_err(|_| ArchiveError::Unavailable("open_database"))?;
        if fresh {
            variants::init_schema(&conn)?;
        } else if version == ARCHIVE_USER_VERSION {
            // 已是本版本：C21 深度对象表与 C27 项目表以幂等方式补齐（部分 v9 库没有），
            // 不重写方案行、不动 user_version、不改任何其他对象。
            conn.execute_batch(DEPTH_SCHEMA_SQL)
                .map_err(|_| ArchiveError::Init("ensure_depth_object"))?;
            conn.execute_batch(PROJECT_SCHEMA_SQL)
                .map_err(|_| ArchiveError::Init("ensure_project"))?;
            conn.execute_batch(PAIRING_SCHEMA_SQL)
                .map_err(|_| ArchiveError::Init("ensure_pairing"))?;
            selective_store::ensure_schema(&conn)?;
        } else {
            // 备份成功后才进入写事务；备份前不改日志模式。
            variants::migrate_to_current(&mut conn, data_dir, version)?;
        }
        // V3-09：风格目录元数据表幂等补齐；新库与升级库都走到这里。
        conn.execute_batch(style_catalog::STYLE_META_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_style_meta"))?;
        // V4-21：资源隐藏状态与具名水印表幂等补齐；新库与升级库都走到这里。
        conn.execute_batch(resource_meta::RESOURCE_META_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_resource_meta"))?;
        // V3-10：同步撤销与导出队列表幂等补齐；已是当前版本、跳过迁移的库也走到这里。
        conn.execute_batch(BATCH_OPS_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_batch_ops"))?;
        // V3-11：固定范围对象表幂等补齐；新库与升级库都走到这里。
        conn.execute_batch(RANGE_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_range_object"))?;
        // V3-23：排版作品／模板／历史表幂等补齐；新库与升级库都走到这里。
        conn.execute_batch(LAYOUT_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_layout"))?;
        // V3-25：生成式配置与不可变像素对象表幂等补齐。
        conn.execute_batch(GENERATIVE_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_generative"))?;
        // V4-02：队列迁移状态／授权表幂等补齐；旧结构已由上方迁移链建表。
        conn.execute_batch(QUEUE_MIGRATION_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("ensure_queue_migration"))?;
        selective_store::ensure_schema(&conn)?;
        // V4-02：V3-27 已恢复库首次升级后核对并导入迁移旁文件（开放派工前完成）。
        queue_migration::settle_sidecar_import(&conn, data_dir)?;
        // FULL：提交返回即落盘，"提交后强杀必须恢复完整 B" 靠这一条而不是运气。
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|_| ArchiveError::Init("journal_mode"))?;
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(|_| ArchiveError::Init("synchronous"))?;
        Ok(Self {
            _lock: lock,
            conn: Mutex::new(conn),
            sealed: Mutex::new(None),
            barrier,
            db_path,
        })
    }

    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// C29：用同一个已开连接做 `VACUUM INTO`，取得事务一致的独立快照（含已提交 WAL），
    /// 不复制活主文件、不分别打包 WAL/SHM、不提交草稿。目标必须尚不存在。
    ///
    /// # Errors
    ///
    /// 目标已存在或 `VACUUM INTO` 执行失败。
    pub fn consistent_snapshot_into(&self, path: &Path) -> Result<(), ArchiveError> {
        if path.exists() {
            return Err(ArchiveError::Unavailable("snapshot_target_exists"));
        }
        let conn = self.connection()?;
        let quoted = path.to_string_lossy().replace('\'', "''");
        conn.execute_batch(&format!("VACUUM INTO '{quoted}'"))
            .map_err(|_| ArchiveError::Write("consistent_snapshot"))
    }

    /// 激活查档：坏记录会封住本会话的后续写入（C04 既有语义）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn lookup(
        &self,
        binding: &SourceBinding,
        kind: SourceKind,
        extent: (u32, u32),
    ) -> Result<Lookup, ArchiveError> {
        self.lookup_policy(binding, kind, extent, true)
    }

    /// C10 批量同步的只读查档：坏记录只报本项，**不触发全库封档**。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn lookup_isolated(
        &self,
        binding: &SourceBinding,
        kind: SourceKind,
        extent: (u32, u32),
    ) -> Result<Lookup, ArchiveError> {
        self.lookup_policy(binding, kind, extent, false)
    }

    /// 查档：先精确匹配路径＋摘要，再判该路径是否有其它摘要的记录。
    ///
    /// 顺序固定：行/schema/修订与完整版本组 → typed JSON → 按**存档版本**校验
    /// 未归一化文档（全局 key/类型/范围、实际源与几何）→ 返回记录。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    fn lookup_policy(
        &self,
        binding: &SourceBinding,
        kind: SourceKind,
        extent: (u32, u32),
        seal_on_failure: bool,
    ) -> Result<Lookup, ArchiveError> {
        self.lookup_variant(binding, None, kind, extent, !seal_on_failure)
    }

    /// C11 的隔离读视图：在**一次只读事务**里截取若干规范路径的原始行，复制后立即释放
    /// 连接锁；调用方探源后再按（规范路径，摘要）精确匹配，后续写入不会进入这批票。
    ///
    /// 返回的行只用于生成导出快照，不会激活照片、不写存档、也不封档。
    ///
    /// # Errors
    ///
    /// SQL 执行失败（连接锁不可用／表不可读）。
    pub fn frozen_rows(&self, paths: &[PathBuf]) -> Result<FrozenArchive, ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("frozen_begin"))?;
        let mut rows = Vec::new();
        let mut pointers = Vec::new();
        for path in paths {
            let bytes = path.as_os_str().as_bytes().to_vec();
            let mut statement = tx
                .prepare(
                    "SELECT photo_id, revision, document_schema, image_versions, document,
                            source_sha256, variant_id, variant_name, revision_token
                       FROM photo_edit WHERE source_path = ?1 ORDER BY revision DESC",
                )
                .map_err(|_| ArchiveError::Write("frozen_prepare"))?;
            let found = statement
                .query_map(params![bytes.as_slice()], |row| {
                    Ok((
                        FrozenRow {
                            photo_id: row.get(0)?,
                            revision: row.get(1)?,
                            document_schema: row.get(2)?,
                            image_versions: row.get(3)?,
                            document: row.get(4)?,
                            variant_id: row.get(6)?,
                            variant_name: row.get(7)?,
                            revision_token: row.get(8)?,
                        },
                        row.get::<_, String>(5)?,
                    ))
                })
                .map_err(|_| ArchiveError::Write("frozen_query"))?;
            for entry in found {
                let (row, sha) = entry.map_err(|_| ArchiveError::Write("frozen_row"))?;
                rows.push((bytes.clone(), sha, row));
            }
            drop(statement);
            let pointer: Option<(String, String)> = tx
                .query_row(
                    "SELECT source_sha256, current_variant_id FROM photo_source
                      WHERE source_path = ?1",
                    params![bytes.as_slice()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("frozen_pointer"))?;
            if let Some((sha, variant_id)) = pointer {
                pointers.push((bytes.clone(), sha, variant_id));
            }
        }
        // 只读事务：commit 与 rollback 都不写数据，这里显式结束读视图。
        tx.commit().map_err(|_| ArchiveError::Write("frozen_end"))?;
        Ok(FrozenArchive { rows, pointers })
    }

    /// 从冻结视图查一条精确绑定。语义与 [`Self::lookup_isolated`] 一致，只是输入是
    /// 事务开始时截下的原始行；坏档只报本项，不封库也不回退到基线。
    ///
    /// # Panics
    ///
    /// 精确匹配非空后取最大修订行不会失败。
    #[must_use]
    pub fn lookup_frozen(
        view: &FrozenArchive,
        binding: &SourceBinding,
        kind: SourceKind,
        extent: (u32, u32),
    ) -> Lookup {
        Self::lookup_frozen_variant(view, binding, None, kind, extent)
    }

    /// 冻结快照里按**指定方案**取一条；`None` 时按快照中的当前方案指针。
    ///
    /// # Panics
    ///
    /// 非空匹配列表取最大修订不会失败。
    #[must_use]
    pub fn lookup_frozen_variant(
        view: &FrozenArchive,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        kind: SourceKind,
        extent: (u32, u32),
    ) -> Lookup {
        let path = binding.path_bytes();
        let wanted = variant_id.map_or_else(
            || {
                view.pointers
                    .iter()
                    .find(|(stored, sha, _)| stored.as_slice() == path && sha == &binding.sha256)
                    .map(|(_, _, id)| id.as_str())
            },
            Some,
        );
        let matches: Vec<_> = view
            .rows
            .iter()
            .filter(|(stored, sha, row)| {
                stored.as_slice() == path
                    && sha == &binding.sha256
                    && wanted.is_none_or(|id| row.variant_id == id)
            })
            .collect();
        if matches.is_empty() {
            let others = view
                .rows
                .iter()
                .filter(|(stored, _, _)| stored.as_slice() == path)
                .count();
            return if others > 0 {
                Lookup::SourceChanged {
                    other_revisions: u64::try_from(others).unwrap_or(u64::MAX),
                }
            } else {
                Lookup::Clean
            };
        }
        let (_, _, frozen) = matches
            .into_iter()
            .max_by_key(|(_, _, row)| row.revision)
            .expect("非空");
        let reject = |reason| Lookup::Incompatible(reason);
        interpret_record_variant(
            frozen.photo_id,
            frozen.revision,
            frozen.document_schema,
            &frozen.image_versions,
            &frozen.document,
            &frozen.variant_id,
            &frozen.variant_name,
            &frozen.revision_token,
            kind,
            extent,
            &reject,
        )
    }

    /// FIX05 D1 · 一次只读事务里取一组完整绑定的展示表头。
    ///
    /// 只查 `photo_source` 指针与匹配行的身份列，不读正文、不封档、不做缺指针回退。
    /// 两张表在该路径下都无记录才是 `NoRecord`；其余含糊状态一律 `Unavailable`。
    ///
    /// # Errors
    ///
    /// SQL 执行失败（连接锁不可用／表不可读）。
    pub fn strict_headers(
        &self,
        bindings: &[SourceBinding],
    ) -> Result<Vec<StrictHeader>, ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("strict_header_begin"))?;
        let mut out = Vec::with_capacity(bindings.len());
        for binding in bindings {
            let path = binding.path_bytes();
            let pointer: Option<(String, String)> = tx
                .query_row(
                    "SELECT source_sha256, current_variant_id FROM photo_source WHERE source_path = ?1",
                    params![path],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("strict_header_pointer"))?;
            let Some((sha, variant_id)) = pointer else {
                let any: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                        params![path],
                        |row| row.get(0),
                    )
                    .map_err(|_| ArchiveError::Write("strict_header_probe"))?;
                out.push(if any == 0 {
                    StrictHeader::NoRecord
                } else {
                    StrictHeader::Unavailable("archive.pointer_missing")
                });
                continue;
            };
            if sha != binding.sha256 {
                out.push(StrictHeader::Unavailable("source.changed"));
                continue;
            }
            if variant_id.is_empty() {
                out.push(StrictHeader::Unavailable("archive.variant_missing"));
                continue;
            }
            let mut statement = tx
                .prepare(
                    "SELECT revision, variant_id, variant_name, revision_token
                       FROM photo_edit
                      WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
                )
                .map_err(|_| ArchiveError::Write("strict_header_prepare"))?;
            let found = statement
                .query_map(params![path, &binding.sha256, &variant_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(|_| ArchiveError::Write("strict_header_query"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ArchiveError::Write("strict_header_row"))?;
            drop(statement);
            let [row] = found.as_slice() else {
                out.push(StrictHeader::Unavailable(if found.is_empty() {
                    "archive.row_missing"
                } else {
                    "archive.ambiguous"
                }));
                continue;
            };
            let (Ok(revision), false) = (u64::try_from(row.0), row.3.is_empty()) else {
                out.push(StrictHeader::Unavailable("archive.token_missing"));
                continue;
            };
            out.push(StrictHeader::Confirmed {
                variant_id: row.1.clone(),
                variant_name: row.2.clone(),
                revision,
                revision_token: row.3.clone(),
            });
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("strict_header_end"))?;
        Ok(out)
    }

    /// FIX05 D3 · 提交事务的严格冻结行。
    ///
    /// 按「规范路径＋内容摘要＋当前指针方案＋确切 token」唯一命中，先取元数据与正文长度
    /// 累计上限，再在同一只读视图里复制正文并解释。任一步含糊都不回退到别的摘要、别的
    /// 方案或最大修订。
    ///
    /// # Errors
    ///
    /// SQL 执行失败（连接锁不可用／表不可读）。
    #[allow(
        clippy::too_many_lines,
        reason = "同一只读事务内完成严格投影、预算与解释"
    )]
    pub fn strict_frozen_rows(
        &self,
        requests: &[StrictRequest],
        max_document_bytes: usize,
    ) -> Result<Vec<StrictFrozenRow>, ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("strict_frozen_begin"))?;
        let mut out = Vec::with_capacity(requests.len());
        let mut budget = 0usize;
        for req in requests {
            let path = req.binding.path_bytes();
            let pointer: Option<(String, String)> = tx
                .query_row(
                    "SELECT source_sha256, current_variant_id FROM photo_source WHERE source_path = ?1",
                    params![path],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("strict_frozen_pointer"))?;
            let Some((sha, current_variant)) = pointer else {
                let any: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                        params![path],
                        |row| row.get(0),
                    )
                    .map_err(|_| ArchiveError::Write("strict_frozen_probe"))?;
                out.push(if any == 0 {
                    StrictFrozenRow::NoRecord
                } else {
                    StrictFrozenRow::Unavailable("archive.pointer_missing")
                });
                continue;
            };
            if sha != req.binding.sha256 {
                out.push(StrictFrozenRow::Unavailable("source.changed"));
                continue;
            }
            if current_variant != req.variant_id || req.revision_token.is_empty() {
                out.push(StrictFrozenRow::Unavailable("variant.stale"));
                continue;
            }
            let mut statement = tx
                .prepare(
                    "SELECT photo_id, revision, document_schema, image_versions, variant_id,
                            variant_name, revision_token, length(document)
                       FROM photo_edit
                      WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3
                        AND revision_token = ?4",
                )
                .map_err(|_| ArchiveError::Write("strict_frozen_prepare"))?;
            let mut found = statement
                .query_map(
                    params![
                        path,
                        &req.binding.sha256,
                        &req.variant_id,
                        &req.revision_token
                    ],
                    |row| {
                        Ok((
                            FrozenRow {
                                photo_id: row.get(0)?,
                                revision: row.get(1)?,
                                document_schema: row.get(2)?,
                                image_versions: row.get(3)?,
                                document: String::new(),
                                variant_id: row.get(4)?,
                                variant_name: row.get(5)?,
                                revision_token: row.get(6)?,
                            },
                            usize::try_from(row.get::<_, i64>(7)?.max(0)).unwrap_or(usize::MAX),
                        ))
                    },
                )
                .map_err(|_| ArchiveError::Write("strict_frozen_query"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ArchiveError::Write("strict_frozen_row"))?;
            drop(statement);
            if found.len() != 1 {
                out.push(StrictFrozenRow::Unavailable(if found.is_empty() {
                    "archive.row_missing"
                } else {
                    "archive.ambiguous"
                }));
                continue;
            }
            let (mut row, len) = found.remove(0);
            let next = budget.saturating_add(len);
            if next > max_document_bytes {
                out.push(StrictFrozenRow::Unavailable("archive.budget"));
                continue;
            }
            budget = next;
            let document: String = tx
                .query_row(
                    "SELECT document FROM photo_edit WHERE photo_id = ?1",
                    params![row.photo_id],
                    |get| get.get(0),
                )
                .map_err(|_| ArchiveError::Write("strict_frozen_document"))?;
            row.document = document;
            let reject = |reason: IncompatibleReason| Lookup::Incompatible(reason);
            let lookup = interpret_record_variant(
                row.photo_id,
                row.revision,
                row.document_schema,
                &row.image_versions,
                &row.document,
                &row.variant_id,
                &row.variant_name,
                &row.revision_token,
                req.kind,
                req.extent,
                &reject,
            );
            out.push(match lookup {
                Lookup::Matched(record) => StrictFrozenRow::Matched(record),
                Lookup::Clean => StrictFrozenRow::NoRecord,
                Lookup::SourceChanged { .. } => StrictFrozenRow::Unavailable("source.changed"),
                Lookup::Incompatible(reason) => StrictFrozenRow::Unavailable(reason.stable_code()),
            });
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("strict_frozen_end"))?;
        Ok(out)
    }

    /// 保存一个修订：**修订严格较新才更新**，命中零行不算成功。
    ///
    /// 整个"读旧值 → 比较 → 写"在一个 `BEGIN IMMEDIATE` 事务里完成，因此并发写者
    /// （本进程的重试线程）不可能把旧修订盖到新修订上面。
    ///
    /// # Errors
    ///
    /// 封档、SQL 失败或修订不较新（[`ArchiveError::Rejected`]）。
    pub fn save(
        &self,
        binding: &SourceBinding,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> Result<i64, ArchiveError> {
        self.save_variant(binding, None, revision, document, versions)
            .map(|saved| saved.photo_id)
    }

    /// C10 非活动目标落档：事务内核对读合并时的**精确旧修订**，
    /// 或为 Clean 确认该路径仍无任何记录，然后提交一版新修订。
    ///
    /// 冲突只报 [`ArchiveError::Rejected`]，绝不重读后静默覆盖。
    ///
    /// # Errors
    ///
    /// 封档、SQL 失败、版本混搭或条件命中零行。
    pub fn save_exact(
        &self,
        binding: &SourceBinding,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> Result<i64, ArchiveError> {
        self.save_exact_variant(binding, None, expected, revision, document, versions)
            .map(|saved| saved.photo_id)
    }

    /// 已保存修订号；无记录时 `None`。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn stored_revision(&self, binding: &SourceBinding) -> Result<Option<u64>, ArchiveError> {
        let conn = self.connection()?;
        let value: Option<i64> = conn
            .query_row(
                "SELECT revision FROM photo_edit WHERE source_path = ?1 AND source_sha256 = ?2",
                params![binding.path_bytes(), binding.sha256],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("revision_probe"))?;
        Ok(value.and_then(|v| u64::try_from(v).ok()))
    }

    /// 按冻结方案与修订 token 精确查接纳时的修订号，不读当前档库最新修订。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn revision_for_token(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        token: &str,
    ) -> Result<Option<u64>, ArchiveError> {
        if token.is_empty() {
            return Ok(None);
        }
        let conn = self.connection()?;
        let value: Option<i64> = conn
            .query_row(
                "SELECT revision FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2
                    AND COALESCE(variant_id, '') = ?3 AND revision_token = ?4",
                params![
                    binding.path_bytes(),
                    binding.sha256,
                    variant_id.unwrap_or(""),
                    token
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("revision_token_probe"))?;
        Ok(value.and_then(|v| u64::try_from(v).ok()))
    }

    /// 该路径下的记录条数（用于"同路径被替换"取证）。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn records_at_path(&self, path: &Path) -> Result<u64, ArchiveError> {
        let conn = self.connection()?;
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                params![path.as_os_str().as_bytes()],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("count_at_path"))?;
        Ok(u64::try_from(count).unwrap_or(u64::MAX))
    }

    /// 记录总条数：验证"坏记录不被覆盖""无档打开不写库"。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn record_count(&self) -> Result<u64, ArchiveError> {
        let conn = self.connection()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM photo_edit", [], |row| row.get(0))
            .map_err(|_| ArchiveError::Write("count"))?;
        Ok(u64::try_from(count).unwrap_or(u64::MAX))
    }

    /// V3-09：按规范补丁指纹找已有预设（判重忽略来源路径、显示名与文件排版）。
    /// 坏行跳过，不因一条坏记录阻断整批导入。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn find_preset_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<PresetRecord>, ArchiveError> {
        let entries = self.list_presets()?;
        for entry in entries {
            if !entry.usable || entry.patch_id != fingerprint {
                continue;
            }
            let preset_id: i64 = entry.id.parse().map_err(|_| ArchiveError::PresetCorrupt)?;
            let conn = self.connection()?;
            let row = conn
                .query_row(
                    "SELECT name, patch FROM preset WHERE preset_id = ?1",
                    [preset_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("preset_fingerprint_probe"))?;
            if let Some((name, patch_text)) = row {
                let patch =
                    patch::from_json(&patch_text).map_err(|_| ArchiveError::PresetCorrupt)?;
                let default_keys = preset_default_keys(&conn, &entry.id)?;
                return Ok(Some(PresetRecord {
                    id: entry.id,
                    name,
                    patch,
                    default_keys,
                }));
            }
        }
        Ok(None)
    }

    /// V3-09：为导入生成不与现有名冲突的显示名；同名异内容加 ` (2)`、` (3)` 序号。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn unique_preset_name(&self, base: &str) -> Result<String, ArchiveError> {
        let base = normalize_preset_name(base).ok_or(ArchiveError::PresetName)?;
        let conn = self.connection()?;
        let exists = |name: &str| -> Result<bool, ArchiveError> {
            conn.query_row("SELECT 1 FROM preset WHERE name = ?1", [name], |_| Ok(()))
                .optional()
                .map(|v| v.is_some())
                .map_err(|_| ArchiveError::Write("preset_name_probe"))
        };
        if !exists(base)? {
            return Ok(base.to_string());
        }
        // 序号后缀占用长度，截短基名保证总长不超 64。
        for seq in 2..=9999u32 {
            let suffix = format!(" ({seq})");
            let keep = 64usize.saturating_sub(suffix.chars().count());
            let stem: String = base.chars().take(keep).collect();
            let candidate = format!("{stem}{suffix}");
            if !exists(&candidate)? {
                return Ok(candidate);
            }
        }
        Err(ArchiveError::PresetName)
    }

    /// 新增一条本机预设。名称去首尾空白后 1–64 字符、无控制字符，精确同名拒绝。
    ///
    /// 成功以 `BEGIN IMMEDIATE` 事务提交为准；不写照片表、不产生照片修订。
    ///
    /// # Errors
    ///
    /// 名称非法、重名、补丁非法或 SQL 失败。
    pub fn create_preset(
        &self,
        name: &str,
        patch: &AdjustmentPatch,
    ) -> Result<PresetRecord, ArchiveError> {
        let name = normalize_preset_name(name).ok_or(ArchiveError::PresetName)?;
        patch::validate(patch).map_err(|_| ArchiveError::PresetCorrupt)?;
        let text = patch::to_json(patch).map_err(|_| ArchiveError::PresetCorrupt)?;
        let now = now_seconds();
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("preset_begin"))?;
        let duplicate: Option<i64> = tx
            .query_row(
                "SELECT preset_id FROM preset WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("preset_name_probe"))?;
        if duplicate.is_some() {
            return Err(ArchiveError::PresetDuplicate);
        }
        tx.execute(
            "INSERT INTO preset (name, patch_format, patch, created_at)
                  VALUES (?1, ?2, ?3, ?4)",
            params![name, patch.format_version, text, now],
        )
        .map_err(|_| ArchiveError::Write("preset_insert"))?;
        let id = tx.last_insert_rowid();
        tx.commit()
            .map_err(|_| ArchiveError::Write("preset_commit"))?;
        Ok(PresetRecord {
            id: id.to_string(),
            name: name.to_string(),
            patch: patch.clone(),
            default_keys: None,
        })
    }

    /// V4-13：在同一次事务里写入预设与导入元数据（来源与逐项报告），保证条目可见时
    /// 报告已完整；任一步失败整笔回滚，不留下只有条目的半成品。
    ///
    /// # Errors
    ///
    /// 名称非法、重名、补丁非法或 SQL 失败。
    pub fn create_preset_with_meta(
        &self,
        name: &str,
        patch: &AdjustmentPatch,
        source_note: &str,
        import_report: &str,
    ) -> Result<PresetRecord, ArchiveError> {
        let name = normalize_preset_name(name).ok_or(ArchiveError::PresetName)?;
        patch::validate(patch).map_err(|_| ArchiveError::PresetCorrupt)?;
        let text = patch::to_json(patch).map_err(|_| ArchiveError::PresetCorrupt)?;
        let now = now_seconds();
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("preset_begin"))?;
        let duplicate: Option<i64> = tx
            .query_row(
                "SELECT preset_id FROM preset WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("preset_name_probe"))?;
        if duplicate.is_some() {
            return Err(ArchiveError::PresetDuplicate);
        }
        tx.execute(
            "INSERT INTO preset (name, patch_format, patch, created_at)
                  VALUES (?1, ?2, ?3, ?4)",
            params![name, patch.format_version, text, now],
        )
        .map_err(|_| ArchiveError::Write("preset_insert"))?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO style_meta (kind, resource_id, favorite, display_name, source_note, import_report, created_at)
             VALUES (?1, ?2, 0, '', ?3, ?4, ?5)
             ON CONFLICT(kind, resource_id) DO UPDATE SET
               source_note = excluded.source_note,
               import_report = excluded.import_report",
            params![
                StyleKind::Preset.as_str(),
                id.to_string(),
                source_note,
                import_report,
                now,
            ],
        )
        .map_err(|_| ArchiveError::Write("style_meta_put"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("preset_commit"))?;
        Ok(PresetRecord {
            id: id.to_string(),
            name: name.to_string(),
            patch: patch.clone(),
            default_keys: Some(report_default_keys(import_report)),
        })
    }

    /// V4-13：按「全部可用转换值指纹 + 默认选择键集合」找已有预设，供导入判重。
    /// 可用值或默认选择不同的预设不被视为重复，可各自试用。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn find_preset_by_dedupe(
        &self,
        fingerprint: &str,
        defaults: &[String],
    ) -> Result<Option<PresetRecord>, ArchiveError> {
        let entries = self.list_presets()?;
        for entry in entries {
            if !entry.usable || entry.patch_id != fingerprint {
                continue;
            }
            let meta = self.style_meta(StyleKind::Preset, &entry.id)?;
            let stored = report_default_keys(&meta.import_report);
            if stored == defaults {
                return Ok(Some(self.load_preset(&entry.id)?));
            }
        }
        Ok(None)
    }

    /// 按创建顺序读预设目录。坏行按条标不可用，不影响照片存档或其它预设。
    ///
    /// # Errors
    ///
    /// SQL 失败（坏行本身不算错误，只进入 `reason`）。
    pub fn list_presets(&self) -> Result<Vec<PresetListEntry>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT preset_id, name, patch_format, patch FROM preset ORDER BY preset_id ASC",
            )
            .map_err(|_| ArchiveError::Write("preset_list"))?;
        let rows: Vec<(i64, String, i64, String)> = statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .map_err(|_| ArchiveError::Write("preset_list_rows"))?
            .filter_map(Result::ok)
            .collect();
        drop(statement);
        Ok(rows
            .into_iter()
            .map(|(id, name, format, text)| {
                let structural = serde_json::from_str::<AdjustmentPatch>(&text);
                let parsed = if structural.is_err() || !patch::is_supported_preset_version(format) {
                    Err(patch::PatchError::UnsupportedVersion(
                        u32::try_from(format).unwrap_or(u32::MAX),
                    ))
                } else {
                    patch::from_json(&text)
                };
                let issue = if structural.is_err() {
                    Some(PresetIssue::CorruptPatch)
                } else {
                    match &parsed {
                        Ok(_) => None,
                        Err(patch::PatchError::UnsupportedVersion(_)) => {
                            Some(PresetIssue::UnsupportedVersion)
                        }
                        Err(_) => Some(PresetIssue::InvalidPatch),
                    }
                };
                let (patch_id, keys, categories) = match parsed {
                    Ok(patch) => {
                        let mut keys: Vec<String> = patch.entries.keys().cloned().collect();
                        // C20-R11：胶片项进目录键表，仅含胶片的预设也能「试全部／换项」。
                        if patch.film.is_some() {
                            keys.extend(
                                lumicraft_core::FILM_SELECT_KEYS
                                    .iter()
                                    .map(|key| (*key).to_string()),
                            );
                        }
                        // V3-09：光色按项键进目录表，仅含光色项的预设也能试全部／换项。
                        if let Some(light) = patch.light_color.as_ref() {
                            keys.extend(light.selected_keys().into_iter().map(str::to_string));
                        }
                        (
                            crate::preset::patch_fingerprint(&patch),
                            keys,
                            crate::preset::groups_for_patch(&patch),
                        )
                    }
                    Err(_) => (String::new(), Vec::new(), Vec::new()),
                };
                PresetListEntry {
                    id: id.to_string(),
                    name,
                    usable: issue.is_none(),
                    reason: issue.map(PresetIssue::stable_code),
                    patch_id,
                    keys,
                    categories,
                }
            })
            .collect())
    }

    /// 读取一条可用预设。坏行按条拒绝，不封档。
    ///
    /// # Errors
    ///
    /// 预设不存在、坏行或 SQL 失败。
    pub fn load_preset(&self, id: &str) -> Result<PresetRecord, ArchiveError> {
        let preset_id: i64 = id.parse().map_err(|_| ArchiveError::PresetCorrupt)?;
        let conn = self.connection()?;
        let row: Option<(String, i64, String)> = conn
            .query_row(
                "SELECT name, patch_format, patch FROM preset WHERE preset_id = ?1",
                [preset_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("preset_load"))?;
        let Some((name, format, text)) = row else {
            return Err(ArchiveError::PresetCorrupt);
        };
        // 目录与单条读取统一按允许保存的分支及版本校验（设计 §6）。
        if !patch::is_supported_preset_version(format) {
            return Err(ArchiveError::PresetCorrupt);
        }
        let patch = patch::from_json(&text).map_err(|_| ArchiveError::PresetCorrupt)?;
        if i64::from(patch.format_version) != format {
            return Err(ArchiveError::PresetCorrupt);
        }
        let default_keys = preset_default_keys(&conn, id)?;
        Ok(PresetRecord {
            id: id.to_string(),
            name,
            patch,
            default_keys,
        })
    }

    /// 删除一条预设（永久回收：仅在引用核对通过且已登记退休后调用）。
    ///
    /// # Errors
    ///
    /// 身份不合法或 SQL 失败。
    pub fn delete_preset(&self, id: &str) -> Result<bool, ArchiveError> {
        let preset_id: i64 = id.parse().map_err(|_| ArchiveError::PresetCorrupt)?;
        let conn = self.connection()?;
        let changed = conn
            .execute(
                "DELETE FROM preset WHERE preset_id = ?1",
                params![preset_id],
            )
            .map_err(|_| ArchiveError::Write("preset_delete"))?;
        Ok(changed > 0)
    }

    /// 预设条数：验证"坏行不清库""重名不覆盖"。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn preset_count(&self) -> Result<u64, ArchiveError> {
        let conn = self.connection()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM preset", [], |row| row.get(0))
            .map_err(|_| ArchiveError::Write("preset_count"))?;
        Ok(u64::try_from(count).unwrap_or(u64::MAX))
    }

    /// 强制让下一次写失败（注入点）：验证状态不误报与可重试。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn inject_write_failure(&self, fail: bool) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        if fail {
            // 把存档目录改成只读做不到（锁文件在同目录），改用事务内的约束触发：
            // 建一个临时阻止提交的 AFTER UPDATE 触发器。
            conn.execute_batch(
                "CREATE TRIGGER IF NOT EXISTS fault_block_update
                    BEFORE UPDATE ON photo_edit
                 BEGIN SELECT RAISE(ABORT, 'injected'); END;",
            )
            .map_err(|_| ArchiveError::Init("inject_trigger"))?;
        } else {
            conn.execute("DROP TRIGGER IF EXISTS fault_block_update", [])
                .map_err(|_| ArchiveError::Init("clear_trigger"))?;
        }
        Ok(())
    }

    #[must_use]
    pub fn is_sealed(&self) -> bool {
        self.sealed.lock().is_ok_and(|s| s.is_some())
    }

    #[must_use]
    pub fn sealed_reason(&self) -> Option<IncompatibleReason> {
        self.sealed.lock().ok().and_then(|s| *s)
    }

    /// 排空并关闭：调用方确保保存队列已停。
    ///
    /// # Errors
    ///
    /// 连接锁中毒。
    pub fn close(self) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|_| ArchiveError::Write("checkpoint"))?;
        drop(conn);
        Ok(())
    }

    /// C29 · 在同一 `WorkspaceLock` guard 连续覆盖下，checkpoint 并显式关闭 SQLite 连接，
    /// 然后把档库目录交给闭包做文件切换。闭包执行期间工作区锁仍由本 `Archive` 持有；
    /// 返回后 `self` 析构才释放锁。调用方须确保无其他 `Arc<Archive>` 持有者、保存队列已停。
    ///
    /// # Errors
    ///
    /// checkpoint 失败、连接锁中毒或闭包失败。
    pub fn switch_locked<T>(
        self,
        switch: impl FnOnce(&Path) -> Result<T, ArchiveError>,
    ) -> Result<T, ArchiveError> {
        let db_path = self.db_path.clone();
        let conn = self
            .conn
            .into_inner()
            .map_err(|_| ArchiveError::Unavailable("connection_lock"))?;
        let busy: (i32, i32, i32) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|_| ArchiveError::Write("checkpoint"))?;
        if busy.0 != 0 {
            return Err(ArchiveError::Write("checkpoint_busy"));
        }
        conn.close()
            .map_err(|_| ArchiveError::Write("connection_close"))?;
        // self（含 _lock guard）在返回时析构，锁直到切换闭包完成后才释放。
        switch(&db_path)
    }

    fn seal(&self, reason: IncompatibleReason) -> Lookup {
        if let Ok(mut sealed) = self.sealed.lock() {
            *sealed = Some(reason);
        }
        Lookup::Incompatible(reason)
    }

    pub(crate) fn connection(&self) -> Result<std::sync::MutexGuard<'_, Connection>, ArchiveError> {
        self.conn
            .lock()
            .map_err(|_| ArchiveError::Unavailable("connection_lock"))
    }

    /// 仅供同 crate 测试夹具写入最小对象行；生产路径不暴露。
    #[cfg(test)]
    pub(crate) fn test_connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.connection().unwrap()
    }
}

/// V4-02：在私有候选副本上把受支持的旧整库版本升级到当前结构（不触碰活动库）。
/// 原先受支持的旧整库副本（v15）仍可只读预检，并在已验证的私有候选中升级；其他版本拒绝。
///
/// # Errors
///
/// 版本不受支持、结构迁移或 checkpoint 失败。
pub fn upgrade_restore_candidate(db: &Path) -> Result<(), ArchiveError> {
    let (version, fresh) = variants::inspect_version(db)?;
    if fresh || version <= 0 {
        return Err(ArchiveError::Unavailable("candidate_version"));
    }
    if version > ARCHIVE_USER_VERSION {
        return Err(ArchiveError::UnknownSchemaVersion(version));
    }
    if version == ARCHIVE_USER_VERSION {
        return Ok(());
    }
    if !(15..=17).contains(&version) {
        return Err(ArchiveError::Unavailable("candidate_version"));
    }
    let staging = db
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let mut conn = Connection::open(db).map_err(|_| ArchiveError::Unavailable("candidate_open"))?;
    variants::migrate_to_current(&mut conn, &staging, version)?;
    let busy: (i32, i32, i32) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|_| ArchiveError::Write("candidate_checkpoint"))?;
    if busy.0 != 0 {
        return Err(ArchiveError::Write("candidate_checkpoint_busy"));
    }
    conn.close()
        .map_err(|_| ArchiveError::Write("candidate_close"))?;
    Ok(())
}

/// 把一条存档原始行解释成查档结论。激活查档与 C11 冻结视图共用这一条迁读路径，
/// 不允许"两条路各自校验"造成语义分叉。`reject` 决定坏档是封库还是只报本项。
#[allow(clippy::too_many_arguments, reason = "解释一条存档行所需的全部输入")]
pub(crate) fn interpret_record(
    photo_id: i64,
    revision: i64,
    schema: i64,
    versions_text: &str,
    document_text: &str,
    kind: SourceKind,
    extent: (u32, u32),
    reject: &dyn Fn(IncompatibleReason) -> Lookup,
) -> Lookup {
    interpret_record_variant(
        photo_id,
        revision,
        schema,
        versions_text,
        document_text,
        "",
        "",
        "",
        kind,
        extent,
        reject,
    )
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "解释一条存档行所需的全部输入与逐 schema 分支"
)]
pub(crate) fn interpret_record_variant(
    photo_id: i64,
    revision: i64,
    schema: i64,
    versions_text: &str,
    document_text: &str,
    variant_id: &str,
    variant_name: &str,
    revision_token: &str,
    kind: SourceKind,
    extent: (u32, u32),
    reject: &dyn Fn(IncompatibleReason) -> Lookup,
) -> Lookup {
    let Ok(row_schema) = u32::try_from(schema) else {
        return reject(IncompatibleReason::DocumentSchema);
    };
    if revision <= 0 {
        return reject(IncompatibleReason::Revision);
    }
    let Ok(stored_versions) = serde_json::from_str::<ImageVersions>(versions_text) else {
        return reject(IncompatibleReason::CorruptDocument);
    };
    if !stored_versions.is_supported_group()
        || stored_versions.raw_mapping.is_some() != matches!(kind, SourceKind::Raw)
    {
        return reject(IncompatibleReason::ImageVersions);
    }
    // 顺序固定：先核对行 `document_schema` 与 JSON `schema` 一致，再按组合校验。
    let Some(json_schema) = declared_schema(document_text) else {
        return reject(IncompatibleReason::CorruptDocument);
    };
    if json_schema != row_schema {
        return reject(IncompatibleReason::SchemaMismatch);
    }
    if !matches!(
        row_schema,
        LEGACY_DOCUMENT_SCHEMA_VERSION
            | C06_DOCUMENT_SCHEMA_VERSION
            | PREVIOUS_DOCUMENT_SCHEMA_VERSION
            | DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::LUT_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::PERSON_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::SKIN_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::WARP_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::MAKEUP_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::AUTO_MASK_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::COMPOSITION_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::FILM_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::LENS_DOCUMENT_SCHEMA_VERSION
            // V4-12：RAW 显影段文档（schema v14）也要能随档重开，不能只写不读。
            | lumicraft_core::RAW_DEVELOP_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::FRAME_EXTRAS_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::MANUAL_MASK_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::SAMPLED_REPAIR_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::AUTO_SELECT_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::PORTRAIT_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::FEATURES_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::REFINE_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::HDR_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::LAYER_COMPOSITION_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::GENERATIVE_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::SMOOTH_CURVE_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::LUT_STACK_DOCUMENT_SCHEMA_VERSION
            | lumicraft_core::CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION
            // V4-15：修正解释的景深与动态模糊段文档（schema v31）也要能随档重开。
            | lumicraft_core::PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION
            // V4-16：局部选择与修复新解释文档（schema v32）也要能随档重开。
            | lumicraft_core::LOCAL_REPAIR_DOCUMENT_SCHEMA_VERSION
    ) {
        return reject(IncompatibleReason::DocumentSchema);
    }
    if !stored_versions.accepts_document_schema(row_schema) {
        return reject(IncompatibleReason::VersionCombination);
    }
    let document = match row_schema {
        LEGACY_DOCUMENT_SCHEMA_VERSION => {
            let legacy = match LegacyDocument::from_json(document_text) {
                Ok(legacy) => legacy,
                Err(error) => return reject(parse_failure(&error)),
            };
            if let Err(reason) = validate_legacy_document(&legacy, &stored_versions, kind, extent) {
                return reject(reason);
            }
            legacy.into_current()
        }
        PREVIOUS_DOCUMENT_SCHEMA_VERSION => {
            let previous = match PreviousDocument::from_json(document_text) {
                Ok(previous) => previous,
                Err(error) => return reject(parse_failure(&error)),
            };
            if let Err(reason) = previous
                .validate(extent, kind)
                .map_err(|e| stored_document_error(&e))
            {
                return reject(reason);
            }
            previous.into_current()
        }
        C06_DOCUMENT_SCHEMA_VERSION => {
            let c06 = match C06Document::from_json(document_text) {
                Ok(c06) => c06,
                Err(error) => return reject(parse_failure(&error)),
            };
            if let Err(reason) = c06
                .validate(extent, kind)
                .map_err(|e| stored_document_error(&e))
            {
                return reject(reason);
            }
            c06.into_current()
        }
        _ => {
            let document = match EditDocument::from_json(document_text) {
                Ok(document) => document,
                Err(error) => return reject(parse_failure(&error)),
            };
            if let Err(reason) = validate_current_document(&document, kind, extent) {
                return reject(reason);
            }
            document
        }
    };
    Lookup::Matched(StoredRecord {
        photo_id,
        revision: u64::try_from(revision).unwrap_or(u64::MAX),
        revision_token: revision_token.to_string(),
        variant_id: variant_id.to_string(),
        variant_name: variant_name.to_string(),
        document_schema: row_schema,
        image_versions: stored_versions,
        document,
    })
}

/// 行里的 `document_schema` 与 JSON 自述的 `schema`：两边都必须是可解释的整数。
fn declared_schema(text: &str) -> Option<u32> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    u32::try_from(value.get("schema")?.as_u64()?).ok()
}

/// 解析失败分类：不认识的 schema 与坏 JSON 是两件事，前者要提示版本、后者提示损坏。
fn parse_failure(error: &DocumentError) -> IncompatibleReason {
    match error {
        DocumentError::UnsupportedSchema(_) => IncompatibleReason::DocumentSchema,
        _ => IncompatibleReason::CorruptDocument,
    }
}

/// 按 v1 的规则校验原文：C04 标签只认三个旧 key，普通图白平衡只能为零；
/// 之后才按当时的几何规则（S 网格）复核裁框与渐变，最后交给 `into_current`。
fn validate_legacy_document(
    document: &LegacyDocument,
    versions: &ImageVersions,
    kind: SourceKind,
    extent: (u32, u32),
) -> Result<(), IncompatibleReason> {
    if versions.is_legacy_engine() {
        for (key, value) in document.global.iter() {
            if !C03_KEYS.contains(&key) {
                // 连零值的新 key 也拒绝：旧构建不可能写出它，不能借版本标签静默带过
                return Err(IncompatibleReason::LegacyKey);
            }
            if kind == SourceKind::Ordinary && key.starts_with("color.") {
                let non_zero = match value {
                    ParamValue::F32(v) => *v != 0.0,
                    _ => true,
                };
                if non_zero {
                    return Err(IncompatibleReason::LegacyWhiteBalance);
                }
            }
        }
    }
    document
        .validate(extent, kind)
        .map_err(|e| stored_document_error(&e))
}

/// 当前文档：白名单、源类型与构图几何都在 `EditDocument::validate` 里一次判完。
fn validate_current_document(
    document: &EditDocument,
    kind: SourceKind,
    extent: (u32, u32),
) -> Result<(), IncompatibleReason> {
    document
        .validate(extent, kind)
        .map_err(|e| stored_document_error(&e))
}

fn stored_document_error(error: &DocumentError) -> IncompatibleReason {
    match error {
        DocumentError::CropEmpty
        | DocumentError::CropOverflow
        | DocumentError::CropOutOfBounds { .. }
        | DocumentError::CropOutsideSource
        | DocumentError::CropRequiredForAngle
        | DocumentError::QuarterTurnsOutOfRange
        | DocumentError::FineAngleOutOfRange
        | DocumentError::GradientNotFinite
        | DocumentError::GradientOutOfBounds
        | DocumentError::GradientTooClose
        | DocumentError::LocalRegionCount
        | DocumentError::LocalRegionId
        | DocumentError::LocalRegionMissing
        | DocumentError::LocalGeometry
        | DocumentError::LocalNotFinite
        | DocumentError::LocalOutOfBounds
        | DocumentError::LocalBrushLimits => IncompatibleReason::Geometry,
        _ => IncompatibleReason::CorruptDocument,
    }
}

const PRESET_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS preset (
         preset_id INTEGER PRIMARY KEY AUTOINCREMENT,
         name TEXT NOT NULL UNIQUE,
         patch_format INTEGER NOT NULL,
         patch TEXT NOT NULL,
         created_at INTEGER NOT NULL
     );";

/// 名称去首尾空白；1–64 个字符，且不含控制字符。
fn normalize_preset_name(name: &str) -> Option<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed)
}

pub(crate) fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// 从冻结的导入报告里取出默认选中的目标键（排序去重）；旧报告无该字段时为空。
fn report_default_keys(import_report: &str) -> Vec<String> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(import_report).unwrap_or_default();
    let mut keys: Vec<String> = rows
        .iter()
        .filter(|row| {
            row.get("selectedByDefault")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        })
        .filter_map(|row| {
            row.get("targetKey")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// 读取一条预设的默认选中键；无报告或旧行返回 `None`（沿用旧全部语义）。
pub(crate) fn preset_default_keys(
    conn: &Connection,
    id: &str,
) -> Result<Option<Vec<String>>, ArchiveError> {
    let report: Option<String> = conn
        .query_row(
            "SELECT import_report FROM style_meta WHERE kind = ?1 AND resource_id = ?2",
            params![StyleKind::Preset.as_str(), id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("style_meta_read"))?;
    Ok(report
        .filter(|text| !text.is_empty())
        .map(|text| report_default_keys(&text)))
}

#[cfg(test)]
mod tests;
