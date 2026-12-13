//! Full-screen memory workspace for a locked process.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::app::App;
use crate::i18n::{Lang, tr};
use crate::memory::MemoryMap;
use crate::memory_view::{MemoryInputKind, MemoryPage, MemoryState};
use crate::util;
use unicode_width::UnicodeWidthStr;

use super::theme::Theme;
use super::{bar_spans, header_row, panel};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let area = frame.area();
    let Some(memory) = app.memory.as_ref() else {
        frame.render_widget(
            Paragraph::new(tr(
                lang,
                "内存工作区未初始化",
                "Memory workspace is not initialized",
            )),
            area,
        );
        return;
    };
    if area.width < 36 || area.height < 10 {
        frame.render_widget(
            Paragraph::new(tr(
                lang,
                "窗口太小：内存编辑至少需要 36x10",
                "Window too small: memory editor needs 36x10",
            )),
            area,
        );
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(5),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(frame, rows[0], memory, &theme, lang);
    draw_tabs(frame, rows[1], memory, &theme, lang);
    draw_body(frame, rows[2], memory, &theme, lang);
    draw_status(frame, rows[3], memory, &theme, lang);
    draw_footer(frame, rows[4], memory, &theme, lang);
}

fn page_label(page: MemoryPage, lang: Lang) -> &'static str {
    match (page, lang) {
        (MemoryPage::Maps, Lang::Zh) => "1 映射",
        (MemoryPage::Maps, Lang::En) => "1 Maps",
        (MemoryPage::Scan, Lang::Zh) => "2 扫描",
        (MemoryPage::Scan, Lang::En) => "2 Scan",
        (MemoryPage::Results, Lang::Zh) => "3 结果",
        (MemoryPage::Results, Lang::En) => "3 Results",
        (MemoryPage::Table, Lang::Zh) => "4 修改表",
        (MemoryPage::Table, Lang::En) => "4 Table",
        (MemoryPage::Hex, Lang::Zh) => "5 内存",
        (MemoryPage::Hex, Lang::En) => "5 Hex",
    }
}

