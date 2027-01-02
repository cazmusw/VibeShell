//! Windows 11 (22H2+) Fluent palette and generated GTK4 stylesheet.

use crate::model::{Accent, Settings, ThemeMode};
use gtk::glib::prelude::ObjectExt;

#[derive(Clone)]
pub struct Palette {
    pub dark: bool,
    pub accent: (u8, u8, u8),
    pub window: String,
    pub sidebar: String,
    pub page_header: String,
    pub page_header_border: String,
    pub content_border: String,
    pub surface: String,
    pub surface_alt: String,
    pub text: String,
    pub secondary: String,
    pub border: String,
    pub border_strong: String,
    pub hover: String,
    pub row_hover: String,
    pub selected: String,
    pub nav_selected: String,
    pub row_selected: String,
    pub scroll: String,
    pub accent_bg: String,
    pub accent_text: String,
    pub accent_bar: String,
    pub accent_plain: String,
    /// Heat levels 1..=4 (dark level 1 is also the minimum tint).
    pub heat: [String; 4],
    pub graph_bg: String,
    pub graph_grid: String,
    pub graph_line: String,
    pub green: String,
    pub red: String,
    pub amber: String,
    pub dialog_bg: String,
    pub dialog_bg_alt: String,
    pub dialog_btn: String,
    pub dialog_btn_hover: String,
}

