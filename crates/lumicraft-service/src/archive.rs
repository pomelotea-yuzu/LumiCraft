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
/// `user_version`：C04 的 1 → C10 加预设表升到 2；未知版本仍拒绝（D2）。
pub const ARCHIVE_USER_VERSION: i32 = 2;
/// C04 的库版本，只用于事务性升级判断。
const PRESET_MIGRATION_FROM: i32 = 1;

/// 一次保存的绑定：打开时验证过的规范路径 + 内容摘要。
///
/// 路径是**已解析符号链接后的绝对路径**的原生字节，不用有损显示字符串：同一个文件从
/// `/Volumes/X` 与 `/private/var/folders/...` 进来应当命中不同记录还是同一记录，必须由
/// 规范路径决定，而不是由字符串拼接决定。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceBinding {
    pub canonical_path: PathBuf,
    /// 64 位十六进制小写。
    pub sha256: String,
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
}

/// 一组路径的同一次只读事务快照。
#[derive(Debug, Clone, Default)]
pub struct FrozenArchive {
    /// `(规范路径原生字节, 摘要, 原始行)`；顺序按查询顺序稳定。
    rows: Vec<(Vec<u8>, String, FrozenRow)>,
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
    /// 该目录的存档已被判定不可解释，禁止再写。
    Sealed,
    /// 预设名称为空、过长或含控制字符。
    PresetName,
    /// 精确同名已存在：不覆盖旧项。
    PresetDuplicate,
    /// 预设行内容损坏或信封版本不认识：按条标不可用。
    PresetCorrupt,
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
            Self::Sealed => "service.archive.sealed",
            Self::PresetName => "service.archive.preset_name",
            Self::PresetDuplicate => "service.archive.preset_duplicate",
            Self::PresetCorrupt => "service.archive.preset_corrupt",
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
        let db_path = data_dir.join(DB_FILE_NAME);
        let mut conn =
            Connection::open(&db_path).map_err(|_| ArchiveError::Unavailable("open_database"))?;
        // FULL：提交返回即落盘，"提交后强杀必须恢复完整 B" 靠这一条而不是运气。
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|_| ArchiveError::Init("journal_mode"))?;
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(|_| ArchiveError::Init("synchronous"))?;
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|_| ArchiveError::Init("read_user_version"))?;
        match version {
            0 => init_schema(&conn)?,
            PRESET_MIGRATION_FROM => migrate_preset_schema(&mut conn)?,
            ARCHIVE_USER_VERSION => {}
            other => return Err(ArchiveError::UnknownSchemaVersion(other)),
        }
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
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT photo_id, revision, document_schema, image_versions, document
                   FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2",
            )
            .map_err(|_| ArchiveError::Write("prepare_lookup"))?;
        let row = statement
            .query_row(params![binding.path_bytes(), binding.sha256], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .optional()
            .map_err(|_| ArchiveError::Write("lookup_row"))?;
        drop(statement);
        let Some((photo_id, revision, schema, versions_text, document_text)) = row else {
            let others: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                    params![binding.path_bytes()],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("lookup_other"))?;
            return Ok(if others > 0 {
                Lookup::SourceChanged {
                    other_revisions: u64::try_from(others).unwrap_or(u64::MAX),
                }
            } else {
                Lookup::Clean
            });
        };
        let reject = |reason| {
            if seal_on_failure {
                self.seal(reason)
            } else {
                Lookup::Incompatible(reason)
            }
        };
        Ok(interpret_record(
            photo_id,
            revision,
            schema,
            &versions_text,
            &document_text,
            kind,
            extent,
            &reject,
        ))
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
        for path in paths {
            let bytes = path.as_os_str().as_bytes().to_vec();
            let mut statement = tx
                .prepare(
                    "SELECT photo_id, revision, document_schema, image_versions, document, source_sha256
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
                        },
                        row.get::<_, String>(5)?,
                    ))
                })
                .map_err(|_| ArchiveError::Write("frozen_query"))?;
            for entry in found {
                let (row, sha) = entry.map_err(|_| ArchiveError::Write("frozen_row"))?;
                rows.push((bytes.clone(), sha, row));
            }
        }
        // 只读事务：commit 与 rollback 都不写数据，这里显式结束读视图。
        tx.commit().map_err(|_| ArchiveError::Write("frozen_end"))?;
        Ok(FrozenArchive { rows })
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
        let path = binding.path_bytes();
        let matches: Vec<_> = view
            .rows
            .iter()
            .filter(|(stored, sha, _)| stored.as_slice() == path && sha == &binding.sha256)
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
        // 同一（路径，摘要）在表上有唯一索引；取 revision 最大的一条。
        let (_, _, frozen) = matches
            .into_iter()
            .max_by_key(|(_, _, row)| row.revision)
            .expect("非空");
        let reject = |reason| Lookup::Incompatible(reason);
        interpret_record(
            frozen.photo_id,
            frozen.revision,
            frozen.document_schema,
            &frozen.image_versions,
            &frozen.document,
            kind,
            extent,
            &reject,
        )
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
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 {
            // 修订 0 是会话基线：无档打开不写库（设计 §1）。
            return Err(ArchiveError::Rejected);
        }
        if !versions.accepts_document_schema(document.schema) {
            // 读到什么就写什么：文档版本与成像版本混搭是编程错误，不落盘。
            return Err(ArchiveError::Write("document_version"));
        }
        let json = document
            .to_json()
            .map_err(|_| ArchiveError::Write("encode_document"))?;
        let versions_text =
            serde_json::to_string(versions).map_err(|_| ArchiveError::Write("encode_versions"))?;
        let revision_i64 = i64::try_from(revision).map_err(|_| ArchiveError::Write("revision"))?;
        let updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("begin"))?;
        let existing: Option<(i64, i64)> = tx
            .query_row(
                "SELECT photo_id, revision FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2",
                params![binding.path_bytes(), binding.sha256],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("select_revision"))?;
        let photo_id = if let Some((photo_id, stored)) = existing {
            if stored >= revision_i64 {
                // 过期写：事务就地回滚，调用方必须知道"这次没有生效"。
                drop(tx);
                return Err(ArchiveError::Rejected);
            }
            let changed = tx
                .execute(
                    "UPDATE photo_edit
                            SET revision = ?2, document = ?3, document_schema = ?4,
                                image_versions = ?5, updated_at = ?6
                          WHERE photo_id = ?1 AND revision = ?7",
                    params![
                        photo_id,
                        revision_i64,
                        json,
                        DOCUMENT_SCHEMA_VERSION,
                        versions_text,
                        updated_at,
                        stored
                    ],
                )
                .map_err(|e| {
                    eprintln!("lumicraft-archive: update 失败: {e}");
                    ArchiveError::Write("update")
                })?;
            if changed != 1 {
                drop(tx);
                return Err(ArchiveError::Rejected);
            }
            photo_id
        } else {
            tx.execute(
                "INSERT INTO photo_edit (
                        source_path, source_sha256, revision, document_schema,
                        image_versions, document, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    binding.path_bytes(),
                    binding.sha256,
                    revision_i64,
                    DOCUMENT_SCHEMA_VERSION,
                    versions_text,
                    json,
                    updated_at
                ],
            )
            .map_err(|e| {
                eprintln!("lumicraft-archive: insert 失败: {e}");
                ArchiveError::Write("insert")
            })?;
            tx.last_insert_rowid()
        };
        if let Some(barrier) = &self.barrier {
            // 数据已在事务里写完、尚未提交：这正是"崩溃点"要卡的位置。
            if let Err(e) = barrier.wait_inside_transaction() {
                drop(tx);
                return Err(e);
            }
        }
        let committed = tx.commit().map_err(|e| {
            eprintln!("lumicraft-archive: commit 失败: {e}");
            ArchiveError::Write("commit")
        });
        committed?;
        if let Some(barrier) = &self.barrier {
            barrier.signal_committed()?;
        }
        drop(guard);
        Ok(photo_id)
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
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("sync_document_version"));
        }
        let json = document
            .to_json()
            .map_err(|_| ArchiveError::Write("sync_encode_document"))?;
        let versions_text = serde_json::to_string(versions)
            .map_err(|_| ArchiveError::Write("sync_encode_versions"))?;
        let revision_i64 =
            i64::try_from(revision).map_err(|_| ArchiveError::Write("sync_revision"))?;
        let now = now_seconds();
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("sync_begin"))?;
        let photo_id = if let Some(old) = expected {
            let old_i64 =
                i64::try_from(old).map_err(|_| ArchiveError::Write("sync_old_revision"))?;
            let changed = tx
                .execute(
                    "UPDATE photo_edit
                            SET revision = ?2, document = ?3, document_schema = ?4,
                                image_versions = ?5, updated_at = ?6
                          WHERE source_path = ?1 AND source_sha256 = ?7 AND revision = ?8",
                    params![
                        binding.path_bytes(),
                        revision_i64,
                        json,
                        DOCUMENT_SCHEMA_VERSION,
                        versions_text,
                        now,
                        binding.sha256,
                        old_i64,
                    ],
                )
                .map_err(|_| ArchiveError::Write("sync_update"))?;
            if changed != 1 {
                drop(tx);
                return Err(ArchiveError::Rejected);
            }
            let id: Option<i64> = tx
                .query_row(
                    "SELECT photo_id FROM photo_edit
                          WHERE source_path = ?1 AND source_sha256 = ?2 AND revision = ?3",
                    params![binding.path_bytes(), binding.sha256, revision_i64],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("sync_updated_id"))?;
            id.ok_or(ArchiveError::Rejected)?
        } else {
            let others: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1",
                    params![binding.path_bytes()],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("sync_clean_probe"))?;
            if others != 0 {
                drop(tx);
                return Err(ArchiveError::Rejected);
            }
            tx.execute(
                "INSERT INTO photo_edit (
                            source_path, source_sha256, revision, document_schema,
                            image_versions, document, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    binding.path_bytes(),
                    binding.sha256,
                    revision_i64,
                    DOCUMENT_SCHEMA_VERSION,
                    versions_text,
                    json,
                    now,
                ],
            )
            .map_err(|_| ArchiveError::Write("sync_insert"))?;
            tx.last_insert_rowid()
        };
        if let Some(barrier) = &self.barrier {
            barrier
                .wait_inside_transaction()
                .map_err(|_| ArchiveError::Write("sync_barrier"))?;
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("sync_commit"))?;
        if let Some(barrier) = &self.barrier {
            barrier.signal_committed()?;
        }
        drop(guard);
        Ok(photo_id)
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
        })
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
                let parsed =
                    if structural.is_err() || i64::from(patch::PATCH_FORMAT_VERSION) != format {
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
                    Ok(patch) => (
                        crate::preset::patch_fingerprint(&patch),
                        patch.entries.keys().cloned().collect(),
                        crate::preset::groups_for_patch(&patch),
                    ),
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
        if i64::from(patch::PATCH_FORMAT_VERSION) != format {
            return Err(ArchiveError::PresetCorrupt);
        }
        let patch = patch::from_json(&text).map_err(|_| ArchiveError::PresetCorrupt)?;
        Ok(PresetRecord {
            id: id.to_string(),
            name,
            patch,
        })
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

    fn seal(&self, reason: IncompatibleReason) -> Lookup {
        if let Ok(mut sealed) = self.sealed.lock() {
            *sealed = Some(reason);
        }
        Lookup::Incompatible(reason)
    }

    fn connection(&self) -> Result<std::sync::MutexGuard<'_, Connection>, ArchiveError> {
        self.conn
            .lock()
            .map_err(|_| ArchiveError::Unavailable("connection_lock"))
    }
}