fn draw_header(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let access = if memory.access_error.is_some() {
        Span::styled(tr(lang, " 权限受限 ", " limited "), theme.warn_style())
    } else {
        Span::styled(tr(lang, " 可读写 ", " read/write "), theme.info_style())
    };
    let spans = vec![
        Span::styled(" rtop memory ", theme.accent_style()),
        Span::styled(
            format!(
                "PID {} · {} ",
                memory.pid,
                util::truncate_width(&memory.name, 28)
            ),
            theme.text_style(),
        ),
        access,
        Span::styled(
            tr(lang, "  写入立即生效", "  writes take effect immediately"),
            theme.muted_style(),
        ),
    ];
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_tabs(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let mut x = area.x;
    for page in MemoryPage::ALL {
        let label = format!(" {} ", page_label(page, lang));
        let width = UnicodeWidthStr::width(label.as_str()) as u16;
        if x + width > area.x + area.width {
            break;
        }
        let style = if memory.page == page {
            Style::new()
                .fg(if theme.dark {
                    ratatui::style::Color::Black
                } else {
                    ratatui::style::Color::White
                })
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            theme.muted_style()
        };
        frame.render_widget(
            Paragraph::new(Span::styled(label, style)),
            Rect::new(x, area.y, width, 1),
        );
        x += width;
        if x < area.x + area.width {
            frame.render_widget(
                Paragraph::new(Span::styled("│", theme.border_style())),
                Rect::new(x, area.y, 1, 1),
            );
            x += 1;
        }
    }
}

fn draw_body(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    match memory.page {
        MemoryPage::Maps => draw_maps(frame, area, memory, theme, lang),
        MemoryPage::Scan => draw_scan(frame, area, memory, theme, lang),
        MemoryPage::Results => draw_results(frame, area, memory, theme, lang),
        MemoryPage::Table => draw_table(frame, area, memory, theme, lang),
        MemoryPage::Hex => draw_hex(frame, area, memory, theme, lang),
    }
}

fn draw_maps(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    frame.render_widget(
        Paragraph::new(Span::styled(
            tr(
                lang,
                "可读内存映射 · Enter 跳到内存页 · / 过滤路径",
                "readable mappings · Enter opens hex · / filters paths",
            ),
            theme.muted_style(),
        )),
        rows[0],
    );
    let filter = memory.map_filter.to_lowercase();
    let maps: Vec<&MemoryMap> = memory
        .maps
        .iter()
        .filter(|map| {
            filter.is_empty()
                || map.path.to_lowercase().contains(&filter)
                || map.name().to_lowercase().contains(&filter)
        })
        .collect();
    let visible = rows[1].height.saturating_sub(3).max(1) as usize;
    let start = centered_start(memory.map_selected, maps.len(), visible);
    let mut table_rows = Vec::new();
    for (index, map) in maps.iter().skip(start).take(visible).enumerate() {
        let selected = start + index == memory.map_selected;
        table_rows.push(map_row(map, selected, theme));
    }
    let table = Table::new(
        table_rows,
        [
            Constraint::Length(26),
            Constraint::Length(5),
            Constraint::Length(9),
            Constraint::Min(12),
        ],
    )
    .header(header_row(
        vec![
            tr(lang, "范围", "Range"),
            "Perm",
            tr(lang, "大小", "Size"),
            tr(lang, "路径", "Path"),
        ],
        theme,
    ))
    .block(panel(
        format!(
            "{} · {}{}",
            tr(lang, "内存映射", "Memory maps"),
            maps.len(),
            if memory.map_filter.is_empty() {
                String::new()
            } else {
                format!(" · filter {}", memory.map_filter)
            }
        ),
        theme,
    ))
    .column_spacing(1);
    frame.render_widget(table, rows[1]);
}

fn map_row(map: &MemoryMap, selected: bool, theme: &Theme) -> Row<'static> {
    let style = if selected {
        theme.selected_style()
    } else {
        Style::new()
    };
    Row::new(vec![
        Cell::from(format!("{:012x}-{:012x}", map.start, map.end)),
        Cell::from(map.perms.clone()),
        Cell::from(util::human_bytes(map.size())),
        Cell::from(util::truncate_width(map.name(), 80)),
    ])
    .style(style)
}

