// FIX10 · 任务29：观测时钟锚点与 trace 开关。
use std::time::Instant;

/// C12 观测默认关闭；只有显式设置这个开关才写逐帧／逐批时间行。
/// 开关不改变成像、写档或调度，只补自动化需要的同钟标记。
pub fn c12_trace_enabled() -> bool {
    std::env::var("LUMICRAFT_C12_TRACE").as_deref() == Ok("1")
}

/// C23 D4：只观测的 Work 拒绝申请点接缝默认关闭；打开后随诊断落有界事件。
pub fn c23_trace_enabled() -> bool {
    std::env::var("LUMICRAFT_C23_TRACE").as_deref() == Ok("1")
}

pub fn elapsed_us(origin: &Instant) -> u64 {
    origin.elapsed().as_micros() as u64
}

/// V4-5.5 · 跨进程墙钟（Unix 纪元纳秒）：诊断行与外部驱动/显示探针对齐用。
pub fn wall_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
        })
}
