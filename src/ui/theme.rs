//! Colour palette for dark and light terminals.

use ratatui::style::{Color, Modifier, Style};

use crate::app::ToastLevel;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub error: Color,
    pub info: Color,
    pub muted: Color,
    pub text: Color,
    pub border: Color,
    pub selected_bg: Color,
    pub selected_fg: Color,
    pub watch_bg: Color,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                accent: Color::Rgb(86, 182, 255),
                ok: Color::Rgb(86, 211, 141),
                warn: Color::Rgb(240, 196, 92),
                error: Color::Rgb(255, 107, 129),
                info: Color::Rgb(147, 179, 255),
                muted: Color::Rgb(120, 132, 146),
                text: Color::Rgb(226, 232, 240),
                border: Color::Rgb(58, 70, 82),
                selected_bg: Color::Rgb(36, 58, 76),
                selected_fg: Color::Rgb(255, 255, 255),
                watch_bg: Color::Rgb(63, 52, 25),
            }
        } else {
            Self {
                dark,
                accent: Color::Rgb(26, 103, 171),
                ok: Color::Rgb(24, 121, 72),
                warn: Color::Rgb(161, 98, 7),
                error: Color::Rgb(185, 28, 28),
                info: Color::Rgb(30, 64, 175),
                muted: Color::Rgb(95, 99, 104),
                text: Color::Rgb(31, 41, 55),
                border: Color::Rgb(189, 195, 199),
                selected_bg: Color::Rgb(209, 231, 246),
                selected_fg: Color::Rgb(17, 24, 39),
                watch_bg: Color::Rgb(254, 243, 199),
            }
        }
    }

    pub fn text_style(&self) -> Style {
        Style::new().fg(self.text)
    }

    pub fn muted_style(&self) -> Style {
        Style::new().fg(self.muted)
    }

    pub fn accent_style(&self) -> Style {
        Style::new().fg(self.accent).add_modifier(Modifier::BOLD)
    }

    pub fn title_style(&self) -> Style {
        Style::new().fg(self.accent).add_modifier(Modifier::BOLD)
    }

    pub fn border_style(&self) -> Style {
        Style::new().fg(self.border)
    }

    pub fn selected_style(&self) -> Style {
        Style::new().fg(self.selected_fg).bg(self.selected_bg)
    }

    /// Persistent highlight for the process pinned with w.
    pub fn watched_style(&self) -> Style {
        let fg = if self.dark {
            Color::Rgb(255, 214, 102)
        } else {
            Color::Rgb(120, 70, 0)
        };
        Style::new()
            .fg(fg)
            .bg(self.watch_bg)
            .add_modifier(Modifier::BOLD)
    }

    pub fn ok_style(&self) -> Style {
        Style::new().fg(self.ok)
    }

    pub fn warn_style(&self) -> Style {
        Style::new().fg(self.warn)
    }

    pub fn error_style(&self) -> Style {
        Style::new().fg(self.error)
    }

    pub fn info_style(&self) -> Style {
        Style::new().fg(self.info)
    }

    /// Green / yellow / red thresholds used by gauges and bars.
    pub fn level(&self, percent: f32) -> Color {
        let percent = if percent.is_finite() { percent } else { 0.0 };
        if percent < 70.0 {
            self.ok
        } else if percent < 90.0 {
            self.warn
        } else {
            self.error
        }
    }

    /// Temperature thresholds (air/liquid cooled CPU friendly).
    pub fn temperature(&self, celsius: f32) -> Color {
        if celsius < 65.0 {
            self.ok
        } else if celsius < 80.0 {
            self.warn
        } else {
            self.error
        }
    }

    pub fn toast_color(&self, level: ToastLevel) -> Color {
        match level {
            ToastLevel::Info => self.accent,
            ToastLevel::Warn => self.warn,
            ToastLevel::Error => self.error,
        }
    }

    pub fn status_color(&self, state: &str) -> Color {
        match state {
            "active" | "running" | "up" => self.ok,
            "failed" | "error" => self.error,
            "inactive" | "dead" | "down" => self.muted,
            "activating" | "reloading" => self.warn,
            _ => self.info,
        }
    }
}