fn draw_scan(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let mut lines = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(tr(lang, "类型 ", "Type "), theme.muted_style()),
        Span::styled(memory.value_type.label().to_string(), theme.accent_style()),
        Span::styled(tr(lang, "   范围 ", "   Range "), theme.muted_style()),
        Span::styled(memory.range.label().to_string(), theme.text_style()),
        Span::styled(tr(lang, "   对齐 ", "   Align "), theme.muted_style()),
        Span::styled(memory.alignment.to_string(), theme.text_style()),
        Span::styled(tr(lang, "   再次过滤 ", "   Next "), theme.muted_style()),
        Span::styled(memory.next_filter.label().to_string(), theme.text_style()),
    ]));
    lines.push(Line::from(vec![
        Span::styled(tr(lang, "过滤路径 ", "Path filter "), theme.muted_style()),
        Span::styled(
            if memory.map_filter.is_empty() {
                tr(lang, "全部", "all").to_string()
            } else {
                memory.map_filter.clone()
            },
            theme.text_style(),
        ),
        Span::styled(tr(lang, "   数值 ", "   Value "), theme.muted_style()),
        Span::styled(
            if memory.value_input.value.is_empty() {
                "—".to_string()
            } else {
                memory.value_input.value.clone()
            },
            theme.accent_style(),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        format!(
            "{}: {}  ·  {}: {:.1} MiB  ·  {} {}",
            tr(lang, "结果", "results"),
            memory.results.len(),
            tr(lang, "已扫描", "scanned"),
            memory.bytes_scanned as f64 / 1024.0 / 1024.0,
            tr(lang, "状态", "state"),
            if memory.scanning {
                tr(lang, "扫描中", "scanning")
            } else {
                tr(lang, "空闲", "idle")
            }
        ),
        if memory.scanning {
            theme.warn_style()
        } else {
            theme.muted_style()
        },
    )));
    lines.push(Line::from(""));
    for (key, text) in [
        ("i", tr(lang, "输入精确数值", "enter exact value")),
        ("Enter", tr(lang, "首次精确扫描", "first exact scan")),
        ("u", tr(lang, "首次未知值扫描", "first unknown scan")),
        (
            "n",
            tr(lang, "按当前过滤再次扫描", "next scan with current filter"),
        ),
        ("t", tr(lang, "切换数值类型", "cycle value type")),
        ("g", tr(lang, "切换扫描范围", "cycle memory range")),
        ("a", tr(lang, "切换对齐", "cycle alignment")),
        ("p", tr(lang, "切换再次扫描过滤", "cycle next filter")),
        ("/", tr(lang, "按模块/路径过滤", "filter by module/path")),
        ("1-5", tr(lang, "切换内存页", "switch memory page")),
    ] {
        lines.push(Line::from(vec![
            Span::styled(format!(" {key:<7}"), theme.accent_style()),
            Span::styled(text, theme.text_style()),
        ]));
    }
    if let Some(error) = &memory.access_error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                format!(
                    "{}: {error}",
                    tr(lang, "内存权限不可用", "Memory access unavailable")
                ),
                area.width as usize,
            ),
            theme.warn_style(),
        )));
        lines.push(Line::from(Span::styled(
            format!(
                "P {}",
                tr(lang, "在新终端设置 helper 权限", "set helper capability")
            ),
            theme.info_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "扫描", "Scan"), theme)),
        area,
    );
}

fn draw_results(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(
                "{} · a {} · e {} · v {} · x {}",
                tr(
                    lang,
                    "地址/上次值；再次扫描后更新",
                    "address/last value; next scan refreshes"
                ),
                tr(lang, "加入表", "add"),
                tr(lang, "改值", "edit"),
                tr(lang, "Hex", "hex"),
                tr(lang, "删除", "remove")
            ),
            theme.muted_style(),
        )),
        rows[0],
    );
    let visible = rows[1].height.saturating_sub(3).max(1) as usize;
    let start = centered_start(memory.result_selected, memory.results.len(), visible);
    let mut table_rows = Vec::new();
    for (index, candidate) in memory.results.iter().skip(start).take(visible).enumerate() {
        let selected = start + index == memory.result_selected;
        table_rows.push(
            Row::new(vec![
                Cell::from(format!("{:#012x}", candidate.address)),
                Cell::from(memory.value_type.decode(&candidate.previous)),
                Cell::from(memory.value_type.label()),
            ])
            .style(if selected {
                theme.selected_style()
            } else {
                Style::new()
            }),
        );
    }
    let table = Table::new(
        table_rows,
        [
            Constraint::Length(18),
            Constraint::Min(12),
            Constraint::Length(8),
        ],
    )
    .header(header_row(
        vec![
            tr(lang, "地址", "Address"),
            tr(lang, "数值", "Value"),
            tr(lang, "类型", "Type"),
        ],
        theme,
    ))
    .block(panel(
        format!(
            "{} · {}{}",
            tr(lang, "扫描结果", "Scan results"),
            memory.results.len(),
            if memory.truncated {
                tr(lang, "（已截断）", " (truncated)")
            } else {
                ""
            }
        ),
        theme,
    ))
    .column_spacing(1);
    frame.render_widget(table, rows[1]);
}