fn hex((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let c = |x: u8, y: u8| (x as f64 * (1.0 - t) + y as f64 * t).round() as u8;
    (c(a.0, b.0), c(a.1, b.1), c(a.2, b.2))
}

impl Palette {
    pub fn from(settings: &Settings) -> Self {
        let dark = match settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => gtk::Settings::default()
                .map(|s| s.property::<bool>("gtk-application-prefer-dark-theme"))
                .unwrap_or(false),
        };
        let accent = if dark {
            settings.accent.dark_rgb()
        } else {
            settings.accent.rgb()
        };
        let accent_hex = hex(accent);
        let accent_bg = if dark { hex(accent) } else { hex(accent) };
        let accent_text = if dark { "#0a0a0a".into() } else { "#ffffff".into() };
        if dark {
            Self {
                dark,
                accent,
                window: "#1a2030".into(),
                sidebar: "#1a2030".into(),
                page_header: "#232732".into(),
                page_header_border: "#363844".into(),
                content_border: "#2b303c".into(),
                surface: "#191919".into(),
                surface_alt: "#1f1f1f".into(),
                text: "#ffffff".into(),
                secondary: "#a6a6a6".into(),
                border: "#2d2d2d".into(),
                border_strong: "#3c3c3c".into(),
                hover: "#272c38".into(),
                row_hover: "#232323".into(),
                selected: "#2c313d".into(),
                nav_selected: "#2d323e".into(),
                row_selected: "#2d2d2d".into(),
                scroll: "#5a5a5a".into(),
                accent_bg,
                accent_text,
                accent_bar: accent_hex.clone(),
                accent_plain: accent_hex.clone(),
                heat: [
                    "#122134".into(),
                    "#0b2d5b".into(),
                    "#023a84".into(),
                    "#0b5fc4".into(),
                ],
                graph_bg: "#454545".into(),
                graph_grid: "#2c2c2c".into(),
                graph_line: accent_hex,
                green: "#6ccb5f".into(),
                red: "#ff99a4".into(),
                amber: "#fde300".into(),
                dialog_bg: "#2b2b2b".into(),
                dialog_bg_alt: "#202020".into(),
                dialog_btn: "#2d2d2d".into(),
                dialog_btn_hover: "#3a3a3a".into(),
            }
        } else {
            Self {
                dark,
                accent,
                window: "#f4f3f1".into(),
                sidebar: "#f4f3f1".into(),
                page_header: "#faf9f7".into(),
                page_header_border: "#ecebe9".into(),
                content_border: "#e6e5e3".into(),
                surface: "#ffffff".into(),
                surface_alt: "#f9f9f9".into(),
                text: "#1a1a1a".into(),
                secondary: "#5c5c5c".into(),
                border: "#eaeaea".into(),
                border_strong: "#d6d6d6".into(),
                hover: "#ececec".into(),
                row_hover: "#f4f4f4".into(),
                selected: "#e8e7e5".into(),
                nav_selected: "#e9e7e4".into(),
                row_selected: "#ececec".into(),
                scroll: "#c2c2c2".into(),
                accent_bg,
                accent_text,
                accent_bar: if settings.accent == Accent::Blue {
                    "#0067c0".into()
                } else {
                    accent_hex.clone()
                },
                accent_plain: if settings.accent == Accent::Blue {
                    "#005fb8".into()
                } else {
                    accent_hex.clone()
                },
                heat: [
                    "#c6ebfe".into(),
                    "#82d3fe".into(),
                    "#58c5fd".into(),
                    "#2b9ee6".into(),
                ],
                graph_bg: "#ececec".into(),
                graph_grid: "#cfcfcf".into(),
                graph_line: accent_hex.clone(),
                green: "#0f7b0f".into(),
                red: "#c42b1c".into(),
                amber: "#9d5d00".into(),
                dialog_bg: "#f9f9f9".into(),
                dialog_bg_alt: "#f3f3f3".into(),
                dialog_btn: "#fbfbfb".into(),
                dialog_btn_hover: "#f0f0f0".into(),
            }
        }
    }

    pub fn accent_hover(&self) -> String {
        let (r, g, b) = if self.dark {
            mix(self.accent, (255, 255, 255), 0.12)
        } else {
            mix(self.accent, (0, 0, 0), 0.10)
        };
        hex((r, g, b))
    }

    pub fn css(&self, _transparency: bool) -> String {
        let p = self;
        format!(
            r#"
window.win11 {{
    background-color: {win};
    color: {text};
    font-family: "Segoe UI Variable Text", "Segoe UI", "Noto Sans", "DejaVu Sans", sans-serif;
    font-size: 13px;
    border-radius: 8px;
}}
headerbar {{
    background-color: {win};
    background-image: none;
    color: {text};
    min-height: 40px;
    padding: 0 0 0 4px;
    border: none;
    box-shadow: none;
}}
headerbar windowcontrols {{
    margin: 0;
    padding: 0;
}}
headerbar windowcontrols button {{
    min-width: 46px;
    min-height: 40px;
    padding: 0;
    margin: 0;
    border-radius: 0;
    border: none;
    background: transparent;
    background-image: none;
    color: {text};
    box-shadow: none;
}}
headerbar windowcontrols button:hover {{
    background-color: {hover};
}}
headerbar windowcontrols button.close:hover {{
    background-color: #c42b1c;
    color: #ffffff;
}}
.title-hamburger {{
    background: transparent;
    border: none;
    box-shadow: none;
    min-width: 32px;
    min-height: 32px;
    padding: 6px;
    border-radius: 4px;
    color: {text};
}}
.title-hamburger:hover {{ background-color: {hover}; }}
.app-title {{
    font-size: 13px;
    font-weight: 400;
    color: {text};
}}
.nav-pane {{
    background-color: {sidebar};
    padding: 0;
}}
.nav-pane.nav-compact {{ padding: 0; }}
.nav-pane.nav-expanded {{ padding: 0; }}
.nav-item {{
    background: transparent;
    color: {text};
    border: none;
    box-shadow: none;
    border-radius: 4px;
    padding: 0;
    min-height: 36px;
    min-width: 0;
    outline: none;
}}
.nav-item:hover {{ background-color: {hover}; }}
.nav-item.active {{ background-color: {nav_selected}; }}
.nav-item:checked {{ background-color: {nav_selected}; }}
.nav-item:active {{ background-color: {selected}; }}
.win11 .nav-icon {{ color: {text}; }}
.nav-indicator {{
    min-width: 3px;
    min-height: 16px;
    border-radius: 1px;
    background-color: transparent;
}}
.nav-indicator.active {{ background-color: {accent_bar}; }}
.nav-label {{ font-size: 13px; color: {text}; }}
.content-pane {{
    background-color: {page_header};
    border-top: 1px solid {content_border};
    border-left: 1px solid {content_border};
    border-top-left-radius: 8px;
}}
.page-header-bar {{
    background-color: {page_header};
    border-bottom: 1px solid {page_header_border};
    min-height: 48px;
    padding: 0 10px 0 18px;
}}
.page-title {{
    font-size: 16px;
    font-weight: 600;
    color: {text};
}}
.cmd-flat {{
    background: transparent;
    border: none;
    box-shadow: none;
    border-radius: 4px;
    padding: 4px 8px;
    min-height: 32px;
    color: {text};
}}
.cmd-flat:hover {{ background-color: {hover}; }}
.cmd-flat:active {{ background-color: {selected}; }}
.cmd-flat:checked {{ background-color: {selected}; }}
.cmd-flat:disabled {{ color: {secondary}; }}
.cmd-flat:disabled label {{ color: {secondary}; }}
.cmd-flat:disabled .nav-icon {{ color: {secondary}; }}
.cmd-label {{ font-size: 13px; color: {text}; }}
.cmd-flat:disabled .cmd-label {{ color: {secondary}; }}
.cmd-split {{ background: transparent; padding: 0; }}
.cmd-sep {{
    background-color: {border_strong};
    min-width: 1px;
    min-height: 20px;
    margin: 0 6px;
}}
.search-entry {{
    background-color: {surface};
    color: {text};
    border: 1px solid {border_strong};
    border-bottom: 1px solid {secondary};
    border-radius: 4px;
    padding: 3px 8px;
    min-height: 28px;
    font-size: 13px;
    min-width: 150px;
    box-shadow: none;
}}
.search-entry:focus {{
    border-bottom-color: {accent_bar};
}}
.page-body {{ background-color: {surface}; }}
.table-root {{ background-color: {surface}; }}
.table-header {{
    background-color: {surface};
    border-bottom: 1px solid {border};
    min-height: 47px;
}}
.col-header {{
    background: transparent;
    background-image: none;
    color: {text};
    border: none;
    border-radius: 0;
    box-shadow: none;
    outline: none;
    padding: 0;
    min-height: 47px;
    min-width: 0;
}}
.col-header:focus {{ outline: none; box-shadow: none; }}
.col-header:hover {{ background-color: {row_hover}; }}
.col-header-cell {{
    background-color: {surface};
    border-right: 1px solid {border};
    border-bottom: 1px solid {border};
}}
.col-header-cell:hover {{ background-color: {row_hover}; }}
.col-header-cell.sorted {{ background-color: {nav_selected}; }}
.col-resize {{ background: transparent; min-width: 7px; }}
.col-resize:hover {{ background-color: {accent_bar}; }}
.agg-value {{ font-size: 18px; font-weight: 600; color: {text}; }}
.col-title {{ font-size: 12px; color: {secondary}; }}
.sort-chevron {{ font-size: 10px; color: {secondary}; }}
listview.win-table {{
    background-color: {surface};
    color: {text};
}}
listview.win-table > row {{
    background-color: transparent;
    padding: 0;
    margin: 0;
    border: none;
    border-radius: 0;
    min-height: 0;
}}
listview.win-table > row:selected,
listview.win-table > row:selected:focus {{
    background-color: {row_selected};
}}
listview.win-table > row:selected .win-cell {{
    background-image: linear-gradient({sel_overlay}, {sel_overlay});
}}
.win-row {{
    background-color: transparent;
    min-height: 28px;
    padding: 0;
    margin: 0;
    border-radius: 0;
}}
.win-row:hover {{ background-color: {row_hover}; }}
.win-row.section-row {{ background-color: {surface}; }}
.win-row.section-row:hover {{ background-color: {surface}; }}
.win-row.section-row .win-cell label {{ font-weight: 400; }}
.win-cell {{
    padding: 0 8px;
    min-height: 28px;
    border-radius: 0;
    background-color: transparent;
}}
.win-cell.name-cell {{ padding-left: 16px; }}
.win-cell label {{ font-size: 13px; color: {text}; }}
.win-cell.numeric label {{ font-variant-numeric: tabular-nums; }}
.table-lined .win-cell.name-cell {{ border-right: 1px solid {border}; }}
.win-cell.heat-1 {{ background-color: {h1}; }}
.win-cell.heat-2 {{ background-color: {h2}; }}
.win-cell.heat-3 {{ background-color: {h3}; }}
.win-cell.heat-4 {{ background-color: {h4}; }}
.win-cell.heat-4 label {{ color: #ffffff; }}
.eff-leaf, .win11 .nav-icon.eff-leaf {{ color: {green}; }}
.name-chevron {{ color: {secondary}; }}
.name-icon {{ min-width: 18px; }}
.section-chevron {{ min-width: 16px; }}
.status-bar {{
    border-top: 1px solid {border};
    background-color: {surface};
    padding: 4px 14px;
    min-height: 28px;
    font-size: 12px;
    color: {secondary};
}}
.perf-pane {{ background-color: {surface}; }}
.perf-rail {{
    background-color: {surface};
    padding: 6px 4px;
}}
.perf-right {{ padding: 18px 24px 18px 20px; }}
.perf-cap-row {{ margin-top: 2px; margin-bottom: 4px; }}
.perf-time-row {{ margin-top: 4px; }}
.perf-stats {{ margin-top: 14px; }}
.perf-item {{
    background: transparent;
    border: none;
    box-shadow: none;
    border-radius: 4px;
    padding: 8px 8px;
    min-height: 60px;
    color: {text};
}}
.perf-item:hover {{ background-color: {row_hover}; }}
.perf-item:checked {{
    background-color: {nav_selected};
    box-shadow: inset 3px 0 0 {accent_bar};
}}
.perf-rail-title {{ font-size: 13px; color: {text}; }}
.perf-rail-sub {{ font-size: 11px; color: {secondary}; }}
.perf-title {{ font-size: 24px; font-weight: 400; color: {text}; }}
.perf-model {{ font-size: 13px; color: {secondary}; }}
.perf-sub {{ font-size: 11px; color: {secondary}; }}
.perf-kv-key {{ font-size: 11px; color: {secondary}; }}
.perf-kv-val {{ font-size: 18px; color: {text}; }}
.perf-inline-key {{ font-size: 11px; color: {secondary}; }}
.perf-inline-val {{ font-size: 11px; color: {text}; }}
.legend {{ font-size: 11px; color: {secondary}; }}
.settings-page {{ background-color: {page_header}; }}
.settings-content {{ padding: 30px 40px 40px 46px; }}
.settings-title {{ font-size: 28px; font-weight: 600; color: {text}; }}
.settings-section {{ font-size: 15px; font-weight: 600; color: {text}; }}
.settings-heading {{ font-size: 13px; font-weight: 600; color: {text}; }}
.settings-label {{ font-size: 13px; color: {text}; }}
.settings-page dropdown {{
    background-color: {surface};
    color: {text};
    border: 1px solid {border_strong};
    border-radius: 4px;
    min-height: 32px;
    min-width: 130px;
    padding: 0 4px;
    box-shadow: none;
}}
.settings-page dropdown > button {{
    background: transparent;
    border: none;
    box-shadow: none;
    color: {text};
    padding: 0 6px;
    min-height: 30px;
}}
.settings-page dropdown > button:hover {{ background-color: {hover}; }}
.settings-page dropdown arrow {{ color: {secondary}; }}
.settings-page checkbutton {{ color: {text}; font-size: 13px; padding: 4px 0; }}
.settings-page checkbutton label {{ color: {text}; font-size: 13px; }}
.settings-page checkbutton check {{
    min-width: 20px;
    min-height: 20px;
    border: 1px solid {secondary};
    border-radius: 4px;
    background-color: transparent;
    margin-right: 10px;
}}
.settings-page checkbutton check:checked {{
    background-color: {accent_bar};
    border-color: {accent_bar};
    color: {accent_text};
}}
.settings-page checkbutton check:checked image {{ color: {accent_text}; }}
.settings-reset {{
    background-image: none;
    background-color: {dialog_btn};
    color: {text};
    border: 1px solid {border_strong};
    border-bottom: 2px solid {border_strong};
    border-radius: 4px;
    padding: 4px 16px;
    min-height: 32px;
    font-size: 13px;
    box-shadow: none;
}}
.settings-reset:hover {{ background-color: {dialog_btn_hover}; }}
popover.win-menu-pop {{
    background: transparent;
    border: none;
    box-shadow: none;
    padding: 0;
}}
.win-menu {{
    background-color: {dialog_bg};
    color: {text};
    border: 1px solid {border_strong};
    border-radius: 8px;
    box-shadow: 0 10px 28px rgba(0,0,0,0.28);
    padding: 4px;
}}
.win-menu-item {{
    background: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    border-radius: 4px;
    padding: 6px 12px;
    min-height: 28px;
    color: {text};
    font-size: 13px;
    font-weight: 400;
}}
.win-menu-item:hover {{ background-color: {hover}; }}
.win-menu-item:disabled {{ color: {secondary}; }}
.win-menu-subitem {{
    padding: 2px 12px 2px 26px;
    min-height: 24px;
}}
.win-menu-sep {{
    background-color: {border};
    min-height: 1px;
    margin: 4px 0;
}}
.win-submenu {{ margin-left: 8px; }}
.win-dialog {{
    background-color: {dialog_bg};
    color: {text};
    border: 1px solid {border_strong};
    border-radius: 8px;
    font-family: "Segoe UI Variable Text", "Segoe UI", "Noto Sans", "DejaVu Sans", sans-serif;
    font-size: 13px;
    box-shadow: 0 16px 44px rgba(0,0,0,0.38);
}}
.win-dialog headerbar {{
    background-color: {dialog_bg};
    color: {text};
    min-height: 40px;
    padding: 0 4px 0 12px;
    border: none;
    box-shadow: none;
}}
.win-dialog headerbar button {{
    background: transparent;
    color: {text};
    border: none;
    box-shadow: none;
    border-radius: 4px;
    min-width: 32px;
    min-height: 32px;
}}
.win-dialog headerbar button:hover {{ background-color: {hover}; }}
.win-dialog .dialog-title {{ font-size: 14px; font-weight: 600; color: {text}; }}
.win-dialog .dialog-body {{
    padding: 8px 24px 20px 24px;
    background-color: {dialog_bg};
    color: {text};
}}
.win-dialog .dialog-actions {{
    padding: 14px 24px 16px 24px;
    background-color: {dialog_bg_alt};
    border-top: 1px solid {border};
}}
.win-dialog .dialog-action {{
    background-image: none;
    background-color: {dialog_btn};
    color: {text};
    border: 1px solid {border_strong};
    border-bottom: 2px solid {border_strong};
    border-radius: 4px;
    padding: 4px 18px;
    min-height: 32px;
    min-width: 92px;
    font-size: 13px;
    box-shadow: none;
}}
.win-dialog .dialog-action:hover {{ background-color: {dialog_btn_hover}; }}
.win-dialog .dialog-action.suggested {{
    background-image: none;
    background-color: {accent_bg};
    color: {accent_text};
    border-color: {accent_bg};
}}
.win-dialog .dialog-action.suggested:hover {{ background-color: {accent_hover}; }}
.win-dialog .dialog-action.suggested label {{ color: {accent_text}; }}
.win-dialog .kv-key {{ color: {secondary}; font-size: 12px; }}
.win-dialog .kv-val {{ color: {text}; font-size: 12px; font-weight: 500; }}
.win-dialog .search-entry {{
    background-color: {surface};
    color: {text};
    border: 1px solid {border_strong};
    border-bottom: 1px solid {secondary};
    border-radius: 4px;
    padding: 4px 10px;
    min-height: 30px;
}}
.win-dialog entry {{
    background-color: {surface};
    color: {text};
    border: 1px solid {border_strong};
    border-bottom: 1px solid {secondary};
    border-radius: 4px;
    padding: 4px 10px;
    min-height: 30px;
}}
.win-dialog .dlg-check {{
    background: transparent;
    color: {text};
    padding: 4px 0;
}}
.win-dialog .dlg-check check {{
    min-width: 20px;
    min-height: 20px;
    border: 1px solid {secondary};
    border-radius: 4px;
    background-color: transparent;
    margin-right: 10px;
}}
.win-dialog .dlg-check check:checked {{
    background-color: {accent_bar};
    border-color: {accent_bar};
    color: {accent_text};
}}
.win-dialog .dlg-check check:checked image {{ color: {accent_text}; }}
.win-dialog .dlg-check label {{ color: {text}; font-size: 13px; }}
.win-dialog .dlg-list {{
    background-color: {surface};
    border: 1px solid {border};
    border-radius: 4px;
    padding: 8px 10px;
}}
.win-dialog .dlg-hint {{ color: {secondary}; font-size: 12px; }}
.win-dialog notebook {{ background: transparent; }}
.win-dialog notebook header {{ background: transparent; border-bottom: 1px solid {border}; }}
.win-dialog notebook tab {{
    padding: 6px 12px;
    color: {secondary};
    border: none;
    background: transparent;
    box-shadow: none;
}}
.win-dialog notebook tab:checked {{
    color: {text};
    box-shadow: inset 0 -2px 0 {accent_bar};
}}
.win11 scrollbar {{ background: transparent; border: none; }}
.win11 scrollbar trough {{ background: transparent; border: none; }}
.win11 scrollbar slider {{
    background-color: {scroll};
    min-width: 6px;
    min-height: 6px;
    border-radius: 3px;
    border: 2px solid transparent;
    background-clip: content-box;
}}
.win11 scrollbar button {{ min-width: 0; min-height: 0; opacity: 0; }}
.muted {{ color: {secondary}; }}
.good {{ color: {green}; }}
.bad {{ color: {red}; }}
.warn {{ color: {amber}; }}
"#,
            win = p.window,
            text = p.text,
            sidebar = p.sidebar,
            page_header = p.page_header,
            page_header_border = p.page_header_border,
            content_border = p.content_border,
            surface = p.surface,
            secondary = p.secondary,
            border = p.border,
            border_strong = p.border_strong,
            hover = p.hover,
            row_hover = p.row_hover,
            selected = p.selected,
            nav_selected = p.nav_selected,
            row_selected = p.row_selected,
            scroll = p.scroll,
            accent_bar = p.accent_bar,
            accent_bg = p.accent_bg,
            accent_text = p.accent_text,
            accent_hover = p.accent_hover(),
            h1 = p.heat[0],
            h2 = p.heat[1],
            h3 = p.heat[2],
            h4 = p.heat[3],
            green = p.green,
            red = p.red,
            amber = p.amber,
            dialog_bg = p.dialog_bg,
            dialog_bg_alt = p.dialog_bg_alt,
            dialog_btn = p.dialog_btn,
            dialog_btn_hover = p.dialog_btn_hover,
            sel_overlay = if p.dark { "rgba(255,255,255,0.075)" } else { "rgba(0,0,0,0.075)" },
        )
    }
}
