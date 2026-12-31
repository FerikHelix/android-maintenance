//! Centralized semantic ANSI/256-color theme for the TUI.

use ratatui::style::{Color, Modifier, Style};

/// Semantic styles shared by every widget.
///
/// Every color is either an ANSI named color or a 256-color index; truecolor
/// RGB values are intentionally never used so the UI works over SSH and in
/// terminals with limited color support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub accent: Style,
    pub title: Style,
    pub text: Style,
    pub muted: Style,
    pub border: Style,
    pub border_focus: Style,
    pub selection: Style,
    pub success: Style,
    pub warning: Style,
    pub error: Style,
    pub info: Style,
    pub key: Style,
    pub badge_success: Style,
    pub badge_failure: Style,
    pub badge_info: Style,
    pub badge_user: Style,
    pub badge_system: Style,
    pub badge_restorable: Style,
    pub badge_will: Style,
    pub badge_already: Style,
    pub badge_not_present: Style,
    pub badge_unavailable: Style,
    pub dialog_border: Style,
}

impl Theme {
    /// The single built-in semantic theme.
    pub const fn default_theme() -> Self {
        Self {
            accent: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            title: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            text: Style::new(),
            muted: Style::new().fg(Color::DarkGray),
            border: Style::new().fg(Color::Indexed(240)),
            border_focus: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            selection: Style::new()
                .fg(Color::White)
                .bg(Color::Blue)
                .add_modifier(Modifier::BOLD),
            success: Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
            warning: Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            error: Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
            info: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            key: Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            badge_success: Style::new().fg(Color::Black).bg(Color::Green),
            badge_failure: Style::new().fg(Color::White).bg(Color::Red),
            badge_info: Style::new().fg(Color::Black).bg(Color::Cyan),
            badge_user: Style::new().fg(Color::Black).bg(Color::Cyan),
            badge_system: Style::new().fg(Color::Black).bg(Color::Yellow),
            badge_restorable: Style::new().fg(Color::Black).bg(Color::Green),
            badge_will: Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
            badge_already: Style::new().fg(Color::Yellow),
            badge_not_present: Style::new().fg(Color::DarkGray),
            badge_unavailable: Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
            dialog_border: Style::new()
                .fg(Color::Indexed(39))
                .add_modifier(Modifier::BOLD),
        }
    }

    /// Every foreground/background color defined by the theme.
    pub fn colors(&self) -> Vec<Color> {
        let styles = [
            self.accent,
            self.title,
            self.text,
            self.muted,
            self.border,
            self.border_focus,
            self.selection,
            self.success,
            self.warning,
            self.error,
            self.info,
            self.key,
            self.badge_success,
            self.badge_failure,
            self.badge_info,
            self.badge_user,
            self.badge_system,
            self.badge_restorable,
            self.badge_will,
            self.badge_already,
            self.badge_not_present,
            self.badge_unavailable,
            self.dialog_border,
        ];
        let mut colors = Vec::new();
        for style in styles {
            if let Some(fg) = style.fg {
                colors.push(fg);
            }
            if let Some(bg) = style.bg {
                colors.push(bg);
            }
        }
        colors
    }
}

/// Returns the active semantic theme.
pub fn theme() -> Theme {
    Theme::default_theme()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_uses_only_ansi_or_indexed_colors() {
        let theme = theme();
        let colors = theme.colors();
        assert!(!colors.is_empty());
        for color in &colors {
            assert!(
                !matches!(color, Color::Rgb(_, _, _)),
                "theme must not require truecolor: {color:?}"
            );
        }
        assert!(colors.contains(&Color::Cyan));
        assert!(colors.contains(&Color::Indexed(240)));
    }

    #[test]
    fn theme_roles_are_distinct_and_usable() {
        let theme = theme();
        assert_ne!(theme.success, theme.error);
        assert_ne!(theme.success, theme.warning);
        assert_ne!(theme.warning, theme.error);
        assert_ne!(theme.border, theme.border_focus);
        assert_ne!(theme.selection, theme.text);
        assert_ne!(theme.muted, theme.text);
        assert!(theme.border_focus.add_modifier.contains(Modifier::BOLD));
        assert!(theme.selection.add_modifier.contains(Modifier::BOLD));
    }
}