fn draw_table(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    frame.render_widget(
        Paragraph::new(Span::styled(
            tr(
                lang,
                "f 冻结 · e 改值 · d 说明 · x 删除 · s 保存 · l 加载 · c 清空",
                "f freeze · e edit · d describe · x remove · s save · l load · c clear",
            ),
            theme.muted_style(),
        )),
        rows[0],
    );
    let visible = rows[1].height.saturating_sub(3).max(1) as usize;
    let start = centered_start(memory.table_selected, memory.table.len(), visible);
    let mut table_rows = Vec::new();
    for (index, entry) in memory.table.iter().skip(start).take(visible).enumerate() {
        let selected = start + index == memory.table_selected;
        table_rows.push(
            Row::new(vec![
                Cell::from(if entry.frozen { "❄" } else { " " }),
                Cell::from(format!("{:#012x}", entry.address)),
                Cell::from(entry.value_type.label()),
                Cell::from(util::truncate_width(&entry.value, 24)),
                Cell::from(util::truncate_width(&entry.description, 32)),
            ])
            .style(if selected {
                theme.selected_style()
            } else {
                Style::new()
            }),
        );
    }
    let table = Table::new(
        table_rows,
        [
            Constraint::Length(2),
            Constraint::Length(18),
            Constraint::Length(7),
            Constraint::Length(24),
            Constraint::Min(12),
        ],
    )
    .header(header_row(
        vec![
            "",
            tr(lang, "地址", "Address"),
            tr(lang, "类型", "Type"),
            tr(lang, "值", "Value"),
            tr(lang, "说明", "Description"),
        ],
        theme,
    ))
    .block(panel(
        format!(
            "{} · {}",
            tr(lang, "修改表", "Edit table"),
            memory.table.len()
        ),
        theme,
    ))
    .column_spacing(1);
    frame.render_widget(table, rows[1]);
}

fn draw_hex(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!(" {} ", tr(lang, "地址", "Address")),
                theme.muted_style(),
            ),
            Span::styled(format!("{:#x}", memory.hex_address), theme.accent_style()),
            Span::styled(
                format!(
                    "  · {} {}  · g {}  w {}  r {}",
                    memory.hex_len,
                    tr(lang, "字节", "bytes"),
                    tr(lang, "跳转", "goto"),
                    tr(lang, "写入", "write"),
                    tr(lang, "刷新", "refresh")
                ),
                theme.muted_style(),
            ),
        ])),
        rows[0],
    );
    let bytes = &memory.hex_data;
    let mut lines = Vec::new();
    for (line, chunk) in bytes.chunks(16).enumerate() {
        let offset = memory.hex_address.saturating_add((line * 16) as u64);
        let mut spans = vec![Span::styled(
            format!("{offset:012x}  "),
            theme.muted_style(),
        )];
        for index in 0..16 {
            if let Some(byte) = chunk.get(index) {
                spans.push(Span::styled(
                    format!("{byte:02x} "),
                    if *byte == 0 {
                        theme.muted_style()
                    } else {
                        theme.text_style()
                    },
                ));
            } else {
                spans.push(Span::raw("   "));
            }
            if index == 7 {
                spans.push(Span::raw(" "));
            }
        }
        spans.push(Span::raw(" "));
        let ascii: String = chunk
            .iter()
            .map(|byte| {
                if byte.is_ascii_graphic() || *byte == b' ' {
                    *byte as char
                } else {
                    '.'
                }
            })
            .collect();
        spans.push(Span::styled(ascii, theme.muted_style()));
        lines.push(Line::from(spans));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "没有可读取的字节（权限不足）",
                "no bytes available (permission denied)",
            ),
            theme.muted_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "十六进制", "Hex"), theme)),
        rows[1],
    );
}

