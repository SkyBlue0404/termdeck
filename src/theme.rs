//! Theme selection and the generated CSS.

use std::rc::Rc;

use adw::prelude::*;

use crate::*;

pub(crate) fn set_theme(state: &Rc<AppState>, theme: &str) {
    state.config.borrow_mut().theme = theme.to_string();
    config::save(&state.config.borrow().clone());
    apply_theme(state);
}

pub(crate) fn apply_theme(state: &Rc<AppState>) {
    let theme = state.config.borrow().theme.clone();
    let manager = adw::StyleManager::default();
    match theme.as_str() {
        "tech" | "dark" => manager.set_color_scheme(adw::ColorScheme::ForceDark),
        _ => manager.set_color_scheme(adw::ColorScheme::Default),
    }
    for class in ["theme-simple", "theme-tech", "theme-dark"] {
        state.window.remove_css_class(class);
    }
    state.window.add_css_class(&format!("theme-{theme}"));
    apply_styles(state);
}

pub(crate) fn apply_styles(state: &Rc<AppState>) {
    let scale = state.config.borrow().scale_percent;
    apply_css(state, scale);
}

pub(crate) fn apply_css(state: &Rc<AppState>, scale_percent: f64) {
    let s = (scale_percent.clamp(50.0, 150.0)) / 100.0;
    let css = format!(
        ".termdeck {{ font-size: {ft}px; }}\
         .termdeck headerbar {{ font-size: {ft}px; }}\
         .termdeck headerbar button {{ min-height: {bh}px; min-width: {bw}px; }}\
         .termdeck headerbar image {{ -gtk-icon-size: {ip}px; }}\
         .termdeck tabbar {{ font-size: {ft}px; }}\
         .pane-toolbar {{ padding: {tp}px 10px; background: alpha(currentColor, 0.035); border-bottom: 1px solid alpha(currentColor, 0.06); }}\
         .pane-toolbar button {{ min-height: {bh}px; min-width: {bw}px; padding: {bp}px 6px; }}\
         .server-chip {{ font-weight: 600; font-size: {ft}px; border-radius: 999px; }}\
         .pane-head {{ padding: {ph}px 8px; background: alpha(currentColor, 0.04); border-bottom: 1px solid alpha(currentColor, 0.05); }}\
         .drop-target {{ outline: 2px solid alpha(currentColor, 0.45); outline-offset: -2px; }}\
         .drop-hover {{ background: alpha(currentColor, 0.22); outline: 2px solid alpha(currentColor, 0.6); outline-offset: -2px; border-radius: 7px; }}\
         .pane-title {{ font-size: {pt}px; opacity: 0.75; }}\
         .dock-head {{ padding: {rp}px 10px; background: alpha(currentColor, 0.035); }}\
         .dock-actions {{ padding: 0 8px {ap}px 8px; background: transparent; }}\
         .dock-actions button {{ min-height: {bh}px; padding: {bp}px 6px; }}\
         .file-row {{ padding: {rp}px 12px; min-height: {rh}px; }}\
         .file-icon {{ -gtk-icon-size: {ip}px; }}\
         .file-label {{ font-size: {ft}px; }}\
         .preset-bar {{ background: alpha(currentColor, 0.03); border-top: 1px solid alpha(currentColor, 0.06); }}\
         .preset-button {{ font-size: {ft}px; min-height: {bh}px; padding: {bp}px 12px; border-radius: 999px; }}\
         list.navigation-sidebar {{ background: transparent; }}\
         .settings-card {{ background: alpha(currentColor, 0.035); border: 1px solid alpha(currentColor, 0.08); border-radius: 10px; padding: 12px; }}\
         .field-label {{ opacity: 0.65; font-size: 0.9em; }}\
         .preview-row {{ background: alpha(currentColor, 0.045); border-radius: 8px; margin: 2px 4px; }}\
         .preview-title {{ font-weight: 600; }}\
         .settings-button {{ background: alpha(currentColor, 0.08); border: 1px solid alpha(currentColor, 0.14); border-radius: 8px; padding: 4px 12px; min-height: 24px; }}\
         button.compact {{ min-width: 20px; min-height: 20px; padding: 0 1px; border-radius: 6px; }}\
         button.compact image {{ -gtk-icon-size: 13px; }}\
         list.navigation-sidebar row {{ border-radius: 7px; margin: 1px 6px; }}",
        tp = (2.0 * s).round(),
        bh = (26.0 * s).round(),
        bw = (26.0 * s).round(),
        bp = (2.0 * s).round(),
        ph = (2.0 * s).round(),
        pt = (11.0 * s).round(),
        rp = (6.0 * s).round(),
        ap = (3.0 * s).round(),
        ip = (16.0 * s).round(),
        rh = (26.0 * s).round(),
        ft = (13.0 * s).round(),
    );
    let theme_name = state.config.borrow().theme.clone();
    let theme = theme_name.as_str();
    let extra = match theme {
        "tech" => {
            ".termdeck.theme-tech .pane-toolbar, .termdeck.theme-tech .dock-head { background: #0d2038; border-color: #1b4a63; color: #8ff2e4; }\
             .termdeck.theme-tech .dock-actions { background: transparent; }\
             .termdeck.theme-tech .pane-head { background: #0a1b2e; border-color: #1b4a63; }\
             .termdeck.theme-tech .preset-bar { background: #0a1a2b; border-top: 1px solid #1b4a63; }\
             .termdeck.theme-tech .file-label { color: #d6ecff; }\
             .termdeck.theme-tech button.pill { background: #123a4a; color: #6ff7e4; border: 1px solid #1dd6c0; }\
             .termdeck.theme-tech .preset-button { background: #102d3a; color: #8ff7ea; }\
             .termdeck.theme-tech headerbar { background: #060d16; }\
             .termdeck.theme-tech list.navigation-sidebar row:hover { background: rgba(47, 216, 196, 0.12); }"
        }
        "dark" => {
            ".termdeck.theme-dark .pane-toolbar, .termdeck.theme-dark .dock-head { background: alpha(white, 0.035); }\
             .termdeck.theme-dark .pane-head { background: alpha(white, 0.04); }\
             .termdeck.theme-dark .preset-bar { background: alpha(white, 0.03); }"
        }
        _ => "",
    };
    state.ui_provider.load_from_string(&(css + extra));
    state.dock_paned.set_position((340.0 * s).round() as i32);
}
