//! State machine for the locked-process memory workspace.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::TextInput;
use crate::memory::{
    self, Candidate, MemoryAccess, MemoryEntry, MemoryMap, NextFilter, ScanCommand, ScanEvent,
    ScanRange, ScanWorker, ValueType,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPage {
    Maps,
    Scan,
    Results,
    Table,
    Hex,
}

impl MemoryPage {
    pub const ALL: [MemoryPage; 5] = [
        MemoryPage::Maps,
        MemoryPage::Scan,
        MemoryPage::Results,
        MemoryPage::Table,
        MemoryPage::Hex,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MemoryPage::Maps => "映射",
            MemoryPage::Scan => "扫描",
            MemoryPage::Results => "结果",
            MemoryPage::Table => "修改表",
            MemoryPage::Hex => "内存",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|page| *page == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryInputKind {
    ScanValue,
    MapFilter,
    Address,
    WriteHex,
    EntryValue,
    EntryDescription,
}

#[derive(Debug, Clone)]
pub struct MemoryInput {
    pub kind: MemoryInputKind,
    pub label: String,
    pub text: TextInput,
}

pub struct MemoryState {
    pub pid: u32,
    pub name: String,
    pub page: MemoryPage,
    pub maps: Vec<MemoryMap>,
    pub map_selected: usize,
    pub access: Option<MemoryAccess>,
    pub access_error: Option<String>,
    pub worker: Option<ScanWorker>,
    pub scanning: bool,
    pub bytes_scanned: u64,
    pub status: String,
    pub truncated: bool,
    pub value_type: ValueType,
    pub range: ScanRange,
    pub alignment: usize,
    pub map_filter: String,
    pub next_filter: NextFilter,
    pub value_input: TextInput,
    pub input: Option<MemoryInput>,
    pub results: Vec<Candidate>,
    pub result_selected: usize,
    pub table: Vec<MemoryEntry>,
    pub table_selected: usize,
    pub hex_address: u64,
    pub hex_len: usize,
    pub hex_data: Vec<u8>,
    pub last_freeze: Instant,
    pub setup_requested: bool,
    pub setup_wait_until: Option<Instant>,
    last_setup_retry: Instant,
}

impl MemoryState {
    pub fn open(pid: u32, name: String) -> Self {
        let maps = memory::read_maps(pid).unwrap_or_default();
        let access = MemoryAccess::open(pid);
        let (access, access_error) = match access {
            Ok(access) => (Some(access), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let worker = Some(ScanWorker::start(pid));
        let hex_address = maps
            .iter()
            .find(|map| map.writable())
            .or_else(|| maps.first())
            .map(|map| map.start)
            .unwrap_or(0);
        let status = if let Some(error) = &access_error {
            format!("无法访问内存: {error}")
        } else {
            format!("已附加 PID {pid} · {} 个映射", maps.len())
        };
        let mut state = Self {
            pid,
            name,
            page: MemoryPage::Maps,
            maps,
            map_selected: 0,
            access,
            access_error,
            worker,
            scanning: false,
            bytes_scanned: 0,
            status,
            truncated: false,
            value_type: ValueType::U32,
            range: ScanRange::WritablePrivate,
            alignment: 4,
            map_filter: String::new(),
            next_filter: NextFilter::Changed,
            value_input: TextInput::new(""),
            input: None,
            results: Vec::new(),
            result_selected: 0,
            table: Vec::new(),
            table_selected: 0,
            hex_address,
            hex_len: 256,
            hex_data: Vec::new(),
            last_freeze: Instant::now(),
            setup_requested: false,
            setup_wait_until: None,
            last_setup_retry: Instant::now(),
        };
        state.refresh_hex();
        state
    }

    pub fn access_label(&self) -> &'static str {
        if self.access_error.is_some() {
            "权限受限"
        } else {
            "可读写"
        }
    }

    pub fn setup_command(&self) -> String {
        memory::setup_command()
    }

    pub fn begin_setup_wait(&mut self) {
        self.setup_wait_until = Some(Instant::now() + Duration::from_secs(60));
        self.last_setup_retry = Instant::now();
        self.status = "已打开权限设置终端；输入密码授权后会自动重试（也可按 R 立即重试）".into();
    }

    fn auto_retry_setup(&mut self) {
        let Some(until) = self.setup_wait_until else {
            return;
        };
        if Instant::now() >= until {
            self.setup_wait_until = None;
            self.status = "权限设置等待超时；请确认 helper 路径和 sudo 结果，再按 R".into();
            return;
        }
        if self.access_error.is_none() || self.last_setup_retry.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_setup_retry = Instant::now();
        self.retry_access();
        if self.access_error.is_none() {
            self.setup_wait_until = None;
            self.status = "内存权限已就绪（helper capability 已生效）".into();
        }
    }

    pub fn tick(&mut self) {
        self.auto_retry_setup();
        if let Some(worker) = &self.worker {
            while let Some(event) = worker.try_recv() {
                match event {
                    ScanEvent::Error(error) => {
                        self.scanning = false;
                        self.status = error;
                    }
                    ScanEvent::Progress(bytes) => self.bytes_scanned = bytes,
                    ScanEvent::First(result) => {
                        self.scanning = false;
                        match result {
                            Ok(outcome) => {
                                self.results = outcome.candidates;
                                self.truncated = outcome.truncated;
                                self.bytes_scanned = outcome.bytes_scanned;
                                self.result_selected = 0;
                                self.page = MemoryPage::Results;
                                self.status = format!(
                                    "扫描完成: {} 个候选，{:.1} MiB{}",
                                    self.results.len(),
                                    outcome.bytes_scanned as f64 / 1024.0 / 1024.0,
                                    if outcome.truncated {
                                        "（已截断）"
                                    } else {
                                        ""
                                    }
                                );
                            }
                            Err(error) => self.status = format!("扫描失败: {error}"),
                        }
                    }
                    ScanEvent::Next(result) => {
                        self.scanning = false;
                        match result {
                            Ok(candidates) => {
                                self.results = candidates;
                                self.result_selected = 0;
                                self.status = format!("再次扫描: {} 个候选", self.results.len());
                            }
                            Err(error) => self.status = format!("再次扫描失败: {error}"),
                        }
                    }
                }
            }
        }
        self.freeze_tick();
    }

    fn freeze_tick(&mut self) {
        if self.last_freeze.elapsed() < Duration::from_millis(60) {
            return;
        }
        self.last_freeze = Instant::now();
        let Some(access) = self.access.as_mut() else {
            return;
        };
        let frozen: Vec<(u64, Vec<u8>)> = self
            .table
            .iter()
            .filter(|entry| entry.frozen)
            .filter_map(|entry| {
                entry
                    .value_type
                    .encode(&entry.value)
                    .ok()
                    .map(|bytes| (entry.address, bytes))
            })
            .collect();
        for (address, bytes) in frozen {
            if let Err(error) = access.write(address, &bytes) {
                self.status = format!("冻结写入 {address:#x} 失败: {error}");
                break;
            }
        }
    }

    pub fn refresh_hex(&mut self) {
        let Some(access) = self.access.as_mut() else {
            self.hex_data.clear();
            return;
        };
        match access.read(self.hex_address, self.hex_len) {
            Ok(data) => {
                self.hex_data = data;
                self.status = format!(
                    "读取 {:#x} · {} 字节",
                    self.hex_address,
                    self.hex_data.len()
                );
            }
            Err(error) => self.status = format!("读取 {:#x} 失败: {error}", self.hex_address),
        }
    }

    pub fn retry_access(&mut self) {
        match MemoryAccess::open(self.pid) {
            Ok(access) => {
                self.access = Some(access);
                self.access_error = None;
                self.worker = Some(ScanWorker::start(self.pid));
                self.status = "内存访问已就绪".into();
                self.refresh_hex();
            }
            Err(error) => {
                self.access_error = Some(error.to_string());
                self.status = format!("仍无法访问: {error}");
            }
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = match self.page {
            MemoryPage::Maps => self.maps.len(),
            MemoryPage::Results => self.results.len(),
            MemoryPage::Table => self.table.len(),
            _ => 0,
        };
        if len == 0 {
            return;
        }
        let selected = match self.page {
            MemoryPage::Maps => &mut self.map_selected,
            MemoryPage::Results => &mut self.result_selected,
            MemoryPage::Table => &mut self.table_selected,
            _ => return,
        };
        *selected = (*selected as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    pub fn selected_entry(&self) -> Option<&MemoryEntry> {
        self.table.get(self.table_selected)
    }

    pub fn selected_result(&self) -> Option<&Candidate> {
        self.results.get(self.result_selected)
    }

    pub fn selected_map(&self) -> Option<&MemoryMap> {
        self.maps.get(self.map_selected)
    }

    pub fn begin_input(
        &mut self,
        kind: MemoryInputKind,
        label: impl Into<String>,
        initial: impl Into<String>,
    ) {
        self.input = Some(MemoryInput {
            kind,
            label: label.into(),
            text: TextInput::new(initial),
        });
    }

    fn apply_input(&mut self) {
        let Some(input) = self.input.take() else {
            return;
        };
        let text = input.text.value.trim().to_string();
        match input.kind {
            MemoryInputKind::ScanValue => {
                self.value_input.set(text);
                self.start_scan(false);
            }
            MemoryInputKind::MapFilter => {
                self.map_filter = text;
                self.status = format!(
                    "映射过滤: {}",
                    if self.map_filter.is_empty() {
                        "无"
                    } else {
                        &self.map_filter
                    }
                );
            }
            MemoryInputKind::Address => match parse_address(&text) {
                Some(address) => {
                    self.hex_address = address;
                    self.refresh_hex();
                }
                None => self.status = "地址格式错误，例如 0x7ffd0000".into(),
            },
            MemoryInputKind::WriteHex => self.write_hex(&text),
            MemoryInputKind::EntryValue => {
                if let Some(entry) = self.table.get_mut(self.table_selected).cloned() {
                    match entry.value_type.encode(&text) {
                        Ok(bytes) => {
                            if let Some(access) = self.access.as_mut()
                                && let Err(error) = access.write(entry.address, &bytes)
                            {
                                self.status = format!("写入失败: {error}");
                                return;
                            }
                            if let Some(current) = self.table.get_mut(self.table_selected) {
                                current.value = text;
                            }
                            self.status = format!("已写入 {:#x}", entry.address);
                        }
                        Err(error) => self.status = error.to_string(),
                    }
                }
            }
            MemoryInputKind::EntryDescription => {
                if let Some(entry) = self.table.get_mut(self.table_selected) {
                    entry.description = text;
                    self.status = "说明已更新".into();
                }
            }
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                self.input = None;
            }
            KeyCode::Enter => self.apply_input(),
            _ => {
                if let Some(input) = self.input.as_mut() {
                    input.text.handle_key(&key);
                }
            }
        }
        false
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if self.input.is_some() {
            return self.handle_input_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            return true;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Char('m') => {
                return true;
            }
            KeyCode::Char('1') => self.page = MemoryPage::Maps,
            KeyCode::Char('2') => self.page = MemoryPage::Scan,
            KeyCode::Char('3') => self.page = MemoryPage::Results,
            KeyCode::Char('4') => self.page = MemoryPage::Table,
            KeyCode::Char('5') => self.page = MemoryPage::Hex,
            KeyCode::Tab | KeyCode::Right => {
                self.page = MemoryPage::ALL[(self.page.index() + 1) % MemoryPage::ALL.len()]
            }
            KeyCode::BackTab | KeyCode::Left => {
                let index = self.page.index();
                self.page =
                    MemoryPage::ALL[(index + MemoryPage::ALL.len() - 1) % MemoryPage::ALL.len()]
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::Char('P') => self.setup_requested = true,
            KeyCode::Char('R') => self.retry_access(),
            _ => match self.page {
                MemoryPage::Maps => self.handle_maps_key(key),
                MemoryPage::Scan => self.handle_scan_key(key),
                MemoryPage::Results => self.handle_results_key(key),
                MemoryPage::Table => self.handle_table_key(key),
                MemoryPage::Hex => self.handle_hex_key(key),
            },
        }
        false
    }

    fn handle_maps_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('/') => self.begin_input(
                MemoryInputKind::MapFilter,
                "映射路径过滤（留空=全部）",
                self.map_filter.clone(),
            ),
            KeyCode::Enter => {
                if let Some(map) = self.selected_map() {
                    self.hex_address = map.start;
                    self.page = MemoryPage::Hex;
                    self.refresh_hex();
                }
            }
            _ => {}
        }
    }

    fn handle_scan_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('t') => {
                self.value_type = self.value_type.next();
                self.alignment = self.value_type.alignment();
            }
            KeyCode::Char('g') => self.range = self.range.next(),
            KeyCode::Char('a') => {
                self.alignment = match self.alignment {
                    1 => 2,
                    2 => 4,
                    4 => 8,
                    _ => 1,
                }
            }
            KeyCode::Char('p') => self.next_filter = self.next_filter.next(),
            KeyCode::Char('i') => self.begin_input(
                MemoryInputKind::ScanValue,
                "扫描数值",
                self.value_input.value.clone(),
            ),
            KeyCode::Char('/') => self.begin_input(
                MemoryInputKind::MapFilter,
                "映射路径过滤（留空=全部）",
                self.map_filter.clone(),
            ),
            KeyCode::Char('u') => self.start_scan(true),
            KeyCode::Char('n') => self.start_next_scan(),
            KeyCode::Enter => self.start_scan(false),
            KeyCode::Char('c') => {
                self.results.clear();
                self.status = "结果已清空".into();
            }
            _ => {}
        }
    }

    fn handle_results_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('a') => self.add_selected_result(),
            KeyCode::Char('e') => {
                let initial = self
                    .results
                    .get(self.result_selected)
                    .cloned()
                    .and_then(|candidate| {
                        let size = self
                            .value_type
                            .size()
                            .unwrap_or(candidate.previous.len().max(1));
                        self.access.as_mut().and_then(|access| {
                            access
                                .read(candidate.address, size)
                                .ok()
                                .map(|data| self.value_type.decode(&data))
                        })
                    })
                    .unwrap_or_default();
                self.begin_input(MemoryInputKind::EntryValue, "修改该地址的值", initial);
            }
            KeyCode::Char('v') => {
                if let Some(candidate) = self.selected_result() {
                    self.hex_address = candidate.address;
                    self.page = MemoryPage::Hex;
                    self.refresh_hex();
                }
            }
            KeyCode::Char('n') => self.start_next_scan(),
            KeyCode::Char('p') => self.next_filter = self.next_filter.next(),
            KeyCode::Char('i') => self.begin_input(
                MemoryInputKind::ScanValue,
                "扫描数值",
                self.value_input.value.clone(),
            ),
            KeyCode::Char('x') => {
                if self.result_selected < self.results.len() {
                    self.results.remove(self.result_selected);
                    self.move_selection(-1);
                }
            }
            KeyCode::Char('c') => {
                self.results.clear();
                self.status = "结果已清空".into();
            }
            _ => {}
        }
    }

    fn handle_table_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('f') => self.toggle_freeze(),
            KeyCode::Char('e') => {
                if let Some(entry) = self.selected_entry().cloned() {
                    self.begin_input(MemoryInputKind::EntryValue, "修改冻结值", entry.value);
                }
            }
            KeyCode::Char('d') => {
                if let Some(entry) = self.selected_entry().cloned() {
                    self.begin_input(MemoryInputKind::EntryDescription, "说明", entry.description);
                }
            }
            KeyCode::Char('x') => {
                if self.table_selected < self.table.len() {
                    self.table.remove(self.table_selected);
                    self.move_selection(-1);
                    self.status = "已从修改表移除".into();
                }
            }
            KeyCode::Char('s') => self.save_table(),
            KeyCode::Char('l') => self.load_table(),
            KeyCode::Char('c') => {
                self.table.clear();
                self.status = "修改表已清空".into();
            }
            _ => {}
        }
    }

    fn handle_hex_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('g') => self.begin_input(
                MemoryInputKind::Address,
                "跳转地址（十六进制）",
                format!("{:#x}", self.hex_address),
            ),
            KeyCode::Char('w') => {
                self.begin_input(MemoryInputKind::WriteHex, "写入字节（十六进制）", "")
            }
            KeyCode::Char('r') => self.refresh_hex(),
            KeyCode::PageDown => {
                self.hex_address = self.hex_address.saturating_add(self.hex_len as u64);
                self.refresh_hex();
            }
            KeyCode::PageUp => {
                self.hex_address = self.hex_address.saturating_sub(self.hex_len as u64);
                self.refresh_hex();
            }
            _ => {}
        }
    }

    pub fn start_scan(&mut self, unknown: bool) {
        if self.scanning {
            return;
        }
        if self.maps.is_empty() {
            self.status = "没有可扫描的内存映射".into();
            return;
        }
        let pattern = if unknown {
            if self.value_type == ValueType::Utf8 {
                self.status = "UTF-8 不支持未知值扫描".into();
                return;
            }
            None
        } else {
            match self.value_type.encode(&self.value_input.value) {
                Ok(bytes) => Some(bytes),
                Err(error) => {
                    self.status = error.to_string();
                    return;
                }
            }
        };
        let Some(worker) = self.worker.as_ref() else {
            self.status = "扫描线程不可用".into();
            return;
        };
        self.bytes_scanned = 0;
        self.scanning = true;
        self.status = if unknown {
            "未知值扫描中…".to_string()
        } else {
            format!("扫描 {} 中…", self.value_type.label())
        };
        let sent = worker.send(ScanCommand::First {
            maps: self.maps.clone(),
            value_type: self.value_type,
            range: self.range,
            alignment: self.alignment.max(1),
            map_filter: self.map_filter.clone(),
            pattern,
            max_results: 100_000,
        });
        if !sent {
            self.scanning = false;
            self.status = "无法向扫描线程发送请求".into();
        }
    }

    pub fn start_next_scan(&mut self) {
        if self.scanning || self.results.is_empty() {
            return;
        }
        let exact = if self.next_filter == NextFilter::Exact {
            match self.value_type.encode(&self.value_input.value) {
                Ok(bytes) => Some(bytes),
                Err(error) => {
                    self.status = error.to_string();
                    return;
                }
            }
        } else {
            None
        };
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        self.scanning = true;
        self.status = format!("再次扫描: {}…", self.next_filter.label());
        if !worker.send(ScanCommand::Next {
            candidates: self.results.clone(),
            value_type: self.value_type,
            filter: self.next_filter,
            exact,
            max_results: 100_000,
        }) {
            self.scanning = false;
            self.status = "无法向扫描线程发送请求".into();
        }
    }

    fn add_selected_result(&mut self) {
        let Some(candidate) = self.selected_result().cloned() else {
            return;
        };
        let size = self
            .value_type
            .size()
            .unwrap_or(candidate.previous.len().max(1));
        let value = self
            .access
            .as_mut()
            .and_then(|access| access.read(candidate.address, size).ok())
            .map(|data| self.value_type.decode(&data))
            .unwrap_or_else(|| "?".into());
        if self
            .table
            .iter()
            .any(|entry| entry.address == candidate.address)
        {
            self.status = "该地址已在修改表中".into();
            return;
        }
        self.table.push(MemoryEntry {
            address: candidate.address,
            value_type: self.value_type,
            value,
            description: format!("PID {} {:#x}", self.pid, candidate.address),
            frozen: false,
        });
        self.status = "已加入修改表".into();
    }

    fn toggle_freeze(&mut self) {
        let Some(entry) = self.table.get_mut(self.table_selected) else {
            return;
        };
        entry.frozen = !entry.frozen;
        let state = if entry.frozen {
            "冻结"
        } else {
            "取消冻结"
        };
        self.status = format!("{state}: {:#x}", entry.address);
    }

    fn save_table(&mut self) {
        match memory::save_entries(self.pid, &self.table) {
            Ok(path) => self.status = format!("已保存: {}", path.display()),
            Err(error) => self.status = format!("保存失败: {error}"),
        }
    }

    fn load_table(&mut self) {
        match memory::load_entries(self.pid) {
            Ok(entries) => {
                self.table = entries;
                self.table_selected = 0;
                self.status = format!("已加载 {} 项（冻结未自动启用）", self.table.len());
            }
            Err(error) => self.status = format!("加载失败: {error}"),
        }
    }

    fn write_hex(&mut self, text: &str) {
        let cleaned: String = text
            .chars()
            .filter(|ch| !ch.is_whitespace() && *ch != '_')
            .collect();
        let cleaned = cleaned.trim_start_matches("0x");
        if !cleaned.len().is_multiple_of(2) {
            self.status = "十六进制字节数量必须是偶数".into();
            return;
        }
        let mut bytes = Vec::new();
        for index in (0..cleaned.len()).step_by(2) {
            match u8::from_str_radix(&cleaned[index..index + 2], 16) {
                Ok(byte) => bytes.push(byte),
                Err(_) => {
                    self.status = "十六进制格式错误".into();
                    return;
                }
            }
        }
        if bytes.is_empty() {
            self.status = "没有要写入的字节".into();
            return;
        }
        let Some(access) = self.access.as_mut() else {
            self.status = "内存不可写".into();
            return;
        };
        match access.write(self.hex_address, &bytes) {
            Ok(()) => {
                self.status = format!("已写入 {:#x} · {} 字节", self.hex_address, bytes.len());
                self.refresh_hex();
            }
            Err(error) => self.status = format!("写入失败: {error}"),
        }
    }
}

pub fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        u64::from_str_radix(text, 16).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_parse_with_and_without_prefix() {
        assert_eq!(parse_address("0x7fff0000"), Some(0x7fff0000));
        assert_eq!(parse_address("7fff0000"), Some(0x7fff0000));
        assert!(parse_address("nope").is_none());
    }

    #[test]
    fn pages_cycle() {
        assert_eq!(MemoryPage::Maps.index(), 0);
        assert_eq!(MemoryPage::Hex.index(), 4);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn opens_child_maps_and_reads_hex() {
        let mut child = std::process::Command::new("sleep")
            .arg("3")
            .spawn()
            .expect("sleep");
        let mut state = MemoryState::open(child.id(), "sleep".into());
        assert!(state.access_error.is_none(), "{:?}", state.access_error);
        assert!(!state.maps.is_empty());
        assert!(
            !state.hex_data.is_empty(),
            "hex read should work for a child"
        );
        state.retry_access();
        let _ = child.kill();
        let _ = child.wait();
    }
}