fn draw_status(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let line = if let Some(input) = &memory.input {
        Line::from(vec![
            Span::styled(
                format!(" {}: ", input_label(input.kind, lang)),
                theme.accent_style(),
            ),
            Span::styled(input.text.display_with_cursor(), theme.text_style()),
            Span::styled(
                format!(
                    "  {}",
                    tr(lang, "Enter 应用 · Esc 取消", "Enter apply · Esc cancel")
                ),
                theme.muted_style(),
            ),
        ])
    } else {
        let mut spans = vec![Span::styled(
            util::truncate_width(&memory.status, area.width.saturating_sub(2) as usize),
            theme.muted_style(),
        )];
        if memory.scanning {
            let percent =
                (memory.bytes_scanned as f64 / (512.0 * 1024.0 * 1024.0) * 100.0).min(100.0);
            spans.push(Span::styled("  ", theme.muted_style()));
            spans.extend(bar_spans(percent as f32, 12, theme));
        }
        Line::from(spans)
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_footer(frame: &mut Frame, area: Rect, memory: &MemoryState, theme: &Theme, lang: Lang) {
    let hints = match memory.page {
        MemoryPage::Maps => vec![
            ("↑↓", tr(lang, "选择", "select")),
            ("Enter", tr(lang, "Hex", "hex")),
            ("1-5", tr(lang, "页", "pages")),
            ("m/Esc", tr(lang, "返回面板", "back")),
            ("P", tr(lang, "权限设置", "permissions")),
        ],
        MemoryPage::Scan => vec![
            ("i", tr(lang, "数值", "value")),
            ("Enter", tr(lang, "扫描", "scan")),
            ("u", tr(lang, "未知", "unknown")),
            ("n", tr(lang, "再次", "next")),
            ("P", tr(lang, "权限", "permissions")),
            ("R", tr(lang, "重试", "retry")),
        ],
        MemoryPage::Results => vec![
            ("a", tr(lang, "加入表", "add")),
            ("e", tr(lang, "改值", "edit")),
            ("n", tr(lang, "再次扫描", "next scan")),
            ("p", tr(lang, "过滤", "filter")),
            ("v", tr(lang, "Hex", "hex")),
        ],
        MemoryPage::Table => vec![
            ("f", tr(lang, "冻结", "freeze")),
            ("s/l", tr(lang, "保存/加载", "save/load")),
            ("x", tr(lang, "删除", "remove")),
            ("m/Esc", tr(lang, "返回", "back")),
        ],
        MemoryPage::Hex => vec![
            ("g", tr(lang, "跳转", "goto")),
            ("w", tr(lang, "写入", "write")),
            ("r", tr(lang, "刷新", "refresh")),
            ("PgUp/PgDn", tr(lang, "翻页", "page")),
        ],
    };
    let mut spans = Vec::new();
    for (index, (key, text)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", theme.muted_style()));
        }
        spans.push(Span::styled(
            format!(" {key} "),
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(format!(" {text}"), theme.muted_style()));
    }
    let _ = area;
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn input_label(kind: MemoryInputKind, lang: Lang) -> &'static str {
    match (kind, lang) {
        (MemoryInputKind::ScanValue, Lang::Zh) => "扫描数值",
        (MemoryInputKind::ScanValue, Lang::En) => "Scan value",
        (MemoryInputKind::MapFilter, Lang::Zh) => "映射过滤",
        (MemoryInputKind::MapFilter, Lang::En) => "Map filter",
        (MemoryInputKind::Address, Lang::Zh) => "地址",
        (MemoryInputKind::Address, Lang::En) => "Address",
        (MemoryInputKind::WriteHex, Lang::Zh) => "写入字节",
        (MemoryInputKind::WriteHex, Lang::En) => "Write hex",
        (MemoryInputKind::EntryValue, Lang::Zh) => "修改值",
        (MemoryInputKind::EntryValue, Lang::En) => "Edit value",
        (MemoryInputKind::EntryDescription, Lang::Zh) => "说明",
        (MemoryInputKind::EntryDescription, Lang::En) => "Description",
    }
}

fn centered_start(selected: usize, len: usize, visible: usize) -> usize {
    if len <= visible {
        return 0;
    }
    selected
        .saturating_sub(visible / 2)
        .min(len.saturating_sub(visible))
}