/// 把一条存档原始行解释成查档结论。激活查档与 C11 冻结视图共用这一条迁读路径，
/// 不允许"两条路各自校验"造成语义分叉。`reject` 决定坏档是封库还是只报本项。
#[allow(clippy::too_many_arguments, reason = "解释一条存档行所需的全部输入")]
fn interpret_record(
    photo_id: i64,
    revision: i64,
    schema: i64,
    versions_text: &str,
    document_text: &str,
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

fn init_schema(conn: &Connection) -> Result<(), ArchiveError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS photo_edit (
             photo_id INTEGER PRIMARY KEY,
             source_path BLOB NOT NULL,
             source_sha256 TEXT NOT NULL COLLATE NOCASE,
             revision INTEGER NOT NULL CHECK (revision > 0),
             document_schema INTEGER NOT NULL,
             image_versions TEXT NOT NULL,
             document TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE UNIQUE INDEX IF NOT EXISTS photo_edit_source
             ON photo_edit (source_path, source_sha256);",
    )
    .map_err(|_| ArchiveError::Init("create_table"))?;
    conn.execute_batch(PRESET_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_preset_table"))?;
    conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("user_version"))
}

/// C04 的 v1 库升到 v2：只加预设表并推进版本号，`photo_edit` 行原样保留。
/// 加表与改版本在同一 `BEGIN IMMEDIATE` 内，中途失败不留下半迁移库。
fn migrate_preset_schema(conn: &mut Connection) -> Result<(), ArchiveError> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("preset_migrate_begin"))?;
    tx.execute_batch(PRESET_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("preset_migrate_table"))?;
    tx.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("preset_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("preset_migrate_commit"))
}

