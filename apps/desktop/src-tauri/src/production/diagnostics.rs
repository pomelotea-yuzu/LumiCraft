//! V4-12/10–11 · 诊断位图/统计的有界侧存与二进制封包。

use std::collections::VecDeque;
use std::sync::Mutex;

const DIAGNOSTIC_SLOTS: usize = 8;

#[derive(Debug, Clone)]
pub(crate) struct DiagnosticEntry {
    pub meta: serde_json::Value,
    pub mask: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct DiagnosticsStore {
    entries: Mutex<VecDeque<(String, DiagnosticEntry)>>,
}

impl DiagnosticsStore {
    pub(crate) fn store(&self, key: String, entry: DiagnosticEntry) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|(old, _)| old != &key);
        entries.push_back((key, entry));
        while entries.len() > DIAGNOSTIC_SLOTS {
            entries.pop_front();
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<DiagnosticEntry> {
        let entries = self.entries.lock().ok()?;
        entries
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, entry)| entry.clone())
    }
}

/// 4B LE 元数据长度 + JSON 元数据 + nibble 掩码字节。
pub(crate) fn encode_packet(entry: &DiagnosticEntry) -> Result<Vec<u8>, String> {
    let meta = serde_json::to_vec(&entry.meta).map_err(|_| "diagnostics.meta".to_string())?;
    let len = u32::try_from(meta.len()).map_err(|_| "diagnostics.meta_size".to_string())?;
    let mut packet = Vec::with_capacity(4 + meta.len() + entry.mask.len());
    packet.extend(len.to_le_bytes());
    packet.extend(meta);
    packet.extend(&entry.mask);
    Ok(packet)
}