/// 名称去首尾空白；1–64 个字符，且不含控制字符。
fn normalize_preset_name(name: &str) -> Option<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed)
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{
        ARCHIVE_USER_VERSION, Archive, ArchiveError, DB_FILE_NAME, IncompatibleReason,
        LOCK_FILE_NAME, LegacyDocument, Lookup, SourceBinding, TxBarrier,
    };
    use lumicraft_core::{
        CropRect, DOCUMENT_SCHEMA_VERSION, Domain, EditDocument, Framing, GradientEnd,
        ImageVersions, LEGACY_DOCUMENT_SCHEMA_VERSION, ParamKey, ParamValue, SourceKind,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir(tag: &str) -> std::path::PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!(
            "lumicraft-archive-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn versions() -> ImageVersions {
        ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: Some("1".into()),
            codec_policy: "2".into(),
        }
    }

    fn legacy_document() -> LegacyDocument {
        LegacyDocument {
            schema: LEGACY_DOCUMENT_SCHEMA_VERSION,
            global: lumicraft_core::ParamSet::new(),
            crop: None,
            gradient: None,
        }
    }

    /// 直接写一行"旧构建当年的写法"：`save` 只接受当前组合，旧档只能按原始行构造。
    fn insert_row(
        archive: &Archive,
        bind: &SourceBinding,
        revision: i64,
        schema: u32,
        versions: &ImageVersions,
        document: &str,
    ) {
        let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
        conn.execute(
            "INSERT INTO photo_edit (source_path, source_sha256, revision, document_schema,
                                     image_versions, document, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
            rusqlite::params![
                bind.path_bytes(),
                bind.sha256,
                revision,
                i64::from(schema),
                serde_json::to_string(versions).unwrap(),
                document
            ],
        )
        .unwrap();
    }

    fn insert_legacy(
        archive: &Archive,
        bind: &SourceBinding,
        revision: i64,
        document: &LegacyDocument,
        versions: &ImageVersions,
    ) {
        insert_row(
            archive,
            bind,
            revision,
            LEGACY_DOCUMENT_SCHEMA_VERSION,
            versions,
            &document.to_json().unwrap(),
        );
    }

    fn row_document(data_dir: &std::path::Path, sha: &str) -> String {
        let conn = rusqlite::Connection::open(data_dir.join(DB_FILE_NAME)).unwrap();
        conn.query_row(
            "SELECT document FROM photo_edit WHERE source_sha256 = ?1",
            [sha],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn binding(path: &str, sha: &str) -> SourceBinding {
        SourceBinding::new(std::path::PathBuf::from(path), sha.to_string())
    }

    fn document(ev: f32, crop: Option<CropRect>) -> EditDocument {
        let mut doc = EditDocument::baseline();
        doc.global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(ev),
                SourceKind::Raw,
            )
            .unwrap();
        doc.crop = crop;
        doc
    }

    #[test]
    fn open_creates_schema_v1_and_is_idempotent() {
        let d = dir("init");
        {
            let a = Archive::open(&d).unwrap();
            assert_eq!(a.db_path().file_name().unwrap(), DB_FILE_NAME);
            assert_eq!(a.record_count().unwrap(), 0);
            let conn = rusqlite::Connection::open(a.db_path()).unwrap();
            let v: i32 = conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert_eq!(v, ARCHIVE_USER_VERSION);
        }
        // 二次打开（同进程重开）不重复建表、不丢数据
        let b = document(
            1.5,
            Some(CropRect {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            }),
        );
        let bind = binding("/tmp/one.NEF", &"a".repeat(64));
        {
            let a = Archive::open(&d).unwrap();
            a.save(&bind, 3, &b, &versions()).unwrap();
        }
        let a = Archive::open(&d).unwrap();
        let Lookup::Matched(record) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap()
        else {
            panic!("重开必须命中同一条记录")
        };
        assert_eq!(record.revision, 3);
        assert_eq!(record.document, b);
        assert_eq!(record.document_schema, DOCUMENT_SCHEMA_VERSION);
        assert!(d.join(LOCK_FILE_NAME).exists(), "锁文件不得被删除");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn identity_matching_distinguishes_clean_replaced_and_matched() {
        let d = dir("identity");
        let a = Archive::open(&d).unwrap();
        let original = binding("/tmp/two.NEF", &"b".repeat(64));
        assert_eq!(
            a.lookup(&original, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::Clean
        );
        a.save(&original, 1, &document(2.0, None), &versions())
            .unwrap();
        assert!(matches!(
            a.lookup(&original, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::Matched(_)
        ));
        // 同路径换了内容：必须报"原片已变化"，且拿不到旧文档
        let replaced = binding("/tmp/two.NEF", &"c".repeat(64));
        assert_eq!(
            a.lookup(&replaced, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::SourceChanged { other_revisions: 1 }
        );
        assert_eq!(a.stored_revision(&replaced).unwrap(), None);
        // 旧记录仍在，条数没变（W04）
        assert_eq!(a.record_count().unwrap(), 1);
        // 同尺寸同时间戳不管用：判定只看摘要
        let same_size = binding("/tmp/two.NEF", &"d".repeat(64));
        assert!(matches!(
            a.lookup(&same_size, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::SourceChanged { .. }
        ));
        // 原字节回到原位置：重新精确命中
        assert!(matches!(
            a.lookup(&original, SourceKind::Raw, (1000, 1000)).unwrap(),
            Lookup::Matched(_)
        ));
        std::fs::remove_dir_all(&d).ok();
    }

    fn test_patch() -> crate::patch::AdjustmentPatch {
        crate::patch::AdjustmentPatch {
            format_version: crate::patch::PATCH_FORMAT_VERSION,
            entries: [(
                "tone.contrast".to_string(),
                crate::patch::PatchValue::Set(ParamValue::F32(0.4)),
            )]
            .into(),
        }
    }

    #[test]
    fn preset_migration_keeps_photo_rows_and_is_idempotent() {
        let d = dir("preset-migrate");
        let bind = binding("/tmp/lumicraft-preset-migrate.raw", "aabbccdd");
        {
            let a = Archive::open(&d).unwrap();
            a.save(&bind, 3, &document(0.7, None), &versions()).unwrap();
            assert_eq!(a.record_count().unwrap(), 1);
        }
        // 退回 C04 的 v1 形态：删预设表、把版本号调回去。
        {
            let conn = rusqlite::Connection::open(d.join(DB_FILE_NAME)).unwrap();
            conn.execute_batch("DROP TABLE preset;").unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        {
            let a = Archive::open(&d).unwrap();
            assert_eq!(a.record_count().unwrap(), 1);
            assert!(matches!(
                a.lookup(&bind, SourceKind::Raw, (100, 100)),
                Ok(Lookup::Matched(_))
            ));
            let created = a.create_preset("  晴天  ", &test_patch()).unwrap();
            assert_eq!(created.name, "晴天");
            assert_eq!(a.preset_count().unwrap(), 1);
        }
        // 二次打开不重复迁移，记录与预设都在。
        let a = Archive::open(&d).unwrap();
        assert_eq!(a.record_count().unwrap(), 1);
        assert_eq!(a.preset_count().unwrap(), 1);
        let entries = a.list_presets().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].usable);
    }

    #[test]
    fn preset_directory_isolates_bad_rows_and_refuses_duplicate_names() {
        let d = dir("preset-bad");
        let a = Archive::open(&d).unwrap();
        let patch = test_patch();
        let good = a.create_preset("晴天", &patch).unwrap();
        assert_eq!(
            a.create_preset(" 晴天 ", &patch).unwrap_err(),
            ArchiveError::PresetDuplicate
        );
        assert!(matches!(
            a.create_preset("   ", &patch),
            Err(ArchiveError::PresetName)
        ));
        assert!(matches!(
            a.create_preset("bad\nname", &patch),
            Err(ArchiveError::PresetName)
        ));
        // 坏行与未知版本直接落在表里，模拟外部改库／旧构建残留。
        {
            let conn = a.connection().unwrap();
            for (name, format, text) in [
                (
                    "坏JSON",
                    i64::from(crate::patch::PATCH_FORMAT_VERSION),
                    "{not-json",
                ),
                ("未来版本", 99, r#"{"format_version":99,"entries":{}}"#),
            ] {
                conn.execute(
                    "INSERT INTO preset (name, patch_format, patch, created_at)
                     VALUES (?1, ?2, ?3, 0)",
                    rusqlite::params![name, format, text],
                )
                .unwrap();
            }
        }
        let entries = a.list_presets().unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].id, good.id);
        assert!(entries[0].usable);
        assert!(!entries[1].usable);
        assert_eq!(entries[1].reason, Some("service.preset.corrupt"));
        assert!(!entries[2].usable);
        assert_eq!(entries[2].reason, Some("service.preset.version"));
        assert_eq!(a.load_preset(&good.id).unwrap().patch, patch);
        assert_eq!(
            a.load_preset(&entries[1].id).unwrap_err(),
            ArchiveError::PresetCorrupt
        );
        assert_eq!(
            a.load_preset("not-a-number").unwrap_err(),
            ArchiveError::PresetCorrupt
        );
        // 坏预设不封照片存档，也不影响正常项。
        assert!(!a.is_sealed());
        assert_eq!(a.record_count().unwrap(), 0);
        assert_eq!(a.preset_count().unwrap(), 3);
    }

    #[test]
    fn stale_and_zero_revisions_are_never_reported_as_saved() {
        let d = dir("stale");
        let a = Archive::open(&d).unwrap();
        let bind = binding("/tmp/three.NEF", &"e".repeat(64));
        // 基线修订 0 不写库
        assert_eq!(
            a.save(&bind, 0, &EditDocument::baseline(), &versions()),
            Err(ArchiveError::Rejected)
        );
        assert_eq!(a.record_count().unwrap(), 0);
        a.save(&bind, 5, &document(1.0, None), &versions()).unwrap();
        // 同修订重放（迟到回执／重试）不算成功，也不改内容
        assert_eq!(
            a.save(&bind, 5, &document(4.0, None), &versions()),
            Err(ArchiveError::Rejected)
        );
        assert_eq!(
            a.save(&bind, 4, &document(4.0, None), &versions()),
            Err(ArchiveError::Rejected)
        );
        let Lookup::Matched(record) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap()
        else {
            panic!()
        };
        assert_eq!(record.revision, 5);
        assert_eq!(
            record
                .document
                .global
                .f32(&ParamKey::new(Domain::Exposure, "ev")),
            1.0,
            "过期写不得覆盖已保存内容"
        );
        // 严格更新才生效
        a.save(&bind, 6, &document(4.0, None), &versions()).unwrap();
        assert_eq!(a.stored_revision(&bind).unwrap(), Some(6));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn corrupt_unknown_schema_and_versions_are_preserved_not_overwritten() {
        let d = dir("corrupt");
        let bind = binding("/tmp/bad.NEF", &"f".repeat(64));
        let other = binding("/tmp/future.NEF", &"1".repeat(64));
        let third = binding("/tmp/shift.NEF", &"2".repeat(64));
        let mut moved = versions();
        moved.engine = "0.9.0".into();
        {
            let a = Archive::open(&d).unwrap();
            a.save(&bind, 2, &document(1.0, None), &versions()).unwrap();
            a.save(&other, 1, &document(1.0, None), &versions())
                .unwrap();
            insert_row(
                &a,
                &third,
                1,
                DOCUMENT_SCHEMA_VERSION,
                &moved,
                &document(1.0, None).to_json().unwrap(),
            );
            let conn = rusqlite::Connection::open(a.db_path()).unwrap();
            conn.execute(
                "UPDATE photo_edit SET document = '{\"schema\":1,' WHERE source_sha256 = ?1",
                [&bind.sha256],
            )
            .unwrap();
            conn.execute(
                "UPDATE photo_edit SET document_schema = 99, document = '{\"schema\":99}' \
                  WHERE source_sha256 = ?1",
                [&other.sha256],
            )
            .unwrap();
        }
        // 每个场景各自开一次档：封档是实例级决定，不能互相污染
        {
            let a = Archive::open(&d).unwrap();
            assert_eq!(
                a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap(),
                Lookup::Incompatible(IncompatibleReason::CorruptDocument)
            );
            assert_eq!(
                a.save(&bind, 3, &document(2.0, None), &versions()),
                Err(ArchiveError::Sealed),
                "坏记录不得被默认文档替换或重存"
            );
        }
        {
            let a = Archive::open(&d).unwrap();
            assert_eq!(
                a.lookup(&other, SourceKind::Raw, (1000, 1000)).unwrap(),
                Lookup::Incompatible(IncompatibleReason::DocumentSchema)
            );
            assert_eq!(
                a.save(&other, 4, &document(2.0, None), &versions()),
                Err(ArchiveError::Sealed)
            );
        }
        {
            let a = Archive::open(&d).unwrap();
            assert_eq!(
                a.lookup(&third, SourceKind::Raw, (1000, 1000)).unwrap(),
                Lookup::Incompatible(IncompatibleReason::ImageVersions)
            );
        }
        let a = Archive::open(&d).unwrap();
        assert_eq!(a.record_count().unwrap(), 3, "三条记录一条都没被覆盖或删除");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn write_failure_is_reported_and_retry_after_clearing_succeeds() {
        let d = dir("fault");
        let a = Archive::open(&d).unwrap();
        let bind = binding("/tmp/fail.NEF", &"3".repeat(64));
        a.save(&bind, 1, &document(1.0, None), &versions()).unwrap();
        a.inject_write_failure(true).unwrap();
        let err = a
            .save(&bind, 2, &document(2.0, None), &versions())
            .unwrap_err();
        assert!(
            matches!(err, ArchiveError::Write(_) | ArchiveError::Rejected),
            "注入写失败必须报错: {err:?}"
        );
        assert_eq!(
            a.stored_revision(&bind).unwrap(),
            Some(1),
            "失败不得推进修订"
        );
        a.inject_write_failure(false).unwrap();
        a.save(&bind, 2, &document(2.0, None), &versions()).unwrap();
        assert_eq!(a.stored_revision(&bind).unwrap(), Some(2));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn second_holder_of_same_directory_is_refused_without_touching_db() {
        let d = dir("lock");
        let first = Archive::open(&d).unwrap();
        let bind = binding("/tmp/locked.NEF", &"4".repeat(64));
        let before = first.record_count().unwrap();
        // 同进程第二个可写工作区也必须被拒：锁是进程级文件描述符级别的
        let second = Archive::open(&d);
        assert_eq!(second.err(), Some(ArchiveError::Busy));
        assert_eq!(first.record_count().unwrap(), before);
        // 释放后可以再开（模拟强杀后重新打开）
        drop(first);
        let reopened = Archive::open(&d).unwrap();
        assert_eq!(reopened.record_count().unwrap(), before);
        reopened
            .save(&bind, 1, &document(1.0, None), &versions())
            .unwrap();
        drop(reopened);
        // 另一个目录不受影响
        let other = dir("lock-other");
        let independent = Archive::open(&other).unwrap();
        assert_eq!(independent.record_count().unwrap(), 0);
        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_dir_all(&other).ok();
    }

    #[test]
    fn barrier_writes_inside_transaction_and_survives_killed_commit() {
        // 单元侧只能验屏障本身：跨进程强杀见 tests/archive_crash.rs
        let d = dir("barrier");
        let release = TxBarrier::at(&d);
        assert!(!release.is_inside_transaction());
        let signals = d.clone();
        let waiter = std::thread::spawn(move || {
            let a = Archive::with_barrier(&signals, Some(TxBarrier::at(&signals))).unwrap();
            a.save(
                &binding("/tmp/kill.NEF", &"5".repeat(64)),
                9,
                &document(3.0, None),
                &versions(),
            )
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !release.is_inside_transaction() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(release.is_inside_transaction(), "必须进入已写未提交窗口");
        release.release().unwrap();
        waiter.join().unwrap().unwrap();
        assert!(release.is_committed());
        drop(Archive::open(&d).unwrap());
        let check = Archive::open(&d).unwrap();
        assert_eq!(
            check.stored_revision(&binding("/tmp/kill.NEF", &"5".repeat(64))),
            Ok(Some(9))
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    #[allow(clippy::too_many_lines, reason = "三类选区的逐字节往返断言")]
    fn gradient_and_crop_survive_the_round_trip_bit_for_bit() {
        let d = dir("typed");
        let a = Archive::open(&d).unwrap();
        let bind = binding("/tmp/grad.NEF", &"6".repeat(64));
        // 末位敏感的负值：0xBE99999A = -0.300000012，比 -0.3 更能暴露序列化丢位
        let doc = EditDocument {
            schema: DOCUMENT_SCHEMA_VERSION,
            global: {
                let mut set = lumicraft_core::ParamSet::new();
                set.insert(
                    &ParamKey::new(Domain::Color, "temperature"),
                    ParamValue::F32(f32::from_bits(0xBE_99_99_9A)),
                    SourceKind::Raw,
                )
                .unwrap();
                set
            },
            crop: Some(CropRect {
                x: 546,
                y: 556,
                width: 100,
                height: 80,
            }),
            local_regions: vec![
                lumicraft_core::LocalRegion::linear(
                    1,
                    GradientEnd { x: 0.0, y: 0.0 },
                    GradientEnd { x: 199.5, y: 99.25 },
                    -2.75,
                ),
                lumicraft_core::LocalRegion {
                    id: 7,
                    enabled: false,
                    geometry: lumicraft_core::RegionGeometry::Radial {
                        center: GradientEnd { x: 50.0, y: 40.0 },
                        radius_x: 30.0,
                        radius_y: 20.0,
                        feather: 0.35,
                    },
                    params: {
                        let mut params = lumicraft_core::ParamSet::new();
                        params
                            .insert(
                                &ParamKey::new(Domain::Tone, "highlights"),
                                ParamValue::F32(-0.6),
                                SourceKind::Raw,
                            )
                            .unwrap();
                        params
                    },
                },
                lumicraft_core::LocalRegion {
                    id: 9,
                    enabled: true,
                    geometry: lumicraft_core::RegionGeometry::Brush {
                        strokes: vec![lumicraft_core::BrushStroke {
                            erase: false,
                            radius: 12.5,
                            feather: 0.5,
                            paths: vec![
                                vec![
                                    GradientEnd { x: 1.0, y: 2.0 },
                                    GradientEnd { x: 40.0, y: 60.0 },
                                ],
                                vec![GradientEnd { x: 90.0, y: 10.0 }],
                            ],
                        }],
                    },
                    params: {
                        let mut params = lumicraft_core::ParamSet::new();
                        params
                            .insert(
                                &ParamKey::new(Domain::Tone, "shadows"),
                                ParamValue::F32(0.9),
                                SourceKind::Raw,
                            )
                            .unwrap();
                        params
                    },
                },
            ],
            // v2 的三个新切片也必须逐字节往返：曲线是控制点、颜色混合是整数刻度
            framing: lumicraft_core::Framing {
                quarter_turns: 3,
                angle_tenths: -125,
            },
            curves: lumicraft_core::Curves {
                rgb: Some(lumicraft_core::ToneCurve {
                    points: vec![
                        lumicraft_core::CurvePoint { x: 0, y: 64 },
                        lumicraft_core::CurvePoint { x: 2048, y: 2600 },
                        lumicraft_core::CurvePoint {
                            x: lumicraft_core::CURVE_TICKS,
                            y: 4096,
                        },
                    ],
                }),
                ..lumicraft_core::Curves::default()
            },
            color_mix: {
                let mut mix = lumicraft_core::ColorMix::default();
                mix.set(
                    lumicraft_core::HueBand::Blue,
                    lumicraft_core::BandAdjust {
                        hue_shift: -7,
                        saturation: 33,
                        lightness: -11,
                    },
                );
                mix
            },

            repair_spots: Vec::new(),
        };
        let key = doc.content_key();
        a.save(&bind, 1, &doc, &versions()).unwrap();
        let Lookup::Matched(loaded) = a.lookup(&bind, SourceKind::Raw, (1000, 1000)).unwrap()
        else {
            panic!()
        };
        assert_eq!(loaded.document.content_key(), key, "末位精度不得丢失");
        assert_eq!(loaded.document.local_regions, doc.local_regions);
        assert_eq!(loaded.document.crop, doc.crop);
        assert_eq!(loaded.document.framing, doc.framing);
        assert_eq!(loaded.document.curves, doc.curves);
        assert_eq!(loaded.document.color_mix, doc.color_mix);
        std::fs::remove_dir_all(&d).ok();
    }

    fn legacy_policy_versions(ordinary: bool) -> ImageVersions {
        ImageVersions {
            engine: lumicraft_core::LEGACY_ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: if ordinary { None } else { Some("1".into()) },
            codec_policy: "2".into(),
        }
    }

    #[test]
    fn legacy_group_accepts_old_keys_and_refuses_new_key_or_ordinary_wb() {
        let d = dir("legacy-policy");
        let legacy = legacy_policy_versions(false);
        let legacy_ordinary = legacy_policy_versions(true);
        let raw_ok = binding("/tmp/legacy-ok.NEF", &"a1".repeat(32));
        let ordinary_zero = binding("/tmp/legacy-zero.NEF", &"a2".repeat(32));
        let ordinary_wb = binding("/tmp/legacy-wb.NEF", &"a3".repeat(32));
        let new_key = binding("/tmp/legacy-newkey.NEF", &"a4".repeat(32));

        let mut raw_doc = legacy_document();
        raw_doc
            .global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(0.5),
                SourceKind::Raw,
            )
            .unwrap();
        let mut zero = legacy_document();
        zero.global
            .insert(
                &ParamKey::new(Domain::Color, "temperature"),
                ParamValue::F32(0.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        let mut wb = legacy_document();
        wb.global
            .insert(
                &ParamKey::new(Domain::Color, "temperature"),
                ParamValue::F32(0.2),
                SourceKind::Ordinary,
            )
            .unwrap();
        let mut new_key_doc = legacy_document();
        new_key_doc
            .global
            .insert(
                &ParamKey::new(Domain::Tone, "brightness"),
                ParamValue::F32(0.0),
                SourceKind::Raw,
            )
            .unwrap();
        {
            let a = Archive::open(&d).unwrap();
            insert_legacy(&a, &raw_ok, 1, &raw_doc, &legacy);
            insert_legacy(&a, &ordinary_zero, 1, &zero, &legacy_ordinary);
            insert_legacy(&a, &ordinary_wb, 1, &wb, &legacy_ordinary);
            insert_legacy(&a, &new_key, 1, &new_key_doc, &legacy);
        }
        let check = |bind: &SourceBinding, kind| {
            let a = Archive::open(&d).unwrap();
            a.lookup(bind, kind, (100, 50)).unwrap()
        };
        // 合法 v1：读回的是当前文档，盘上那条仍是 schema 1
        let Lookup::Matched(restored) = check(&raw_ok, SourceKind::Raw) else {
            panic!("合法 C04 旧档必须可读")
        };
        assert_eq!(restored.document_schema, LEGACY_DOCUMENT_SCHEMA_VERSION);
        assert_eq!(restored.document.schema, DOCUMENT_SCHEMA_VERSION);
        assert_eq!(restored.document.framing, Framing::NEUTRAL);
        assert!(matches!(
            check(&ordinary_zero, SourceKind::Ordinary),
            Lookup::Matched(_)
        ));
        assert_eq!(
            check(&ordinary_wb, SourceKind::Ordinary),
            Lookup::Incompatible(IncompatibleReason::LegacyWhiteBalance)
        );
        // 旧标签夹带零值新 key：必须拒绝，不能因为"值是 0"就放过
        assert_eq!(
            check(&new_key, SourceKind::Raw),
            Lookup::Incompatible(IncompatibleReason::LegacyKey)
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn legacy_geometry_codec_and_new_group_are_classified() {
        let d = dir("legacy-classify");
        let legacy = legacy_policy_versions(false);
        let bad_codec = ImageVersions {
            codec_policy: "1".into(),
            ..legacy.clone()
        };
        let bad_geometry = binding("/tmp/legacy-geo.NEF", &"a5".repeat(32));
        let codec_one = binding("/tmp/legacy-codec.NEF", &"a6".repeat(32));
        let current_doc = binding("/tmp/new-group.NEF", &"a7".repeat(32));
        let mut bad_geo = legacy_document();
        bad_geo.crop = Some(CropRect {
            x: 90,
            y: 0,
            width: 20,
            height: 10,
        });
        let mut modern = EditDocument::baseline();
        modern
            .global
            .insert(
                &ParamKey::new(Domain::Tone, "contrast"),
                ParamValue::F32(0.3),
                SourceKind::Raw,
            )
            .unwrap();
        {
            let a = Archive::open(&d).unwrap();
            insert_legacy(&a, &bad_geometry, 1, &bad_geo, &legacy);
            insert_legacy(&a, &codec_one, 1, &legacy_document(), &bad_codec);
            a.save(&current_doc, 1, &modern, &versions()).unwrap();
        }
        let check = |bind: &SourceBinding| {
            let a = Archive::open(&d).unwrap();
            a.lookup(bind, SourceKind::Raw, (100, 50)).unwrap()
        };
        assert_eq!(
            check(&bad_geometry),
            Lookup::Incompatible(IncompatibleReason::Geometry)
        );
        assert_eq!(
            check(&codec_one),
            Lookup::Incompatible(IncompatibleReason::ImageVersions)
        );
        assert!(matches!(check(&current_doc), Lookup::Matched(_)));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "一次取证覆盖迁移与三类拒绝；拆开要重复造四条坏档"
    )]
    fn previous_schema_migrates_on_read_and_version_mixes_are_refused() {
        let d = dir("schema-mix");
        let previous = ImageVersions {
            engine: lumicraft_core::PREVIOUS_ENGINE_VERSION.into(),
            ..legacy_policy_versions(false)
        };
        let c05 = ImageVersions {
            engine: lumicraft_core::C05_ENGINE_VERSION.into(),
            ..legacy_policy_versions(false)
        };
        let current = versions();
        let old = binding("/tmp/c05.NEF", &"b1".repeat(32));
        let old_with_new_engine = binding("/tmp/mix-old.NEF", &"b2".repeat(32));
        let new_with_old_engine = binding("/tmp/mix-new.NEF", &"b3".repeat(32));
        let shifted = binding("/tmp/schema-shift.NEF", &"b4".repeat(32));

        let mut v1 = legacy_document();
        v1.global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(1.25),
                SourceKind::Raw,
            )
            .unwrap();
        v1.crop = Some(CropRect {
            x: 10,
            y: 5,
            width: 40,
            height: 20,
        });
        let current_doc = document(0.5, None);
        {
            let a = Archive::open(&d).unwrap();
            insert_legacy(&a, &old, 4, &v1, &c05);
            insert_legacy(&a, &old_with_new_engine, 1, &v1, &current);
            insert_row(
                &a,
                &new_with_old_engine,
                1,
                DOCUMENT_SCHEMA_VERSION,
                &previous,
                &current_doc.to_json().unwrap(),
            );
            insert_legacy(&a, &shifted, 1, &v1, &c05);
            let conn = rusqlite::Connection::open(a.db_path()).unwrap();
            // 只改行、不改 JSON：两边 schema 不一致
            conn.execute(
                "UPDATE photo_edit SET document_schema = 2 WHERE source_sha256 = ?1",
                [&shifted.sha256],
            )
            .unwrap();
        }
        let before = row_document(&d, &old.sha256);
        let mixed_before = row_document(&d, &old_with_new_engine.sha256);

        // 合法 C05 旧档：读回当前文档，构图与中性切片就位，旧框原样
        {
            let a = Archive::open(&d).unwrap();
            let Lookup::Matched(record) = a.lookup(&old, SourceKind::Raw, (100, 50)).unwrap()
            else {
                panic!("合法 C05 旧档必须可读")
            };
            assert_eq!(record.revision, 4);
            assert_eq!(record.document_schema, LEGACY_DOCUMENT_SCHEMA_VERSION);
            assert_eq!(record.document.schema, DOCUMENT_SCHEMA_VERSION);
            assert_eq!(record.document.framing, Framing::NEUTRAL);
            assert!(record.document.curves.is_neutral());
            assert!(record.document.color_mix.is_neutral());
            assert_eq!(record.document.crop, v1.crop, "旧框原样保留");
            assert_eq!(
                record
                    .document
                    .global
                    .f32(&ParamKey::new(Domain::Exposure, "ev")),
                1.25
            );
        }
        assert_eq!(row_document(&d, &old.sha256), before, "读档不得改写原行");

        // 旧文档配新引擎、新文档配旧引擎：都拒绝，不做"照着新语义猜"
        for bind in [&old_with_new_engine, &new_with_old_engine] {
            let a = Archive::open(&d).unwrap();
            assert_eq!(
                a.lookup(bind, SourceKind::Raw, (100, 50)).unwrap(),
                Lookup::Incompatible(IncompatibleReason::VersionCombination)
            );
        }
        // 行 schema 与 JSON schema 被单独改过
        {
            let a = Archive::open(&d).unwrap();
            assert_eq!(
                a.lookup(&shifted, SourceKind::Raw, (100, 50)).unwrap(),
                Lookup::Incompatible(IncompatibleReason::SchemaMismatch)
            );
        }
        // 封档后连重试也不能覆盖：保存被拒，行内容保持
        {
            let a = Archive::open(&d).unwrap();
            assert!(
                a.is_sealed() || {
                    let _ = a
                        .lookup(&old_with_new_engine, SourceKind::Raw, (100, 50))
                        .unwrap();
                    true
                }
            );
            assert_eq!(
                a.save(&old_with_new_engine, 5, &document(1.0, None), &current),
                Err(ArchiveError::Sealed)
            );
        }
        assert_eq!(
            row_document(&d, &old_with_new_engine.sha256),
            mixed_before,
            "坏档即使在重试后也不得改写"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn current_documents_are_geometry_checked_on_read() {
        let d = dir("current-geometry");
        let no_crop = binding("/tmp/angle-nocrop.NEF", &"c1".repeat(32));
        let outside = binding("/tmp/angle-outside.NEF", &"c2".repeat(32));
        let mut angled = EditDocument::baseline();
        angled.framing = Framing {
            quarter_turns: 0,
            angle_tenths: 300,
        };
        let mut cropped = angled.clone();
        cropped.crop = Some(CropRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
        });
        {
            let a = Archive::open(&d).unwrap();
            insert_row(
                &a,
                &no_crop,
                1,
                DOCUMENT_SCHEMA_VERSION,
                &versions(),
                &angled.to_json().unwrap(),
            );
            insert_row(
                &a,
                &outside,
                1,
                DOCUMENT_SCHEMA_VERSION,
                &versions(),
                &cropped.to_json().unwrap(),
            );
        }
        // 非零细转缺框、框伸进 G 没有像素的角落：读档即拒，不"重画成默认值"
        for bind in [&no_crop, &outside] {
            let a = Archive::open(&d).unwrap();
            assert_eq!(
                a.lookup(bind, SourceKind::Raw, (100, 50)).unwrap(),
                Lookup::Incompatible(IncompatibleReason::Geometry)
            );
        }
        std::fs::remove_dir_all(&d).ok();
    }
}
