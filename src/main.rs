//! TermDeck — a terminal-first remote workspace.
//!
//! Saved servers sit at the top; the terminal fills the middle; preset
//! command buttons run underneath. The left dock shows the local folder and,
//! once an SSH session is up, the remote folder on the same connection.

mod config;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::mpsc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use vte4::prelude::*;

use config::{Config, Group, Preset, Server};

#[derive(Clone)]
enum Kind {
    Local,
    Ssh { control: String, dest: String },
    Telnet,
    Serial,
    Rdp(String),
    Vnc(String),
}

#[derive(Clone)]
struct SessionSpec {
    title: String,
    argv: Vec<String>,
    env: Vec<String>,
    kind: Kind,
    cwd: Option<String>,
}

fn control_path(dest: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    dest.hash(&mut hasher);
    std::env::temp_dir()
        .join(format!("termdeck-{:x}", hasher.finish()))
        .to_string_lossy()
        .to_string()
}

impl SessionSpec {
    fn local() -> Self {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        Self {
            title: "本地".into(),
            argv: vec![shell],
            kind: Kind::Local,
            env: Vec::new(),
            cwd: glib::home_dir().to_str().map(str::to_owned),
        }
    }

    fn parse(line: &str) -> Self {
        let line = line.trim();
        if line.is_empty() {
            return Self::local();
        }
        let mut words = line.split_whitespace();
        let first = words.next().unwrap_or_default();
        let rest: Vec<&str> = words.collect();
        match first {
            "local" | "shell" => Self::local(),
            "ssh" => {
                let dest = rest.last().copied().unwrap_or("localhost").to_string();
                let control = control_path(&dest);
                let mut argv: Vec<String> = vec![
                    "ssh".into(),
                    "-o".into(),
                    "ControlMaster=auto".into(),
                    "-o".into(),
                    format!("ControlPath={control}"),
                    "-o".into(),
                    "ControlPersist=600".into(),
                ];
                argv.extend(rest.iter().map(|word| (*word).to_string()));
                Self {
                    title: dest.clone(),
                    argv,
                    kind: Kind::Ssh { control, dest },
                    env: Vec::new(),
                    cwd: None,
                }
            }
            "telnet" => {
                let argv: Vec<String> = ["telnet"]
                    .iter()
                    .chain(rest.iter())
                    .map(|word| (*word).to_string())
                    .collect();
                let title = rest.first().copied().unwrap_or("telnet").to_string();
                Self {
                    title,
                    argv,
                    kind: Kind::Telnet,
                    env: Vec::new(),
                    cwd: None,
                }
            }
            "serial" | "picocom" => {
                let device = rest.first().copied().unwrap_or("/dev/ttyUSB0");
                let baud = rest.get(1).copied().unwrap_or("115200");
                Self {
                    title: device.to_string(),
                    argv: vec!["picocom".into(), "-b".into(), baud.into(), device.into()],
                    kind: Kind::Serial,
                    env: Vec::new(),
                    cwd: None,
                }
            }
            "rdp" => {
                let host = rest.first().copied().unwrap_or("localhost").to_string();
                Self {
                    title: host.clone(),
                    argv: Vec::new(),
                    kind: Kind::Rdp(host),
                    env: Vec::new(),
                    cwd: None,
                }
            }
            "vnc" => {
                let host = rest.first().copied().unwrap_or("localhost").to_string();
                Self {
                    title: host.clone(),
                    argv: Vec::new(),
                    kind: Kind::Vnc(host),
                    env: Vec::new(),
                    cwd: None,
                }
            }
            _ => {
                let dest = line.to_string();
                let control = control_path(&dest);
                Self {
                    title: first.to_string(),
                    argv: vec![
                        "ssh".into(),
                        "-o".into(),
                        "ControlMaster=auto".into(),
                        "-o".into(),
                        format!("ControlPath={control}"),
                        "-o".into(),
                        "ControlPersist=600".into(),
                        dest.clone(),
                    ],
                    kind: Kind::Ssh { control, dest },
                    env: Vec::new(),
                    cwd: None,
                }
            }
        }
    }
}

struct AppState {
    window: adw::ApplicationWindow,
    tabs: adw::TabView,
    active: RefCell<Option<Rc<TerminalPane>>>,
    config: RefCell<Config>,
    servers_row: gtk::Box,
    preset_row: gtk::Box,
    group_dd: gtk::DropDown,
    local_list: gtk::ListBox,
    remote_list: gtk::ListBox,
    local_path: gtk::Label,
    remote_path: gtk::Label,
    local_cwd: RefCell<String>,
    remote_cwd: RefCell<String>,
    follow: Rc<Cell<bool>>,
    transfer_tx: mpsc::Sender<String>,
    ui_provider: gtk::CssProvider,
    selected_remote: RefCell<HashSet<String>>,
    select_all_remote: gtk::Button,
    select_all_local: gtk::Button,
    download_sel: gtk::Button,
    delete_sel: gtk::Button,
    copy_sel: gtk::Button,
    cut_sel: gtk::Button,
    paste_sel: gtk::Button,
    local_upload_sel: gtk::Button,
    local_delete_sel: gtk::Button,
    local_copy_sel: gtk::Button,
    local_cut_sel: gtk::Button,
    local_paste_sel: gtk::Button,
    local_selected: RefCell<HashSet<String>>,
    local_clipboard: RefCell<Option<(Vec<String>, bool)>>,
    clipboard: RefCell<Option<(Vec<String>, bool)>>,
    row_paths: RefCell<HashMap<usize, String>>,
    remote_checks: RefCell<HashMap<usize, gtk::CheckButton>>,
    local_row_paths: RefCell<HashMap<usize, String>>,
    local_checks: RefCell<HashMap<usize, gtk::CheckButton>>,
    remote_anchor: Cell<i32>,
    local_anchor: Cell<i32>,
    panes: RefCell<HashMap<usize, Weak<TerminalPane>>>,
    dock_paned: gtk::Paned,
}

struct TerminalPane {
    root: gtk::Box,
    terminal: vte4::Terminal,
    spec: SessionSpec,
    pid: Rc<Cell<Option<glib::Pid>>>,
    /// (control path, destination) when a manual `ssh` runs in this shell.
    manual: RefCell<Option<(String, String)>>,
    name: Rc<RefCell<String>>,
    name_label: gtk::Label,
}

impl TerminalPane {
    fn new(spec: SessionSpec, state: &Rc<AppState>) -> Rc<Self> {
        let terminal = vte4::Terminal::new();
        terminal.set_hexpand(true);
        terminal.set_vexpand(true);
        terminal.set_scrollback_lines(10_000);
        terminal.set_cursor_blink_mode(vte4::CursorBlinkMode::On);

        let scroller = gtk::ScrolledWindow::builder()
            .child(&terminal)
            .hexpand(true)
            .vexpand(true)
            .build();
        let title_text = Rc::new(RefCell::new(spec.title.clone()));
        let pane_title = gtk::Label::new(Some(&spec.title));
        pane_title.add_css_class("pane-title");
        pane_title.set_xalign(0.0);
        pane_title.set_hexpand(true);
        pane_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.set_tooltip_text(Some("关闭分屏"));
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.add_css_class("pane-head");
        if let Some(cursor) = gdk::Cursor::from_name("grab", None) {
            header.set_cursor(Some(&cursor));
        }
        header.append(&pane_title);
        header.append(&close);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&header);
        root.append(&scroller);

        let pane = Rc::new(Self {
            root,
            terminal,
            spec,
            pid: Rc::new(Cell::new(None)),
            manual: RefCell::new(None),
            name: title_text.clone(),
            name_label: pane_title.clone(),
        });
        state
            .panes
            .borrow_mut()
            .insert(pane.root.as_ptr() as usize, Rc::downgrade(&pane));

        // Double click on the title renames the pane.
        let rename = gtk::GestureClick::new();
        rename.set_button(1);
        rename.connect_released({
            let state = Rc::clone(state);
            let title_text = title_text.clone();
            let label = pane_title.clone();
            move |gesture, n_press, _, _| {
                if gesture.current_button() != 1 || n_press < 2 {
                    return;
                }
                rename_pane(&state, &title_text, &label);
            }
        });
        pane_title.add_controller(rename);

        let menu = gtk::GestureClick::new();
        menu.set_button(3);
        menu.set_propagation_phase(gtk::PropagationPhase::Capture);
        menu.connect_pressed({
            let state = Rc::clone(state);
            let pane = pane.clone();
            let header = header.clone();
            move |_, _, x, y| show_pane_menu(&state, &pane, &header, x, y)
        });
        header.add_controller(menu);

        // Dragging the header onto a sibling swaps the two panes.
        let payload = format!("pane:{}", pane.root.as_ptr() as usize);
        let source = gtk::DragSource::new();
        source.set_actions(gdk::DragAction::COPY);
        source.connect_prepare(move |_, _, _| {
            Some(gdk::ContentProvider::for_value(&payload.to_value()))
        });
        header.add_controller(source);

        let target = gtk::DropTarget::new(glib::types::Type::STRING, gdk::DragAction::COPY);
        target.set_propagation_phase(gtk::PropagationPhase::Capture);
        let highlight = pane.root.clone();
        target.connect_enter({
            let highlight = highlight.clone();
            move |_, _, _| {
                highlight.add_css_class("drop-target");
                gdk::DragAction::COPY
            }
        });
        target.connect_leave({
            let highlight = highlight.clone();
            move |_| highlight.remove_css_class("drop-target")
        });
        let window_state = Rc::clone(state);
        let this_pane = Rc::downgrade(&pane);
        let drop_highlight = highlight.clone();
        target.connect_drop(move |_, value, _, _| {
            drop_highlight.remove_css_class("drop-target");
            let Ok(text) = value.get::<String>() else {
                return false;
            };
            let Some(pointer) = text.strip_prefix("pane:") else {
                return false;
            };
            let Ok(pointer) = pointer.parse::<usize>() else {
                return false;
            };
            let source = window_state
                .panes
                .borrow()
                .get(&pointer)
                .and_then(Weak::upgrade);
            let Some(source) = source else { return false };
            let Some(target) = this_pane.upgrade() else {
                return false;
            };
            move_or_swap(&source, &target, &window_state);
            true
        });
        pane.root.add_controller(target);

        close.connect_clicked({
            let root: gtk::Widget = pane.root.clone().upcast();
            move |_| close_pane(&root)
        });

        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter({
            let state = Rc::clone(state);
            let pane = pane.clone();
            move |_| {
                *state.active.borrow_mut() = Some(pane.clone());
                schedule_refresh(&state);
            }
        });
        pane.terminal.add_controller(focus);

        pane.spawn();
        pane
    }

    fn spawn(&self) {
        let args: Vec<&str> = self.spec.argv.iter().map(String::as_str).collect();
        let envs: Vec<&str> = self.spec.env.iter().map(String::as_str).collect();
        self.terminal.spawn_async(
            vte4::PtyFlags::DEFAULT,
            self.spec.cwd.as_deref(),
            &args,
            &envs,
            glib::SpawnFlags::DEFAULT,
            || {},
            -1,
            None::<&gio::Cancellable>,
            {
                let pid = self.pid.clone();
                move |result| match result {
                    Ok(child) => pid.set(Some(child)),
                    Err(err) => eprintln!("termdeck: could not start the session: {err}"),
                }
            },
        );
    }
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("io.github.termdeck.TermDeck")
        .build();
    app.connect_activate(build_ui);
    app.run()
}

fn alert(window: &adw::ApplicationWindow, heading: &str, body: &str) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_response("close", "关闭");
    dialog.set_close_response("close");
    dialog.present(Some(window));
}

fn build_ui(app: &adw::Application) {
    let ui_provider = gtk::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &ui_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("TermDeck", "")));

    let settings_button = gtk::Button::from_icon_name("emblem-system-symbolic");
    settings_button.set_tooltip_text(Some("设置"));
    header.pack_end(&settings_button);

    let theme_menu = gio::Menu::new();
    for (label, name) in [("简洁", "simple"), ("科技", "tech"), ("黑夜", "dark")] {
        theme_menu.append(Some(label), Some(&format!("app.theme-{name}")));
    }
    let theme_button = gtk::MenuButton::builder()
        .icon_name("preferences-desktop-theme-symbolic")
        .tooltip_text("界面风格")
        .menu_model(&theme_menu)
        .build();
    header.pack_end(&theme_button);

    let menu = gio::Menu::new();
    menu.append(Some("关于 TermDeck"), Some("win.about"));
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .build();
    header.pack_end(&menu_button);

    let split_v = gtk::Button::with_label("上下");
    split_v.set_tooltip_text(Some("上下分屏"));
    split_v.add_css_class("flat");

    let split_h = gtk::Button::with_label("左右");
    split_h.set_tooltip_text(Some("左右分屏"));
    split_h.add_css_class("flat");

    let tabs = adw::TabView::new();
    tabs.set_vexpand(true);
    let tab_bar = adw::TabBar::new();
    tab_bar.set_view(Some(&tabs));

    let servers_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    servers_row.set_margin_start(8);
    servers_row.set_margin_end(8);
    servers_row.set_margin_top(4);
    servers_row.set_margin_bottom(4);
    let servers_scroller = gtk::ScrolledWindow::builder()
        .child(&servers_row)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .hexpand(true)
        .build();

    let pane_toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    pane_toolbar.add_css_class("pane-toolbar");
    let servers_label = gtk::Label::new(Some("已保存服务器"));
    servers_label.add_css_class("dim-label");
    pane_toolbar.append(&servers_label);
    pane_toolbar.append(&servers_scroller);
    let pane_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    pane_spacer.set_hexpand(true);
    pane_toolbar.append(&pane_spacer);
    pane_toolbar.append(&split_h);
    pane_toolbar.append(&split_v);

    let tabs_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    tabs_box.append(&pane_toolbar);
    tabs_box.append(&tab_bar);
    tabs_box.append(&tabs);

    // Local folder on top, remote below.
    let local_path = gtk::Label::new(Some("本地"));
    local_path.set_xalign(0.0);
    local_path.set_hexpand(true);
    local_path.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    let local_refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    local_refresh.add_css_class("flat");
    local_refresh.set_tooltip_text(Some("刷新本地目录"));
    let local_header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    local_header.add_css_class("dock-head");
    local_header.append(&local_path);
    let follow_label = gtk::Label::new(Some("跟随"));
    follow_label.add_css_class("dim-label");
    let follow_switch = gtk::Switch::new();
    follow_switch.set_tooltip_text(Some("左侧目录跟随当前聚焦终端的路径"));
    local_header.append(&follow_label);
    local_header.append(&follow_switch);
    local_header.append(&local_refresh);

    let select_all_local = gtk::Button::with_label("全选");
    select_all_local.add_css_class("flat");
    select_all_local.set_sensitive(false);
    let local_upload_sel = gtk::Button::with_label("上传");
    local_upload_sel.add_css_class("flat");
    local_upload_sel.set_sensitive(false);
    local_upload_sel.set_visible(false);
    let local_delete_sel = gtk::Button::with_label("删除");
    local_delete_sel.add_css_class("flat");
    local_delete_sel.set_sensitive(false);
    local_delete_sel.set_visible(false);
    let local_copy_sel = gtk::Button::with_label("复制");
    local_copy_sel.add_css_class("flat");
    local_copy_sel.set_sensitive(false);
    local_copy_sel.set_visible(false);
    let local_cut_sel = gtk::Button::with_label("剪切");
    local_cut_sel.add_css_class("flat");
    local_cut_sel.set_sensitive(false);
    local_cut_sel.set_visible(false);
    let local_paste_sel = gtk::Button::with_label("粘贴");
    local_paste_sel.add_css_class("flat");
    local_paste_sel.set_sensitive(false);
    local_paste_sel.set_visible(false);
    let local_actions = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    local_actions.add_css_class("dock-actions");
    local_actions.set_halign(gtk::Align::Start);
    local_actions.append(&select_all_local);
    local_actions.append(&local_upload_sel);
    local_actions.append(&local_delete_sel);
    local_actions.append(&local_copy_sel);
    local_actions.append(&local_cut_sel);
    local_actions.append(&local_paste_sel);

    let local_list = gtk::ListBox::new();
    local_list.add_css_class("navigation-sidebar");
    local_list.set_activate_on_single_click(true);
    let local_scroller = gtk::ScrolledWindow::builder()
        .child(&local_list)
        .vexpand(true)
        .build();

    let remote_path = gtk::Label::new(Some("远程（连接 SSH 后显示）"));
    remote_path.set_xalign(0.0);
    remote_path.set_hexpand(true);
    remote_path.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    let remote_refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    remote_refresh.add_css_class("flat");
    remote_refresh.set_tooltip_text(Some("刷新远程目录"));
    let upload_button = gtk::Button::from_icon_name("document-send-symbolic");
    upload_button.add_css_class("flat");
    upload_button.set_tooltip_text(Some("上传文件到远程目录"));
    let select_all_remote = gtk::Button::with_label("全选");
    select_all_remote.add_css_class("flat");
    select_all_remote.set_sensitive(false);
    let download_sel = gtk::Button::with_label("下载选中");
    download_sel.add_css_class("flat");
    download_sel.set_sensitive(false);
    download_sel.set_visible(false);
    let delete_sel = gtk::Button::with_label("删除选中");
    delete_sel.add_css_class("flat");
    delete_sel.set_sensitive(false);
    delete_sel.set_visible(false);
    let copy_sel = gtk::Button::with_label("复制");
    copy_sel.add_css_class("flat");
    copy_sel.set_sensitive(false);
    copy_sel.set_visible(false);
    let cut_sel = gtk::Button::with_label("剪切");
    cut_sel.add_css_class("flat");
    cut_sel.set_sensitive(false);
    cut_sel.set_visible(false);
    let paste_sel = gtk::Button::with_label("粘贴");
    paste_sel.add_css_class("flat");
    paste_sel.set_sensitive(false);
    paste_sel.set_visible(false);
    let remote_top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    remote_top.add_css_class("dock-head");
    remote_top.append(&remote_path);
    remote_top.append(&upload_button);
    remote_top.append(&remote_refresh);
    let remote_actions = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    remote_actions.add_css_class("dock-actions");
    remote_actions.set_halign(gtk::Align::Start);
    remote_actions.append(&select_all_remote);
    remote_actions.append(&download_sel);
    remote_actions.append(&delete_sel);
    remote_actions.append(&copy_sel);
    remote_actions.append(&cut_sel);
    remote_actions.append(&paste_sel);
    let remote_header = gtk::Box::new(gtk::Orientation::Vertical, 0);
    remote_header.append(&remote_top);
    remote_header.append(&remote_actions);

    let remote_list = gtk::ListBox::new();
    remote_list.add_css_class("navigation-sidebar");
    remote_list.set_activate_on_single_click(true);
    let remote_scroller = gtk::ScrolledWindow::builder()
        .child(&remote_list)
        .vexpand(true)
        .build();

    let local_section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    local_section.append(&local_header);
    local_section.append(&local_actions);
    local_section.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    local_section.append(&local_scroller);

    let remote_section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    remote_section.append(&remote_header);
    remote_section.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    remote_section.append(&remote_scroller);

    let dock = gtk::Paned::builder()
        .orientation(gtk::Orientation::Vertical)
        .start_child(&local_section)
        .end_child(&remote_section)
        .position(300)
        .resize_start_child(true)
        .resize_end_child(true)
        .shrink_start_child(false)
        .shrink_end_child(false)
        .build();

    let terminal_area = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&dock)
        .end_child(&tabs_box)
        .position(340)
        .resize_start_child(true)
        .resize_end_child(true)
        .shrink_start_child(false)
        .build();

    let group_dd = gtk::DropDown::from_strings(&["通用"]);
    let preset_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    preset_row.set_margin_start(8);
    preset_row.set_margin_end(8);
    preset_row.set_margin_top(6);
    preset_row.set_margin_bottom(6);
    let preset_scroller = gtk::ScrolledWindow::builder()
        .child(&preset_row)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .hexpand(true)
        .build();
    let preset_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    preset_bar.add_css_class("toolbar");
    preset_bar.add_css_class("preset-bar");
    preset_bar.append(&group_dd);
    preset_bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    preset_bar.append(&preset_scroller);

    let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
    right.append(&terminal_area);
    right.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    right.append(&preset_bar);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&right));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("TermDeck")
        .default_width(1280)
        .default_height(800)
        .content(&toolbar)
        .build();
    window.add_css_class("termdeck");

    let about_action = gio::SimpleAction::new("about", None);
    about_action.connect_activate({
        let window = window.clone();
        move |_, _| show_about(&window)
    });
    window.add_action(&about_action);

    let (transfer_tx, transfer_rx) = mpsc::channel::<String>();
    let state = Rc::new(AppState {
        window: window.clone(),
        tabs: tabs.clone(),
        active: RefCell::new(None),
        config: RefCell::new(config::load()),
        servers_row: servers_row.clone(),
        preset_row: preset_row.clone(),
        group_dd: group_dd.clone(),
        local_list: local_list.clone(),
        remote_list: remote_list.clone(),
        local_path: local_path.clone(),
        remote_path: remote_path.clone(),
        local_cwd: RefCell::new(glib::home_dir().to_string_lossy().to_string()),
        remote_cwd: RefCell::new(".".into()),
        follow: Rc::new(Cell::new(false)),
        transfer_tx,
        ui_provider,
        selected_remote: RefCell::new(HashSet::new()),
        select_all_remote,
        select_all_local,
        download_sel,
        delete_sel,
        copy_sel,
        cut_sel,
        paste_sel,
        local_upload_sel,
        local_delete_sel,
        local_copy_sel,
        local_cut_sel,
        local_paste_sel,
        local_selected: RefCell::new(HashSet::new()),
        local_clipboard: RefCell::new(None),
        clipboard: RefCell::new(None),
        row_paths: RefCell::new(HashMap::new()),
        remote_checks: RefCell::new(HashMap::new()),
        local_row_paths: RefCell::new(HashMap::new()),
        local_checks: RefCell::new(HashMap::new()),
        remote_anchor: Cell::new(-1),
        local_anchor: Cell::new(-1),
        panes: RefCell::new(HashMap::new()),
        dock_paned: terminal_area.clone(),
    });
    for (name, _label) in [("simple", "简洁"), ("tech", "科技"), ("dark", "黑夜")] {
        let action = gio::SimpleAction::new(&format!("theme-{name}"), None);
        action.connect_activate({
            let state = Rc::clone(&state);
            move |_, _| set_theme(&state, name)
        });
        app.add_action(&action);
    }

    apply_theme(&state);

    glib::timeout_add_local(Duration::from_millis(200), {
        let window = window.clone();
        let state = Rc::clone(&state);
        move || {
            while let Ok(message) = transfer_rx.try_recv() {
                if message.starts_with("已删除") {
                    refresh_remote(&state);
                } else {
                    alert(&window, "传输完成", &message);
                    if message.starts_with("已粘贴") {
                        refresh_remote(&state);
                    }
                }
            }
            glib::ControlFlow::Continue
        }
    });

    settings_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| open_settings(&state)
    });
    split_h.connect_clicked({
        let state = Rc::clone(&state);
        move |_| split_active(&state, gtk::Orientation::Horizontal)
    });
    split_v.connect_clicked({
        let state = Rc::clone(&state);
        move |_| split_active(&state, gtk::Orientation::Vertical)
    });
    local_refresh.connect_clicked({
        let state = Rc::clone(&state);
        move |_| show_local(&state)
    });
    follow_switch.connect_state_set({
        let state = Rc::clone(&state);
        move |_, active| {
            state.follow.set(active);
            glib::Propagation::Proceed
        }
    });

    // Poll the focused terminal for its directory; VTE tracks it from the
    // shell's OSC 7, with /proc as the local fallback.
    glib::timeout_add_local(Duration::from_millis(800), {
        let state = Rc::clone(&state);
        move || {
            poll_follow(&state);
            glib::ControlFlow::Continue
        }
    });
    remote_refresh.connect_clicked({
        let state = Rc::clone(&state);
        move |_| {
            refresh_remote(&state);
        }
    });
    upload_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| upload_to_remote(&state)
    });
    let remote_all = state.select_all_remote.clone();
    remote_all.connect_clicked({
        let state = Rc::clone(&state);
        move |_| toggle_select_all_remote(&state)
    });
    let local_all = state.select_all_local.clone();
    local_all.connect_clicked({
        let state = Rc::clone(&state);
        move |_| toggle_select_all_local(&state)
    });
    let download_button = state.download_sel.clone();
    download_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| download_selected(&state)
    });
    let delete_button = state.delete_sel.clone();
    delete_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| delete_selected(&state)
    });
    let paste_button = state.paste_sel.clone();
    paste_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| paste_into_remote(&state)
    });
    let copy_button = state.copy_sel.clone();
    copy_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| copy_remote_selection(&state, false)
    });
    let cut_button = state.cut_sel.clone();
    cut_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| copy_remote_selection(&state, true)
    });
    let upload_sel_button = state.local_upload_sel.clone();
    upload_sel_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| upload_selected(&state)
    });
    let local_delete_button = state.local_delete_sel.clone();
    local_delete_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| delete_local_selected(&state)
    });
    let local_copy_button = state.local_copy_sel.clone();
    local_copy_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| copy_local_selection(&state, false)
    });
    let local_cut_button = state.local_cut_sel.clone();
    local_cut_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| copy_local_selection(&state, true)
    });
    let local_paste_button = state.local_paste_sel.clone();
    local_paste_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| paste_into_local(&state)
    });
    update_selection_buttons(&state);

    // Drag a local file onto the remote list to upload, a remote file onto
    // the local list to download.
    attach_drop(&remote_list, {
        let state = Rc::clone(&state);
        move |payload| {
            if let Some(path) = payload.strip_prefix("local:") {
                let remote = state.remote_cwd.borrow().clone();
                upload_file(&state, path, &remote);
            }
        }
    });
    let remote_menu = gtk::GestureClick::new();
    remote_menu.set_button(3);
    remote_menu.set_propagation_phase(gtk::PropagationPhase::Capture);
    remote_menu.connect_pressed({
        let state = Rc::clone(&state);
        move |_, _, x, y| {
            if let Some(row) = state.remote_list.row_at_y(y as i32) {
                let key = row.as_ptr() as usize;
                let path = state.row_paths.borrow().get(&key).cloned();
                if let Some(path) = path {
                    show_file_menu(&state, &path, x, y);
                }
            }
        }
    });
    remote_list.add_controller(remote_menu);

    let local_menu = gtk::GestureClick::new();
    local_menu.set_button(3);
    local_menu.set_propagation_phase(gtk::PropagationPhase::Capture);
    local_menu.connect_pressed({
        let state = Rc::clone(&state);
        move |_, _, x, y| {
            if let Some(row) = state.local_list.row_at_y(y as i32) {
                let key = row.as_ptr() as usize;
                let path = state.local_row_paths.borrow().get(&key).cloned();
                if let Some(path) = path {
                    show_local_menu(&state, &path, x, y);
                }
            }
        }
    });
    local_list.add_controller(local_menu);

    attach_drop(&local_list, {
        let state = Rc::clone(&state);
        move |payload| {
            if let Some(path) = payload.strip_prefix("remote:") {
                if let Some((control, dest)) = ssh_endpoint(&state) {
                    let target = state.local_cwd.borrow().clone();
                    download(
                        &state,
                        &control,
                        &dest,
                        path,
                        std::path::Path::new(&target),
                    );
                }
            }
        }
    });

    fill_groups(&state);
    group_dd.connect_selected_notify({
        let state = Rc::clone(&state);
        move |_| show_group(&state)
    });
    show_group(&state);
    fill_servers(&state);

    tabs.connect_selected_page_notify({
        let state = Rc::clone(&state);
        move |_| {
            *state.remote_cwd.borrow_mut() = ".".into();
            schedule_refresh(&state);
            retry_remote(&state, 12);
        }
    });

    open_tab(&state, SessionSpec::local());
    window.present();
}

fn poll_follow(state: &Rc<AppState>) {
    if !state.follow.get() {
        return;
    }
    let Some(pane) = state.active.borrow().clone() else {
        return;
    };

    // A manual `ssh` typed into a local terminal: remember its destination
    // and try to open our own control connection to the same host.
    if matches!(pane.spec.kind, Kind::Local) {
        let detected = pane
            .pid
            .get()
            .and_then(|pid| find_ssh_child(pid.0));
        let current = pane.manual.borrow().clone();
        match (detected, current) {
            (Some((dest, port, control)), None) => {
                *pane.manual.borrow_mut() = Some((control.clone(), dest.clone()));
                std::thread::spawn(move || ensure_master(&dest, &port, &control));
                retry_remote(state, 15);
            }
            (None, Some(_)) => {
                *pane.manual.borrow_mut() = None;
            }
            _ => {}
        }
    }

    let manual = pane.manual.borrow().clone();
    let mut local_path = None;
    let mut remote_path = None;

    if let Some(uri) = pane.terminal.current_directory_uri() {
        if let Ok((path, _host)) = glib::filename_from_uri(&uri) {
            let path = path.to_string_lossy().to_string();
            let is_remote =
                matches!(pane.spec.kind, Kind::Ssh { .. }) || manual.is_some();
            if is_remote {
                remote_path = Some(path);
            } else {
                local_path = Some(path);
            }
        }
    } else if matches!(pane.spec.kind, Kind::Local) && manual.is_none() {
        if let Some(pid) = pane.pid.get() {
            if let Ok(path) = std::fs::read_link(format!("/proc/{}/cwd", pid.0)) {
                local_path = Some(path.to_string_lossy().to_string());
            }
        }
    }

    if let Some(path) = local_path {
        if *state.local_cwd.borrow() != path {
            *state.local_cwd.borrow_mut() = path;
            show_local(state);
        }
    }
    if let Some(path) = remote_path {
        if *state.remote_cwd.borrow() != path {
            *state.remote_cwd.borrow_mut() = path;
            refresh_remote(state);
        }
    }
}

fn find_ssh_child(shell_pid: i32) -> Option<(String, String, String)> {
    let children = std::fs::read_to_string(format!(
        "/proc/{shell_pid}/task/{shell_pid}/children"
    ))
    .ok()?;
    for child in children.split_whitespace() {
        if let Some(found) = ssh_args_of(child) {
            return Some(found);
        }
        if let Ok(grand) =
            std::fs::read_to_string(format!("/proc/{child}/task/{child}/children"))
        {
            for inner in grand.split_whitespace() {
                if let Some(found) = ssh_args_of(inner) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn ssh_args_of(pid: &str) -> Option<(String, String, String)> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    if comm.trim() != "ssh" {
        return None;
    }
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<String> = raw
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect();
    parse_ssh_command(&args)
}

fn parse_ssh_command(args: &[String]) -> Option<(String, String, String)> {
    let mut port = "22".to_string();
    let mut dest = None;
    let mut index = 1;
    let takes_value = [
        "-p", "-l", "-i", "-o", "-F", "-J", "-b", "-c", "-D", "-E", "-e", "-L", "-m", "-O",
        "-Q", "-R", "-S", "-w",
    ];
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            if let Some(next) = args.get(index + 1) {
                dest = Some(next.clone());
            }
            break;
        }
        if arg.starts_with('-') {
            if arg == "-p" {
                if let Some(value) = args.get(index + 1) {
                    port = value.clone();
                }
            }
            if takes_value.contains(&arg.as_str()) {
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        dest = Some(arg.clone());
        break;
    }
    let dest = dest?;
    let control = control_path(&format!("{dest}:{port}"));
    Some((dest, port, control))
}

fn ensure_master(dest: &str, port: &str, control: &str) {
    let (user, host) = match dest.split_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, dest),
    };
    let mut command = std::process::Command::new("ssh");
    command.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=4",
        "-o",
        "ControlMaster=yes",
        "-o",
        "ControlPersist=600",
        "-o",
        &format!("ControlPath={control}"),
    ]);
    if port != "22" {
        command.arg("-p").arg(port);
    }
    if let Some(user) = user {
        command.arg("-l").arg(user);
    }
    let _ = command.arg(host).arg("true").output();
}

fn show_pane_menu(
    state: &Rc<AppState>,
    pane: &Rc<TerminalPane>,
    header: &gtk::Box,
    x: f64,
    y: f64,
) {
    let popover = gtk::Popover::new();
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 2);

    let rename_state = Rc::clone(state);
    let rename_name = pane.name.clone();
    let rename_label = pane.name_label.clone();
    let rename = gtk::Button::with_label("重命名");
    rename.add_css_class("flat");
    let p = popover.clone();
    rename.connect_clicked(move |_| {
        p.popdown();
        rename_pane(&rename_state, &rename_name, &rename_label);
    });
    box_.append(&rename);

    let pages = state.tabs.pages();
    for index in 0..pages.n_items() {
        let Some(page) = pages.item(index).and_downcast::<adw::TabPage>() else {
            continue;
        };
        let child = page.child();
        if find_pane_in(state, &child)
            .map(|found| Rc::ptr_eq(&found, pane))
            .unwrap_or(false)
        {
            continue;
        }
        let title = page.title().to_string();
        let item = gtk::Button::with_label(&format!("移到标签页：{title}"));
        item.add_css_class("flat");
        let state = Rc::clone(state);
        let pane = pane.clone();
        let p = popover.clone();
        item.connect_clicked(move |_| {
            p.popdown();
            move_pane_to_tab(&state, &pane, &page);
        });
        box_.append(&item);
    }

    popover.set_child(Some(&box_));
    popover.set_parent(header);
    let rect = gdk::Rectangle::new(x as i32, y as i32, 1, 1);
    popover.set_pointing_to(Some(&rect));
    popover.popup();
    popover.connect_closed(|popover| popover.unparent());
}

fn find_pane_in(state: &Rc<AppState>, widget: &gtk::Widget) -> Option<Rc<TerminalPane>> {
    let key = widget.as_ptr() as usize;
    if let Some(pane) = state.panes.borrow().get(&key).and_then(Weak::upgrade) {
        return Some(pane);
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_pane_in(state, &current) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn detach_pane(source: &Rc<TerminalPane>, state: &Rc<AppState>) {
    let Some(parent) = source.root.parent() else { return };
    let source_root: gtk::Widget = source.root.clone().upcast();
    if let Some(paned) = parent.downcast_ref::<gtk::Paned>() {
        let sibling = if paned.start_child().as_ref() == Some(&source_root) {
            paned.end_child()
        } else {
            paned.start_child()
        };
        paned.set_start_child(None::<&gtk::Widget>);
        paned.set_end_child(None::<&gtk::Widget>);
        if let Some(sibling) = sibling {
            if let Some(grand) = paned.parent() {
                let paned_widget: gtk::Widget = paned.clone().upcast();
                if let Some(outer) = grand.downcast_ref::<gtk::Paned>() {
                    if outer.start_child().as_ref() == Some(&paned_widget) {
                        outer.set_start_child(Some(&sibling));
                    } else {
                        outer.set_end_child(Some(&sibling));
                    }
                } else if let Some(holder) = grand.downcast_ref::<gtk::Box>() {
                    holder.remove(paned);
                    holder.append(&sibling);
                }
            }
        }
    } else if let Some(holder) = parent.downcast_ref::<gtk::Box>() {
        holder.remove(&source.root);
        if holder.first_child().is_none() {
            close_holder_page(state, &parent);
        }
    }
}

fn move_pane_to_tab(state: &Rc<AppState>, source: &Rc<TerminalPane>, page: &adw::TabPage) {
    let child = page.child();
    detach_pane(source, state);
    if let Some(target) = find_pane_in(state, &child) {
        if Rc::ptr_eq(&target, source) {
            return;
        }
        insert_beside(&target, &source.root);
    } else if let Some(holder) = child.downcast_ref::<gtk::Box>() {
        holder.append(&source.root);
    }
    state.tabs.set_selected_page(page);
    *state.active.borrow_mut() = Some(source.clone());
    source.terminal.grab_focus();
    schedule_refresh(state);
}

fn rename_pane(
    state: &Rc<AppState>,
    title: &Rc<RefCell<String>>,
    label: &gtk::Label,
) {
    let entry = gtk::Entry::new();
    entry.set_text(&title.borrow());
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 12);
    box_.set_margin_top(12);
    box_.set_margin_bottom(12);
    box_.set_margin_start(12);
    box_.set_margin_end(12);
    box_.append(&entry);
    let save = gtk::Button::with_label("保存");
    save.add_css_class("suggested-action");
    save.set_halign(gtk::Align::End);
    box_.append(&save);
    let dialog = adw::Dialog::builder().title("重命名分屏").child(&box_).build();

    let apply = {
        let title = title.clone();
        let label = label.clone();
        let dialog = dialog.clone();
        let entry = entry.clone();
        move || {
            let name = entry.text().to_string();
            if !name.trim().is_empty() {
                *title.borrow_mut() = name.clone();
                label.set_text(&name);
            }
            dialog.close();
        }
    };
    save.connect_clicked({
        let apply = apply.clone();
        move |_| apply()
    });
    entry.connect_activate(move |_| apply());
    dialog.present(Some(&state.window));
}

fn swap_panes(a: &Rc<TerminalPane>, b: &Rc<TerminalPane>) {
    let (Some(parent_a), Some(parent_b)) = (a.root.parent(), b.root.parent()) else {
        return;
    };
    if parent_a != parent_b {
        return;
    }
    let Some(paned) = parent_a.downcast_ref::<gtk::Paned>() else {
        return;
    };
    let a_widget: gtk::Widget = a.root.clone().upcast();
    let a_start = paned.start_child().as_ref() == Some(&a_widget);
    paned.set_start_child(None::<&gtk::Widget>);
    paned.set_end_child(None::<&gtk::Widget>);
    if a_start {
        paned.set_start_child(Some(&b.root));
        paned.set_end_child(Some(&a.root));
    } else {
        paned.set_start_child(Some(&a.root));
        paned.set_end_child(Some(&b.root));
    }
}

fn move_or_swap(source: &Rc<TerminalPane>, target: &Rc<TerminalPane>, state: &Rc<AppState>) {
    let (Some(source_parent), Some(target_parent)) = (source.root.parent(), target.root.parent())
    else {
        return;
    };
    if Rc::ptr_eq(source, target) {
        return;
    }
    if source_parent == target_parent && source_parent.is::<gtk::Paned>() {
        swap_panes(source, target);
        return;
    }

    let source_root: gtk::Widget = source.root.clone().upcast();
    let mut emptied_page = false;

    if let Some(paned) = source_parent.downcast_ref::<gtk::Paned>() {
        let sibling = if paned.start_child().as_ref() == Some(&source_root) {
            paned.end_child()
        } else {
            paned.start_child()
        };
        paned.set_start_child(None::<&gtk::Widget>);
        paned.set_end_child(None::<&gtk::Widget>);
        if let Some(sibling) = sibling {
            if let Some(grand) = paned.parent() {
                let paned_widget: gtk::Widget = paned.clone().upcast();
                if let Some(outer) = grand.downcast_ref::<gtk::Paned>() {
                    if outer.start_child().as_ref() == Some(&paned_widget) {
                        outer.set_start_child(Some(&sibling));
                    } else {
                        outer.set_end_child(Some(&sibling));
                    }
                } else if let Some(holder) = grand.downcast_ref::<gtk::Box>() {
                    holder.remove(paned);
                    holder.append(&sibling);
                }
            }
        }
    } else if let Some(holder) = source_parent.downcast_ref::<gtk::Box>() {
        holder.remove(&source.root);
        emptied_page = holder.first_child().is_none();
    }

    insert_beside(target, &source.root);

    if emptied_page {
        close_holder_page(state, &source_parent);
    }

    *state.active.borrow_mut() = Some(source.clone());
    source.terminal.grab_focus();
    schedule_refresh(state);
}

fn insert_beside(target: &Rc<TerminalPane>, root: &gtk::Box) {
    let Some(parent) = target.root.parent() else {
        return;
    };
    let orientation = parent
        .downcast_ref::<gtk::Paned>()
        .map(|paned| paned.orientation())
        .unwrap_or(gtk::Orientation::Horizontal);
    let paned = gtk::Paned::builder()
        .orientation(orientation)
        .resize_start_child(true)
        .resize_end_child(true)
        .build();
    if let Some(outer) = parent.downcast_ref::<gtk::Paned>() {
        let target_widget: gtk::Widget = target.root.clone().upcast();
        if outer.start_child().as_ref() == Some(&target_widget) {
            outer.set_start_child(Some(&paned));
        } else {
            outer.set_end_child(Some(&paned));
        }
        paned.set_start_child(Some(&target.root));
        paned.set_end_child(Some(root));
    } else if let Some(holder) = parent.downcast_ref::<gtk::Box>() {
        holder.remove(&target.root);
        holder.append(&paned);
        paned.set_start_child(Some(&target.root));
        paned.set_end_child(Some(root));
    }

    let settle = paned.clone();
    glib::idle_add_local_once(move || {
        let size = if settle.orientation() == gtk::Orientation::Horizontal {
            settle.width()
        } else {
            settle.height()
        };
        if size > 0 {
            settle.set_position(size / 2);
        }
    });
}

fn close_holder_page(state: &Rc<AppState>, holder: &gtk::Widget) {
    let pages = state.tabs.pages();
    for index in 0..pages.n_items() {
        let Some(page) = pages.item(index).and_downcast::<adw::TabPage>() else {
            continue;
        };
        if page.child().as_ptr() == holder.as_ptr() {
            state.tabs.close_page(&page);
            return;
        }
    }
}

fn schedule_refresh(state: &Rc<AppState>) {
    let state = Rc::clone(state);
    glib::idle_add_local_once(move || {
        show_local(&state);
        refresh_remote(&state);
    });
}

fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', r#"'\''"#))
}


fn remote_join(cwd: &str, name: &str) -> String {
    if cwd == "." {
        format!("./{name}")
    } else if cwd == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", cwd.trim_end_matches('/'), name)
    }
}

fn remote_parent(cwd: &str) -> String {
    if cwd == "." || cwd == "/" {
        return cwd.to_string();
    }
    let trimmed = cwd.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".to_string(),
        Some((parent, _)) if !parent.is_empty() => parent.to_string(),
        _ => ".".to_string(),
    }
}

fn clear_list(list: &gtk::ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}

fn row_with_icon(name: &str, is_dir: bool) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.add_css_class("file-row");
    let icon = gtk::Image::from_icon_name(if is_dir {
        "folder-symbolic"
    } else {
        "text-x-generic-symbolic"
    });
    icon.add_css_class("file-icon");
    line.append(&icon);
    let label = gtk::Label::new(Some(name));
    label.add_css_class("file-label");
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&label);
    row.set_child(Some(&line));
    row
}

fn on_click(row: &gtk::ListBoxRow, action: impl Fn() + 'static) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(1);
    gesture.connect_released(move |gesture, _, _, _| {
        if gesture.current_button() != 1 {
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        action();
    });
    row.add_controller(gesture);
}

fn shift_held(gesture: &gtk::GestureClick) -> bool {
    gesture
        .current_event()
        .map(|event| event.modifier_state().contains(gdk::ModifierType::SHIFT_MASK))
        .unwrap_or(false)
}

fn on_click_mods(row: &gtk::ListBoxRow, action: impl Fn(i32, bool) + 'static) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(1);
    gesture.connect_released(move |gesture, n_press, _, _| {
        if gesture.current_button() != 1 {
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        action(n_press, shift_held(gesture));
    });
    row.add_controller(gesture);
}

fn attach_drag(row: &gtk::ListBoxRow, payload: String) {
    let source = gtk::DragSource::new();
    source.set_actions(gdk::DragAction::COPY);
    let icon_row = row.clone();
    source.connect_prepare(move |source, _, _| {
        // Use the row itself as the drag image instead of the raw payload.
        let paintable = gtk::WidgetPaintable::new(Some(&icon_row));
        source.set_icon(Some(&paintable), 16, 16);
        Some(gdk::ContentProvider::for_value(&payload.to_value()))
    });
    row.add_controller(source);
}

fn attach_drop(widget: &(impl IsA<gtk::Widget> + Clone), handler: impl Fn(String) + 'static) {
    let target = gtk::DropTarget::new(glib::types::Type::STRING, gdk::DragAction::COPY);
    let highlight: gtk::Widget = widget.clone().upcast();
    target.connect_enter({
        let highlight = highlight.clone();
        move |_, _, _| {
            highlight.add_css_class("drop-hover");
            gdk::DragAction::COPY
        }
    });
    target.connect_leave({
        let highlight = highlight.clone();
        move |_| highlight.remove_css_class("drop-hover")
    });
    let drop_highlight = highlight.clone();
    target.connect_drop(move |_, value, _, _| {
        drop_highlight.remove_css_class("drop-hover");
        if let Ok(text) = value.get::<String>() {
            handler(text);
            true
        } else {
            false
        }
    });
    widget.add_controller(target);
}

fn active_kind(state: &Rc<AppState>) -> Option<Kind> {
    state
        .active
        .borrow()
        .as_ref()
        .map(|pane| pane.spec.kind.clone())
}

fn ssh_endpoint(state: &Rc<AppState>) -> Option<(String, String)> {
    if let Some(Kind::Ssh { control, dest }) = active_kind(state) {
        return Some((control, dest));
    }
    state
        .active
        .borrow()
        .as_ref()
        .and_then(|pane| pane.manual.borrow().clone())
}

fn show_local(state: &Rc<AppState>) {
    clear_list(&state.local_list);
    state.local_selected.borrow_mut().clear();
    state.local_row_paths.borrow_mut().clear();
    state.local_checks.borrow_mut().clear();
    state.local_anchor.set(-1);
    update_local_buttons(state);
    let cwd = state.local_cwd.borrow().clone();
    state.local_path.set_text(&format!("本地 · {cwd}"));

    if cwd != "/" {
        let row = row_with_icon("..", true);
        let row_state = Rc::clone(state);
        on_click(&row, move || {
            let current = row_state.local_cwd.borrow().clone();
            if let Some(parent) = std::path::Path::new(&current).parent() {
                *row_state.local_cwd.borrow_mut() = parent.to_string_lossy().to_string();
                show_local(&row_state);
            }
        });
        state.local_list.append(&row);
    }

    let mut entries: Vec<_> = std::fs::read_dir(&cwd).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|entry| {
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        (!is_dir, entry.file_name())
    });
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let row = row_with_icon(&name, is_dir);
        if is_dir {
            let path = path.to_string_lossy().to_string();
            let key = row.as_ptr() as usize;
            state.local_row_paths.borrow_mut().insert(key, path.clone());
            let check = gtk::CheckButton::new();
            check.set_active(false);
            check.set_can_target(false);
            check.set_can_focus(false);
            if let Some(line) = row.child().and_downcast::<gtk::Box>() {
                line.prepend(&check);
            }
            state.local_checks.borrow_mut().insert(key, check.clone());
            attach_drag(&row, format!("local:{path}"));
            let drop_state = Rc::clone(state);
            let drop_path = path.clone();
            attach_drop(&row, move |payload| {
                if let Some(remote) = payload.strip_prefix("remote:") {
                    if let Some((control, dest)) = ssh_endpoint(&drop_state) {
                        download(
                            &drop_state,
                            &control,
                            &dest,
                            remote,
                            std::path::Path::new(&drop_path),
                        );
                    }
                }
            });
            let sel_state = Rc::clone(state);
            let sel_path = path.clone();
            let nav_state = Rc::clone(state);
            let nav_path = path.clone();
            let check_toggle = check.clone();
            let row_for_index = row.clone();
            on_click_mods(&row, move |n_press, shift| {
                if n_press >= 2 {
                    *nav_state.local_cwd.borrow_mut() = nav_path.clone();
                    show_local(&nav_state);
                    return;
                }
                if shift && sel_state.local_anchor.get() >= 0 {
                    let to = row_for_index.index();
                    let select = !check_toggle.is_active();
                    select_local_range(&sel_state, sel_state.local_anchor.get(), to, select);
                    return;
                }
                let now = !check_toggle.is_active();
                check_toggle.set_active(now);
                let mut selected = sel_state.local_selected.borrow_mut();
                if now {
                    selected.insert(sel_path.clone());
                } else {
                    selected.remove(&sel_path);
                }
                drop(selected);
                sel_state.local_anchor.set(row_for_index.index());
                update_local_buttons(&sel_state);
            });
        } else {
            let path = path.to_string_lossy().to_string();
            let key = row.as_ptr() as usize;
            state.local_row_paths.borrow_mut().insert(key, path.clone());
            let check = gtk::CheckButton::new();
            check.set_active(false);
            check.set_can_target(false);
            check.set_can_focus(false);
            if let Some(line) = row.child().and_downcast::<gtk::Box>() {
                line.prepend(&check);
            }
            state.local_checks.borrow_mut().insert(key, check.clone());
            let sel_state = Rc::clone(state);
            let sel_path = path.clone();
            let check_toggle = check.clone();
            let row_for_index = row.clone();
            on_click_mods(&row, move |_n_press, shift| {
                if shift && sel_state.local_anchor.get() >= 0 {
                    let to = row_for_index.index();
                    let select = !check_toggle.is_active();
                    select_local_range(&sel_state, sel_state.local_anchor.get(), to, select);
                    return;
                }
                let now = !check_toggle.is_active();
                check_toggle.set_active(now);
                let mut selected = sel_state.local_selected.borrow_mut();
                if now {
                    selected.insert(sel_path.clone());
                } else {
                    selected.remove(&sel_path);
                }
                drop(selected);
                sel_state.local_anchor.set(row_for_index.index());
                update_local_buttons(&sel_state);
            });
            attach_drag(&row, format!("local:{path}"));
        }
        state.local_list.append(&row);
    }
    update_local_buttons(state);
}

fn refresh_remote(state: &Rc<AppState>) -> bool {
    clear_list(&state.remote_list);
    let Some((control, dest)) = ssh_endpoint(state) else {
        state.remote_path.set_text("远程（连接 SSH 后显示）");
        let row = row_with_icon("当前会话不是 SSH", false);
        state.remote_list.append(&row);
        update_selection_buttons(state);
        return false;
    };
    let cwd = state.remote_cwd.borrow().clone();
    state.remote_path.set_text(&format!("远程 · {cwd}"));
    let command = format!("cd -- {} && pwd && ls -1p", shell_quote(&cwd));
    let output = std::process::Command::new("ssh")
        .args(["-S", &control, "-T", &dest, "--", &command])
        .output();

    let output = match output {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let manual = state
                .active
                .borrow()
                .as_ref()
                .map(|pane| pane.manual.borrow().is_some())
                .unwrap_or(false);
            let text = if manual {
                format!("手动 SSH 会话需要密钥/Agent 才能读取远程文件（或改用保存的服务器）。\n{message}")
            } else {
                format!("无法列出远程目录：{message}")
            };
            let label = gtk::Label::new(Some(&text));
            label.add_css_class("dim-label");
            label.set_xalign(0.0);
            label.set_margin_start(10);
            label.set_margin_end(10);
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&label));
            state.remote_list.append(&row);
            return false;
        }
        Err(err) => {
            let row = row_with_icon(&format!("无法运行 ssh：{err}"), false);
            state.remote_list.append(&row);
            return false;
        }
    };

    if cwd != "." && cwd != "/" {
        let row = row_with_icon("..", true);
        let row_state = Rc::clone(state);
        on_click(&row, move || {
            let current = row_state.remote_cwd.borrow().clone();
            *row_state.remote_cwd.borrow_mut() = remote_parent(&current);
            refresh_remote(&row_state);
        });
        state.remote_list.append(&row);
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let actual = lines.next().unwrap_or(&cwd).trim().to_string();
    if !actual.is_empty() && actual != cwd {
        *state.remote_cwd.borrow_mut() = actual.clone();
    }
    let cwd = if actual.is_empty() { cwd } else { actual };
    state.remote_path.set_text(&format!("远程 · {cwd}"));

    state.selected_remote.borrow_mut().clear();
    state.row_paths.borrow_mut().clear();
    state.remote_checks.borrow_mut().clear();
    state.remote_anchor.set(-1);
    update_selection_buttons(state);

    for line in lines {
        let line = line.trim_end();
        if line.is_empty() || line == "./" || line == "../" {
            continue;
        }
        let is_dir = line.ends_with('/');
        let name = line.trim_end_matches('/').to_string();
        let path = remote_join(&cwd, &name);
        let row = row_with_icon(&name, is_dir);
        if is_dir {
            let key = row.as_ptr() as usize;
            state.row_paths.borrow_mut().insert(key, path.clone());
            let check = gtk::CheckButton::new();
            check.set_active(false);
            check.set_can_target(false);
            check.set_can_focus(false);
            if let Some(line) = row.child().and_downcast::<gtk::Box>() {
                line.prepend(&check);
            }
            state.remote_checks.borrow_mut().insert(key, check.clone());
            attach_drag(&row, format!("remote:{path}"));
            let drop_state = Rc::clone(state);
            let drop_path = path.clone();
            attach_drop(&row, move |payload| {
                if let Some(local) = payload.strip_prefix("local:") {
                    upload_file(&drop_state, local, &drop_path);
                }
            });
            let sel_state = Rc::clone(state);
            let sel_path = path.clone();
            let nav_state = Rc::clone(state);
            let nav_path = path.clone();
            let check_toggle = check.clone();
            let row_for_index = row.clone();
            on_click_mods(&row, move |n_press, shift| {
                if n_press >= 2 {
                    *nav_state.remote_cwd.borrow_mut() = nav_path.clone();
                    refresh_remote(&nav_state);
                    return;
                }
                if shift && sel_state.remote_anchor.get() >= 0 {
                    let to = row_for_index.index();
                    let select = !check_toggle.is_active();
                    select_remote_range(&sel_state, sel_state.remote_anchor.get(), to, select);
                    return;
                }
                let now = !check_toggle.is_active();
                check_toggle.set_active(now);
                let mut selected = sel_state.selected_remote.borrow_mut();
                if now {
                    selected.insert(sel_path.clone());
                } else {
                    selected.remove(&sel_path);
                }
                drop(selected);
                sel_state.remote_anchor.set(row_for_index.index());
                update_selection_buttons(&sel_state);
            });
        } else {
            let key = row.as_ptr() as usize;
            state.row_paths.borrow_mut().insert(key, path.clone());
            let check = gtk::CheckButton::new();
            check.set_active(false);
            check.set_can_target(false);
            check.set_can_focus(false);
            if let Some(line) = row.child().and_downcast::<gtk::Box>() {
                line.prepend(&check);
            }
            state.remote_checks.borrow_mut().insert(key, check.clone());
            let sel_state = Rc::clone(state);
            let sel_path = path.clone();
            let check_toggle = check.clone();
            let row_for_index = row.clone();
            on_click_mods(&row, move |_n_press, shift| {
                if shift && sel_state.remote_anchor.get() >= 0 {
                    let to = row_for_index.index();
                    let select = !check_toggle.is_active();
                    select_remote_range(&sel_state, sel_state.remote_anchor.get(), to, select);
                    return;
                }
                let now = !check_toggle.is_active();
                check_toggle.set_active(now);
                let mut selected = sel_state.selected_remote.borrow_mut();
                if now {
                    selected.insert(sel_path.clone());
                } else {
                    selected.remove(&sel_path);
                }
                drop(selected);
                sel_state.remote_anchor.set(row_for_index.index());
                update_selection_buttons(&sel_state);
            });

            attach_drag(&row, format!("remote:{path}"));
        }
        state.remote_list.append(&row);
    }
    update_selection_buttons(state);
    true
}

fn retry_remote(state: &Rc<AppState>, left: u32) {
    let state = Rc::clone(state);
    glib::timeout_add_local_once(Duration::from_millis(700), move || {
        let ready = matches!(active_kind(&state), Some(Kind::Ssh { .. })) && refresh_remote(&state);
        if !ready && left > 1 {
            retry_remote(&state, left - 1);
        }
    });
}

fn download(
    state: &Rc<AppState>,
    control: &str,
    dest: &str,
    remote_path: &str,
    target_dir: &std::path::Path,
) {
    let target_dir = target_dir.to_path_buf();
    // scp cannot express a backslash in the remote path, but ssh can read
    // the file and hand the bytes back.
    if remote_path.contains('\\') {
        let tx = state.transfer_tx.clone();
        let control = control.to_string();
        let dest = dest.to_string();
        let remote = remote_path.to_string();
        let name = remote
            .rsplit('/')
            .next()
            .unwrap_or("download")
            .to_string();
        let target = target_dir.join(name);
        std::thread::spawn(move || {
            let command = format!("cat -- {}", shell_quote(&remote));
            let output = std::process::Command::new("ssh")
                .args(["-S", &control, "-T", &dest, "--", &command])
                .output();
            let message = match output {
                Ok(output) if output.status.success() => {
                    match std::fs::write(&target, &output.stdout) {
                        Ok(()) => format!("已下载到 {}", target.display()),
                        Err(err) => format!("写入失败：{err}"),
                    }
                }
                Ok(output) => format!(
                    "下载失败：{}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
                Err(err) => format!("下载失败：{err}"),
            };
            let _ = tx.send(message);
        });
        return;
    }
    let tx = state.transfer_tx.clone();
    let control = control.to_string();
    let dest = dest.to_string();
    let remote = remote_path.to_string();
    std::thread::spawn(move || {
        let result = std::process::Command::new("scp")
            .arg("-r")
            .arg("-o")
            .arg(format!("ControlPath={control}"))
            .arg(format!("{dest}:{remote}"))
            .arg(&target_dir)
            .output();
        let message = match result {
            Ok(output) if output.status.success() => format!("已下载到 {}", target_dir.display()),
            Ok(output) => format!(
                "下载失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(err) => format!("下载失败：{err}"),
        };
        let _ = tx.send(message);
    });
}

fn upload_file(state: &Rc<AppState>, local_path: &str, remote_dir: &str) {
    let Some((control, dest)) = ssh_endpoint(state) else {
        return;
    };
    let tx = state.transfer_tx.clone();
    let local = local_path.to_string();
    let remote = remote_dir.to_string();
    std::thread::spawn(move || {
        let result = std::process::Command::new("scp")
            .arg("-r")
            .arg("-o")
            .arg(format!("ControlPath={control}"))
            .arg(&local)
            .arg(format!("{dest}:{remote}/"))
            .output();
        let message = match result {
            Ok(output) if output.status.success() => format!("已上传 {local}"),
            Ok(output) => format!(
                "上传失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(err) => format!("上传失败：{err}"),
        };
        let _ = tx.send(message);
    });
}

fn upload_to_remote(state: &Rc<AppState>) {
    if ssh_endpoint(state).is_none() {
        alert(&state.window, "上传", "当前会话不是 SSH，文件面板没有远程目录。");
        return;
    }
    let window = state.window.clone();
    let state = Rc::clone(state);
    let dialog = gtk::FileDialog::builder().title("上传到远程目录").build();
    dialog.open(Some(&window), None::<&gio::Cancellable>, move |result| {
        let Ok(file) = result else { return };
        let Some(path) = file.path() else { return };
        let remote = state.remote_cwd.borrow().clone();
        upload_file(&state, &path.to_string_lossy(), &remote);
    });
}

fn spec_from_server(server: &Server) -> SessionSpec {
    let kind = if server.kind.is_empty() {
        "ssh"
    } else {
        server.kind.as_str()
    };
    match kind {
        "telnet" => {
            let mut argv = vec!["telnet".to_string(), server.host.clone()];
            if !server.port.is_empty() {
                argv.push(server.port.clone());
            }
            SessionSpec {
                title: server.name.clone(),
                argv,
                env: Vec::new(),
                kind: Kind::Telnet,
                cwd: None,
            }
        }
        "serial" => {
            let device = if server.host.is_empty() {
                "/dev/ttyUSB0"
            } else {
                server.host.as_str()
            };
            let baud = if server.port.is_empty() {
                "115200"
            } else {
                server.port.as_str()
            };
            SessionSpec {
                title: server.name.clone(),
                argv: vec!["picocom".into(), "-b".into(), baud.into(), device.into()],
                env: Vec::new(),
                kind: Kind::Serial,
                cwd: None,
            }
        }
        "rdp" => SessionSpec {
            title: server.name.clone(),
            argv: Vec::new(),
            env: Vec::new(),
            kind: Kind::Rdp(server.host.clone()),
            cwd: None,
        },
        "vnc" => SessionSpec {
            title: server.name.clone(),
            argv: Vec::new(),
            env: Vec::new(),
            kind: Kind::Vnc(server.host.clone()),
            cwd: None,
        },
        _ => {
            if server.host.is_empty() && !server.target.is_empty() {
                let mut spec = SessionSpec::parse(&format!("ssh {}", server.target));
                spec.title = server.name.clone();
                return spec;
            }
            let dest = if server.user.is_empty() {
                server.host.clone()
            } else {
                format!("{}@{}", server.user, server.host)
            };
            let control = control_path(&format!("{dest}:{}", server.port));
            let mut argv: Vec<String> = Vec::new();
            let mut env: Vec<String> = Vec::new();
            if server.password.is_empty() {
                argv.push("ssh".into());
            } else {
                argv.extend(["sshpass".into(), "-e".into(), "ssh".into()]);
                env.push(format!("SSHPASS={}", server.password));
            }
            argv.extend([
                "-o".into(),
                "ControlMaster=auto".into(),
                "-o".into(),
                format!("ControlPath={control}"),
                "-o".into(),
                "ControlPersist=600".into(),
            ]);
            if !server.port.is_empty() {
                argv.push("-p".into());
                argv.push(server.port.clone());
            }
            if !server.user.is_empty() {
                argv.push("-l".into());
                argv.push(server.user.clone());
            }
            argv.push(server.host.clone());
            SessionSpec {
                title: server.name.clone(),
                argv,
                env,
                kind: Kind::Ssh { control, dest },
                cwd: None,
            }
        }
    }
}

fn select_remote_range(state: &Rc<AppState>, from: i32, to: i32, select: bool) {
    let (low, high) = if from <= to { (from, to) } else { (to, from) };
    let mut selected = state.selected_remote.borrow_mut();
    for index in low..=high {
        let Some(row) = state.remote_list.row_at_index(index) else { continue };
        let key = row.as_ptr() as usize;
        if let Some(check) = state.remote_checks.borrow().get(&key) {
            check.set_active(select);
        }
        if let Some(path) = state.row_paths.borrow().get(&key) {
            if select {
                selected.insert(path.clone());
            } else {
                selected.remove(path);
            }
        }
    }
    drop(selected);
    update_selection_buttons(state);
}

fn select_local_range(state: &Rc<AppState>, from: i32, to: i32, select: bool) {
    let (low, high) = if from <= to { (from, to) } else { (to, from) };
    let mut selected = state.local_selected.borrow_mut();
    for index in low..=high {
        let Some(row) = state.local_list.row_at_index(index) else { continue };
        let key = row.as_ptr() as usize;
        if let Some(check) = state.local_checks.borrow().get(&key) {
            check.set_active(select);
        }
        if let Some(path) = state.local_row_paths.borrow().get(&key) {
            if select {
                selected.insert(path.clone());
            } else {
                selected.remove(path);
            }
        }
    }
    drop(selected);
    update_local_buttons(state);
}

fn selected_or_local(state: &Rc<AppState>, path: &str) -> Vec<String> {
    let selected = state.local_selected.borrow();
    if selected.contains(path) {
        selected.iter().cloned().collect()
    } else {
        vec![path.to_string()]
    }
}

fn set_local_clipboard_paths(state: &Rc<AppState>, paths: Vec<String>, cut: bool) {
    *state.local_clipboard.borrow_mut() = Some((paths, cut));
    update_local_buttons(state);
}

fn upload_paths(state: &Rc<AppState>, paths: Vec<String>) {
    let Some(_) = ssh_endpoint(state) else { return };
    let remote = state.remote_cwd.borrow().clone();
    for path in paths {
        upload_file(state, &path, &remote);
    }
}

fn delete_local_paths(state: &Rc<AppState>, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    let body = format!("将删除 {} 个本地文件，此操作不可撤销。", paths.len());
    let dialog = adw::AlertDialog::new(Some("删除本地文件"), Some(body.as_str()));
    dialog.add_response("cancel", "取消");
    dialog.add_response("delete", "删除");
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    let state = Rc::clone(state);
    let window = state.window.clone();
    dialog.connect_response(None, move |_dialog: &adw::AlertDialog, response: &str| {
        if response != "delete" {
            return;
        }
        let mut failed = Vec::new();
        for path in &paths {
            let result = if std::path::Path::new(path).is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            if let Err(err) = result {
                failed.push(format!("{path}: {err}"));
            }
        }
        state.local_selected.borrow_mut().clear();
        show_local(&state);
        update_local_buttons(&state);
        if !failed.is_empty() {
            alert(&state.window, "删除失败", &failed.join("\n"));
        }
    });
    dialog.present(Some(&window));
}

fn show_local_menu(state: &Rc<AppState>, path: &str, x: f64, y: f64) {
    let popover = gtk::Popover::new();
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let add = |label: &str, action: Box<dyn Fn()>| {
        let button = gtk::Button::with_label(label);
        button.add_css_class("flat");
        let popover = popover.clone();
        button.connect_clicked(move |_| {
            popover.popdown();
            action();
        });
        box_.append(&button);
    };

    if ssh_endpoint(state).is_some() {
        let upload_state = Rc::clone(state);
        let upload_path = path.to_string();
        add(
            "上传到远程目录",
            Box::new(move || {
                let paths = selected_or_local(&upload_state, &upload_path);
                upload_paths(&upload_state, paths);
            }),
        );
    }

    let copy_state = Rc::clone(state);
    let copy_path = path.to_string();
    add(
        "复制",
        Box::new(move || {
            let paths = selected_or_local(&copy_state, &copy_path);
            set_local_clipboard_paths(&copy_state, paths, false);
        }),
    );

    let cut_state = Rc::clone(state);
    let cut_path = path.to_string();
    add(
        "剪切",
        Box::new(move || {
            let paths = selected_or_local(&cut_state, &cut_path);
            set_local_clipboard_paths(&cut_state, paths, true);
        }),
    );

    let paste_state = Rc::clone(state);
    add(
        "粘贴",
        Box::new(move || paste_into_local(&paste_state)),
    );

    let delete_state = Rc::clone(state);
    let delete_path = path.to_string();
    add(
        "删除",
        Box::new(move || {
            let paths = selected_or_local(&delete_state, &delete_path);
            delete_local_paths(&delete_state, paths);
        }),
    );

    popover.set_child(Some(&box_));
    popover.set_parent(&state.local_list);
    let rect = gdk::Rectangle::new(x as i32, y as i32, 1, 1);
    popover.set_pointing_to(Some(&rect));
    popover.popup();
    popover.connect_closed(|popover| popover.unparent());
}

fn show_file_menu(state: &Rc<AppState>, path: &str, x: f64, y: f64) {
    let popover = gtk::Popover::new();
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let add = |label: &str, action: Box<dyn Fn()>| {
        let button = gtk::Button::with_label(label);
        button.add_css_class("flat");
        let popover = popover.clone();
        button.connect_clicked(move |_| {
            popover.popdown();
            action();
        });
        box_.append(&button);
    };

    let download_state = Rc::clone(state);
    let download_path = path.to_string();
    add(
        "下载到本地目录",
        Box::new(move || {
            let target = download_state.local_cwd.borrow().clone();
            if let Some((control, dest)) = ssh_endpoint(&download_state) {
                download(
                    &download_state,
                    &control,
                    &dest,
                    &download_path,
                    std::path::Path::new(&target),
                );
            }
        }),
    );

    let copy_state = Rc::clone(state);
    let copy_path = path.to_string();
    add(
        "复制",
        Box::new(move || {
            let paths = selected_or(&copy_state, &copy_path);
            set_clipboard(&copy_state, paths, false);
        }),
    );

    let cut_state = Rc::clone(state);
    let cut_path = path.to_string();
    add(
        "剪切",
        Box::new(move || {
            let paths = selected_or(&cut_state, &cut_path);
            set_clipboard(&cut_state, paths, true);
        }),
    );

    let delete_state = Rc::clone(state);
    let delete_path = path.to_string();
    add(
        "删除",
        Box::new(move || {
            let paths = selected_or(&delete_state, &delete_path);
            delete_paths(&delete_state, paths);
        }),
    );

    popover.set_child(Some(&box_));
    popover.set_parent(&state.remote_list);
    let rect = gdk::Rectangle::new(x as i32, y as i32, 1, 1);
    popover.set_pointing_to(Some(&rect));
    popover.popup();
    popover.connect_closed(|popover| popover.unparent());
}

fn selected_or(state: &Rc<AppState>, path: &str) -> Vec<String> {
    let selected = state.selected_remote.borrow();
    if selected.contains(path) {
        selected.iter().cloned().collect()
    } else {
        vec![path.to_string()]
    }
}

fn set_clipboard(state: &Rc<AppState>, paths: Vec<String>, cut: bool) {
    *state.clipboard.borrow_mut() = Some((paths, cut));
    update_selection_buttons(state);
}

fn delete_paths(state: &Rc<AppState>, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    let body = format!("将删除 {} 个文件，此操作不可撤销。", paths.len());
    let dialog = adw::AlertDialog::new(Some("删除远程文件"), Some(body.as_str()));
    dialog.add_response("cancel", "取消");
    dialog.add_response("delete", "删除");
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    let state = Rc::clone(state);
    let window = state.window.clone();
    dialog.connect_response(None, move |_dialog: &adw::AlertDialog, response: &str| {
        if response == "delete" {
            perform_delete(&state, &paths);
        }
    });
    dialog.present(Some(&window));
}

fn paste_into_remote(state: &Rc<AppState>) {
    let Some((control, dest)) = ssh_endpoint(state) else {
        return;
    };
    let Some((paths, cut)) = state.clipboard.borrow().clone() else {
        return;
    };
    let cwd = state.remote_cwd.borrow().clone();
    let quoted: Vec<String> = paths.iter().map(|path| shell_quote(path)).collect();
    let command = if cut {
        format!(
            "cd -- {} && mv -f -- {} .",
            shell_quote(&cwd),
            quoted.join(" ")
        )
    } else {
        format!(
            "cd -- {} && cp -a -- {} .",
            shell_quote(&cwd),
            quoted.join(" ")
        )
    };
    let count = paths.len();
    let tx = state.transfer_tx.clone();
    std::thread::spawn(move || {
        let output = std::process::Command::new("ssh")
            .args(["-S", &control, "-T", &dest, "--", &command])
            .output();
        let message = match output {
            Ok(output) if output.status.success() => format!("已粘贴 {count} 个文件"),
            Ok(output) => format!(
                "粘贴失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(err) => format!("粘贴失败：{err}"),
        };
        let _ = tx.send(message);
    });
    *state.clipboard.borrow_mut() = None;
    update_selection_buttons(state);
}

fn all_remote_selected(state: &Rc<AppState>) -> bool {
    let total = state.row_paths.borrow().len();
    total > 0 && state.selected_remote.borrow().len() >= total
}

fn all_local_selected(state: &Rc<AppState>) -> bool {
    let total = state.local_row_paths.borrow().len();
    total > 0 && state.local_selected.borrow().len() >= total
}

fn toggle_select_all_remote(state: &Rc<AppState>) {
    let select = !all_remote_selected(state);
    let mut selected = state.selected_remote.borrow_mut();
    for check in state.remote_checks.borrow().values() {
        check.set_active(select);
    }
    for path in state.row_paths.borrow().values() {
        if select {
            selected.insert(path.clone());
        } else {
            selected.remove(path);
        }
    }
    drop(selected);
    update_selection_buttons(state);
}

fn toggle_select_all_local(state: &Rc<AppState>) {
    let select = !all_local_selected(state);
    let mut selected = state.local_selected.borrow_mut();
    for check in state.local_checks.borrow().values() {
        check.set_active(select);
    }
    for path in state.local_row_paths.borrow().values() {
        if select {
            selected.insert(path.clone());
        } else {
            selected.remove(path);
        }
    }
    drop(selected);
    update_local_buttons(state);
}

fn update_selection_buttons(state: &Rc<AppState>) {
    let count = state.selected_remote.borrow().len();
    state.download_sel.set_label("下载");
    state.delete_sel.set_label("删除");
    state.copy_sel.set_label("复制");
    state.cut_sel.set_label("剪切");
    let ssh = ssh_endpoint(state).is_some();
    state.download_sel.set_sensitive(count > 0 && ssh);
    state.delete_sel.set_sensitive(count > 0 && ssh);
    state.copy_sel.set_sensitive(count > 0 && ssh);
    state.cut_sel.set_sensitive(count > 0 && ssh);
    let clip_count = state
        .clipboard
        .borrow()
        .as_ref()
        .map(|(paths, _)| paths.len())
        .unwrap_or(0);
    state.paste_sel.set_label("粘贴");
    state.paste_sel.set_sensitive(clip_count > 0 && ssh);
    let total = state.row_paths.borrow().len();
    state.select_all_remote.set_label(&format!(
        "{} {}/{}",
        if all_remote_selected(state) {
            "全不选"
        } else {
            "全选"
        },
        count,
        total
    ));
    state.select_all_remote.set_sensitive(total > 0);
    apply_action_visibility(state);
}

fn update_local_buttons(state: &Rc<AppState>) {
    let count = state.local_selected.borrow().len();
    let ssh = ssh_endpoint(state).is_some();
    state.local_upload_sel.set_label("上传");
    state.local_delete_sel.set_label("删除");
    state.local_copy_sel.set_label("复制");
    state.local_cut_sel.set_label("剪切");
    state.local_upload_sel.set_sensitive(count > 0 && ssh);
    state.local_delete_sel.set_sensitive(count > 0);
    state.local_copy_sel.set_sensitive(count > 0);
    state.local_cut_sel.set_sensitive(count > 0);
    let clip_count = state
        .local_clipboard
        .borrow()
        .as_ref()
        .map(|(paths, _)| paths.len())
        .unwrap_or(0);
    state.local_paste_sel.set_label("粘贴");
    state.local_paste_sel.set_sensitive(clip_count > 0);
    let total = state.local_row_paths.borrow().len();
    state.select_all_local.set_label(&format!(
        "{} {}/{}",
        if all_local_selected(state) {
            "全不选"
        } else {
            "全选"
        },
        count,
        total
    ));
    state.select_all_local.set_sensitive(total > 0);
    apply_action_visibility(state);
}

fn apply_action_visibility(state: &Rc<AppState>) {
    let config = state.config.borrow();
    state.select_all_remote.set_visible(true);
    state.select_all_local.set_visible(true);
    state.download_sel.set_visible(config.show_download);
    state.delete_sel.set_visible(config.show_delete);
    state.copy_sel.set_visible(config.show_copy);
    state.cut_sel.set_visible(config.show_cut);
    state.paste_sel.set_visible(config.show_paste);
    state.local_upload_sel.set_visible(config.show_upload);
    state.local_delete_sel.set_visible(config.show_delete);
    state.local_copy_sel.set_visible(config.show_copy);
    state.local_cut_sel.set_visible(config.show_cut);
    state.local_paste_sel.set_visible(config.show_paste);
}

fn copy_remote_selection(state: &Rc<AppState>, cut: bool) {
    let paths: Vec<String> = state.selected_remote.borrow().iter().cloned().collect();
    if paths.is_empty() {
        return;
    }
    set_clipboard(state, paths, cut);
}

fn upload_selected(state: &Rc<AppState>) {
    let paths: Vec<String> = state.local_selected.borrow().iter().cloned().collect();
    upload_paths(state, paths);
}

fn copy_local_selection(state: &Rc<AppState>, cut: bool) {
    let paths: Vec<String> = state.local_selected.borrow().iter().cloned().collect();
    if paths.is_empty() {
        return;
    }
    *state.local_clipboard.borrow_mut() = Some((paths, cut));
    update_local_buttons(state);
}

fn paste_into_local(state: &Rc<AppState>) {
    let Some((paths, cut)) = state.local_clipboard.borrow().clone() else {
        return;
    };
    let cwd = state.local_cwd.borrow().clone();
    let mut command = std::process::Command::new(if cut { "mv" } else { "cp" });
    if !cut {
        command.arg("-a");
    }
    command.arg("--").args(&paths).arg(&cwd);
    if let Err(err) = command.status() {
        alert(&state.window, "粘贴失败", &format!("{err}"));
        return;
    }
    *state.local_clipboard.borrow_mut() = None;
    show_local(state);
    update_local_buttons(state);
}

fn delete_local_selected(state: &Rc<AppState>) {
    let paths: Vec<String> = state.local_selected.borrow().iter().cloned().collect();
    delete_local_paths(state, paths);
}

fn download_selected(state: &Rc<AppState>) {
    let Some((control, dest)) = ssh_endpoint(state) else {
        return;
    };
    let target = state.local_cwd.borrow().clone();
    let paths: Vec<String> = state.selected_remote.borrow().iter().cloned().collect();
    for path in paths {
        download(state, &control, &dest, &path, std::path::Path::new(&target));
    }
}

fn delete_selected(state: &Rc<AppState>) {
    let paths: Vec<String> = state.selected_remote.borrow().iter().cloned().collect();
    delete_paths(state, paths);
}

fn perform_delete(state: &Rc<AppState>, paths: &[String]) {
    let Some((control, dest)) = ssh_endpoint(state) else {
        return;
    };
    let quoted: Vec<String> = paths.iter().map(|path| shell_quote(path)).collect();
    let command = format!("rm -rf -- {}", quoted.join(" "));
    let count = paths.len();
    let tx = state.transfer_tx.clone();
    std::thread::spawn(move || {
        let output = std::process::Command::new("ssh")
            .args(["-S", &control, "-T", &dest, "--", &command])
            .output();
        let message = match output {
            Ok(output) if output.status.success() => format!("已删除 {count} 个文件"),
            Ok(output) => format!(
                "删除失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(err) => format!("删除失败：{err}"),
        };
        let _ = tx.send(message);
    });
}

fn fill_servers(state: &Rc<AppState>) {
    while let Some(child) = state.servers_row.first_child() {
        state.servers_row.remove(&child);
    }
    let config = state.config.borrow();
    let local = gtk::Button::with_label("本地");
    local.add_css_class("pill");
    local.add_css_class("server-chip");
    local.set_tooltip_text(Some("本地终端"));
    let local_state = Rc::clone(state);
    local.connect_clicked(move |_| {
        open_tab(&local_state, SessionSpec::local());
    });
    attach_server_menu(&local, Rc::clone(state), SessionSpec::local());
    state.servers_row.append(&local);

    if config.servers.is_empty() {
        let label = gtk::Label::new(Some("点右上角设置添加服务器"));
        label.add_css_class("dim-label");
        state.servers_row.append(&label);
        return;
    }
    for server in &config.servers {
        let button = gtk::Button::with_label(&server.name);
        button.set_tooltip_text(Some(&server.host));
        button.add_css_class("pill");
        button.add_css_class("server-chip");
        let btn_state = Rc::clone(state);
        let server = server.clone();
        let menu_spec = spec_from_server(&server);
        button.connect_clicked(move |_| {
            let spec = spec_from_server(&server);
            match &spec.kind {
                Kind::Rdp(_) | Kind::Vnc(_) => launch_external(&spec.kind, &btn_state.window),
                _ => open_tab(&btn_state, spec),
            }
        });
        attach_server_menu(&button, Rc::clone(state), menu_spec);
        state.servers_row.append(&button);
    }
}

fn fill_groups(state: &Rc<AppState>) {
    let config = state.config.borrow();
    let names: Vec<&str> = config.groups.iter().map(|group| group.name.as_str()).collect();
    let model = gtk::StringList::new(&names);
    state.group_dd.set_model(Some(&model));
    state.group_dd.set_selected(0);
}

fn selected_group(state: &Rc<AppState>) -> Option<Group> {
    let config = state.config.borrow();
    config.groups.get(state.group_dd.selected() as usize).cloned()
}

fn attach_server_menu(button: &gtk::Button, state: Rc<AppState>, spec: SessionSpec) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(3);
    gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let chip = button.clone();
    gesture.connect_pressed(move |_, _, x, y| {
        let popover = gtk::Popover::new();
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 2);

        let new_tab_state = Rc::clone(&state);
        let new_tab_spec = spec.clone();
        let new_tab = gtk::Button::with_label("新标签页打开");
        new_tab.add_css_class("flat");
        let p = popover.clone();
        new_tab.connect_clicked(move |_| {
            p.popdown();
            open_tab(&new_tab_state, new_tab_spec.clone());
        });
        box_.append(&new_tab);

        let split_state = Rc::clone(&state);
        let split_spec = spec.clone();
        let split = gtk::Button::with_label("在分屏中打开");
        split.add_css_class("flat");
        let p = popover.clone();
        split.connect_clicked(move |_| {
            p.popdown();
            split_with_spec(&split_state, split_spec.clone(), gtk::Orientation::Horizontal);
        });
        box_.append(&split);

        popover.set_child(Some(&box_));
        popover.set_parent(&chip);
        let rect = gdk::Rectangle::new(x as i32, y as i32, 1, 1);
        popover.set_pointing_to(Some(&rect));
        popover.popup();
        popover.connect_closed(|popover| popover.unparent());
    });
    button.add_controller(gesture);
}

fn show_group(state: &Rc<AppState>) {
    while let Some(child) = state.preset_row.first_child() {
        state.preset_row.remove(&child);
    }
    let Some(group) = selected_group(state) else {
        return;
    };
    for preset in &group.commands {
        let button = gtk::Button::with_label(&preset.label);
        button.set_tooltip_text(Some(&preset.command));
        button.add_css_class("pill");
        button.add_css_class("preset-button");
        let pane_state = Rc::clone(state);
        let command = preset.command.clone();
        button.connect_clicked(move |_| {
            let pane = pane_state.active.borrow().clone();
            if let Some(pane) = pane {
                pane.terminal.feed_child(format!("{command}\n").as_bytes());
                pane.terminal.grab_focus();
            }
        });
        state.preset_row.append(&button);
    }
}

fn open_tab(state: &Rc<AppState>, spec: SessionSpec) {
    let is_ssh = matches!(spec.kind, Kind::Ssh { .. });
    let pane = TerminalPane::new(spec.clone(), state);
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    holder.append(&pane.root);
    let page = state.tabs.append(&holder);
    page.set_title(&spec.title);
    state.tabs.set_selected_page(&page);
    *state.active.borrow_mut() = Some(pane.clone());
    pane.terminal.grab_focus();
    schedule_refresh(state);
    if is_ssh {
        retry_remote(state, 20);
    }
}

fn close_pane(root: &gtk::Widget) {
    let Some(parent) = root.parent() else { return };
    let Some(paned) = parent.downcast_ref::<gtk::Paned>() else {
        return;
    };
    let target = root.clone();
    let closing_start = paned.start_child().as_ref() == Some(&target);
    // Detach the pane that stays before the paned goes away, or it is still
    // parented when we try to append it to the grandparent.
    let sibling = if closing_start {
        let child = paned.end_child();
        paned.set_end_child(None::<&gtk::Widget>);
        child
    } else {
        let child = paned.start_child();
        paned.set_start_child(None::<&gtk::Widget>);
        child
    };
    let Some(sibling) = sibling else { return };
    let Some(grand) = paned.parent() else { return };
    let paned_widget: gtk::Widget = paned.clone().upcast();
    if let Some(outer) = grand.downcast_ref::<gtk::Paned>() {
        if outer.start_child().as_ref() == Some(&paned_widget) {
            outer.set_start_child(Some(&sibling));
        } else {
            outer.set_end_child(Some(&sibling));
        }
    } else if let Some(holder) = grand.downcast_ref::<gtk::Box>() {
        holder.remove(paned);
        holder.append(&sibling);
    }
}

fn split_active(state: &Rc<AppState>, orientation: gtk::Orientation) {
    let spec = state
        .active
        .borrow()
        .as_ref()
        .map(|pane| pane.spec.clone());
    if let Some(spec) = spec {
        split_with_spec(state, spec, orientation);
    }
}

fn split_with_spec(state: &Rc<AppState>, spec: SessionSpec, orientation: gtk::Orientation) {
    let Some(pane) = state.active.borrow().clone() else {
        return;
    };
    let new_pane = TerminalPane::new(spec, state);
    let paned = gtk::Paned::builder()
        .orientation(orientation)
        .resize_start_child(true)
        .resize_end_child(true)
        .position(if orientation == gtk::Orientation::Horizontal {
            520
        } else {
            320
        })
        .build();

    let Some(parent) = pane.root.parent() else { return };
    if let Some(holder) = parent.downcast_ref::<gtk::Box>() {
        holder.remove(&pane.root);
        holder.append(&paned);
        paned.set_start_child(Some(&pane.root));
        paned.set_end_child(Some(&new_pane.root));
    } else if let Some(outer) = parent.downcast_ref::<gtk::Paned>() {
        let target: gtk::Widget = pane.root.clone().upcast();
        if outer.start_child().as_ref() == Some(&target) {
            outer.set_start_child(Some(&paned));
        } else {
            outer.set_end_child(Some(&paned));
        }
        paned.set_start_child(Some(&pane.root));
        paned.set_end_child(Some(&new_pane.root));
    } else {
        return;
    }
    *state.active.borrow_mut() = Some(new_pane.clone());
    new_pane.terminal.grab_focus();
    schedule_refresh(state);
}

fn launch_external(kind: &Kind, window: &adw::ApplicationWindow) {
    let (program, args): (&str, Vec<String>) = match kind {
        Kind::Rdp(host) => (
            "xfreerdp",
            vec![format!("/v:{host}"), "/dynamic-resolution".into()],
        ),
        Kind::Vnc(host) => ("vncviewer", vec![host.clone()]),
        _ => return,
    };
    if let Err(err) = std::process::Command::new(program).args(&args).spawn() {
        alert(
            window,
            "无法打开远程桌面",
            &format!("启动 {program} 失败：{err}\n请先安装对应的客户端。"),
        );
    }
}

// ---- Settings: servers and preset command groups ----

fn row_parts(row: &gtk::ListBoxRow) -> Vec<gtk::Entry> {
    let mut entries = Vec::new();
    let Some(child) = row.child() else { return entries };
    let Ok(line) = child.downcast::<gtk::Box>() else {
        return entries;
    };
    let mut widget = line.first_child();
    while let Some(current) = widget {
        if let Ok(entry) = current.clone().downcast::<gtk::Entry>() {
            entries.push(entry);
        }
        widget = current.next_sibling();
    }
    entries
}

fn empty_server() -> Server {
    Server {
        name: String::new(),
        kind: "ssh".into(),
        host: String::new(),
        port: String::new(),
        user: String::new(),
        password: String::new(),
        target: String::new(),
    }
}

fn add_server_row(list: &gtk::ListBox, server: &Server) {
    let row = gtk::ListBoxRow::new();
    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 4);
    vbox.set_margin_start(6);
    vbox.set_margin_end(6);
    vbox.set_margin_top(6);
    vbox.set_margin_bottom(6);

    let line1 = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let name_entry = gtk::Entry::new();
    name_entry.set_text(&server.name);
    name_entry.set_placeholder_text(Some("服务器名称"));
    name_entry.set_width_chars(14);
    let kind_dd = gtk::DropDown::from_strings(&["SSH", "Telnet", "串口", "RDP", "VNC"]);
    kind_dd.set_selected(match server.kind.as_str() {
        "telnet" => 1,
        "serial" => 2,
        "rdp" => 3,
        "vnc" => 4,
        _ => 0,
    });
    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
    remove.add_css_class("flat");
    remove.set_tooltip_text(Some("删除"));
    let row_clone = row.clone();
    let list_clone = list.clone();
    remove.connect_clicked(move |_| {
        list_clone.remove(&row_clone);
    });
    line1.append(&name_entry);
    line1.append(&kind_dd);
    line1.append(&remove);

    let line2 = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let host_entry = gtk::Entry::new();
    host_entry.set_text(&server.host);
    host_entry.set_placeholder_text(Some("IP / 主机 / 串口设备"));
    host_entry.set_hexpand(true);
    let port_entry = gtk::Entry::new();
    port_entry.set_text(&server.port);
    port_entry.set_placeholder_text(Some(match server.kind.as_str() {
        "serial" => "波特率",
        _ => "端口",
    }));
    port_entry.set_width_chars(8);
    let port_hint = port_entry.clone();
    kind_dd.connect_selected_notify(move |dd| {
        let (placeholder, default) = match dd.selected() {
            1 => ("端口", "23"),
            2 => ("波特率", "115200"),
            3 => ("端口", "3389"),
            4 => ("端口", "5900"),
            _ => ("端口", "22"),
        };
        port_hint.set_placeholder_text(Some(placeholder));
        if port_hint.text().is_empty() {
            port_hint.set_text(default);
        }
    });
    let user_entry = gtk::Entry::new();
    user_entry.set_text(&server.user);
    user_entry.set_placeholder_text(Some("用户名"));
    user_entry.set_width_chars(8);
    let password_entry = gtk::Entry::new();
    password_entry.set_text(&server.password);
    password_entry.set_placeholder_text(Some("密码"));
    password_entry.set_visibility(false);
    password_entry.set_width_chars(10);
    line2.append(&host_entry);
    line2.append(&port_entry);
    line2.append(&user_entry);
    line2.append(&password_entry);

    vbox.append(&line1);
    vbox.append(&line2);
    row.set_child(Some(&vbox));
    list.append(&row);
}

fn collect_server_entries(
    widget: &gtk::Widget,
    entries: &mut Vec<gtk::Entry>,
    dropdown: &mut Option<gtk::DropDown>,
) {
    if let Ok(entry) = widget.clone().downcast::<gtk::Entry>() {
        entries.push(entry);
        return;
    }
    if let Ok(dd) = widget.clone().downcast::<gtk::DropDown>() {
        *dropdown = Some(dd);
        return;
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        collect_server_entries(&current, entries, dropdown);
        child = current.next_sibling();
    }
}

fn collect_servers(list: &gtk::ListBox) -> Vec<Server> {
    let mut out = Vec::new();
    let mut index = 0;
    while let Some(row) = list.row_at_index(index) {
        if let Some(child) = row.child() {
            let mut entries = Vec::new();
            let mut dropdown = None;
            collect_server_entries(&child, &mut entries, &mut dropdown);
            if entries.len() >= 5 {
                let kind = match dropdown.map(|dd| dd.selected()).unwrap_or(0) {
                    1 => "telnet",
                    2 => "serial",
                    3 => "rdp",
                    4 => "vnc",
                    _ => "ssh",
                };
                out.push(Server {
                    name: entries[0].text().to_string(),
                    kind: kind.into(),
                    host: entries[1].text().to_string(),
                    port: entries[2].text().to_string(),
                    user: entries[3].text().to_string(),
                    password: entries[4].text().to_string(),
                    target: String::new(),
                });
            }
        }
        index += 1;
    }
    out
}

fn add_command_row(list: &gtk::ListBox, label: &str, command: &str) {
    let row = gtk::ListBoxRow::new();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    line.set_margin_start(6);
    line.set_margin_end(6);
    line.set_margin_top(4);
    line.set_margin_bottom(4);
    let label_entry = gtk::Entry::new();
    label_entry.set_text(label);
    label_entry.set_placeholder_text(Some("按钮名称"));
    label_entry.set_width_chars(10);
    let command_entry = gtk::Entry::new();
    command_entry.set_text(command);
    command_entry.set_placeholder_text(Some("实际发送的命令"));
    command_entry.set_hexpand(true);
    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
    remove.add_css_class("flat");
    let row_clone = row.clone();
    let list_clone = list.clone();
    remove.connect_clicked(move |_| {
        list_clone.remove(&row_clone);
    });
    line.append(&label_entry);
    line.append(&command_entry);
    line.append(&remove);
    row.set_child(Some(&line));
    list.append(&row);
}

fn collect_rows(list: &gtk::ListBox) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut index = 0;
    while let Some(row) = list.row_at_index(index) {
        let entries = row_parts(&row);
        if entries.len() >= 2 {
            out.push((entries[0].text().to_string(), entries[1].text().to_string()));
        }
        index += 1;
    }
    out
}

fn set_theme(state: &Rc<AppState>, theme: &str) {
    state.config.borrow_mut().theme = theme.to_string();
    config::save(&state.config.borrow().clone());
    apply_theme(state);
}

fn apply_theme(state: &Rc<AppState>) {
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

fn apply_styles(state: &Rc<AppState>) {
    let scale = state.config.borrow().scale_percent;
    apply_css(state, scale);
}

fn apply_css(state: &Rc<AppState>, scale_percent: f64) {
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
    state
        .dock_paned
        .set_position((340.0 * s).round() as i32);
}

fn show_about(window: &adw::ApplicationWindow) {
    let dialog = adw::AboutDialog::builder()
        .application_name("TermDeck")
        .application_icon("io.github.termdeck.TermDeck")
        .developer_name("SkyBlue0404")
        .website("https://github.com/SkyBlue0404")
        .build();
    dialog.present(Some(window));
}

fn open_settings(state: &Rc<AppState>) {
    let working = Rc::new(RefCell::new(state.config.borrow().clone()));

    let servers_list = gtk::ListBox::new();
    servers_list.add_css_class("boxed-list");
    for server in &working.borrow().servers {
        add_server_row(&servers_list, server);
    }

    let commands_list = gtk::ListBox::new();
    commands_list.add_css_class("boxed-list");
    let current_group = Rc::new(Cell::new(0usize));
    let group_dd = gtk::DropDown::from_strings(&["通用"]);

    let commit_commands = {
        let working = Rc::clone(&working);
        let commands_list = commands_list.clone();
        let current_group = Rc::clone(&current_group);
        Rc::new(move || {
            let index = current_group.get();
            let rows = collect_rows(&commands_list);
            if let Some(group) = working.borrow_mut().groups.get_mut(index) {
                group.commands = rows
                    .into_iter()
                    .map(|(label, command)| Preset { label, command })
                    .collect();
            }
        })
    };

    let fill_commands = {
        let working = Rc::clone(&working);
        let commands_list = commands_list.clone();
        move |index: usize| {
            while let Some(row) = commands_list.row_at_index(0) {
                commands_list.remove(&row);
            }
            if let Some(group) = working.borrow().groups.get(index) {
                for preset in &group.commands {
                    add_command_row(&commands_list, &preset.label, &preset.command);
                }
            }
        }
    };

    let refresh_group_dd = {
        let working = Rc::clone(&working);
        let group_dd = group_dd.clone();
        move || {
            let names: Vec<String> = working
                .borrow()
                .groups
                .iter()
                .map(|group| group.name.clone())
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            group_dd.set_model(Some(&gtk::StringList::new(&refs)));
        }
    };
    refresh_group_dd();
    fill_commands(0);

    let add_server = gtk::Button::with_label("添加服务器");
    let add_command = gtk::Button::with_label("添加命令");
    let add_group_entry = gtk::Entry::new();
    add_group_entry.set_placeholder_text(Some("新分组名称"));
    let add_group = gtk::Button::with_label("添加分组");
    let remove_group = gtk::Button::with_label("删除当前分组");

    let upload_check = gtk::CheckButton::with_label("上传");
    upload_check.set_active(working.borrow().show_upload);
    let download_check = gtk::CheckButton::with_label("下载");
    download_check.set_active(working.borrow().show_download);
    let delete_check = gtk::CheckButton::with_label("删除");
    delete_check.set_active(working.borrow().show_delete);
    let copy_check = gtk::CheckButton::with_label("复制");
    copy_check.set_active(working.borrow().show_copy);
    let cut_check = gtk::CheckButton::with_label("剪切");
    cut_check.set_active(working.borrow().show_cut);
    let paste_check = gtk::CheckButton::with_label("粘贴");
    paste_check.set_active(working.borrow().show_paste);
    let ops_title = gtk::Label::new(Some("文件操作按钮"));
    ops_title.set_xalign(0.0);
    ops_title.add_css_class("heading");
    let ops_line1 = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    ops_line1.append(&upload_check);
    ops_line1.append(&download_check);
    ops_line1.append(&delete_check);
    let ops_line2 = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    ops_line2.append(&copy_check);
    ops_line2.append(&cut_check);
    ops_line2.append(&paste_check);

    let scale_spin = gtk::SpinButton::with_range(50.0, 150.0, 1.0);
    scale_spin.set_value(working.borrow().scale_percent);
    scale_spin.set_numeric(true);
    let ui_title = gtk::Label::new(Some("界面"));
    ui_title.set_xalign(0.0);
    ui_title.add_css_class("heading");
    let font_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    font_line.append(&gtk::Label::new(Some("UI 缩放 (%)")));
    font_line.append(&scale_spin);

    let servers_title = gtk::Label::new(Some("服务器"));
    servers_title.set_xalign(0.0);
    servers_title.add_css_class("heading");
    let commands_title = gtk::Label::new(Some("预设命令"));
    commands_title.set_xalign(0.0);
    commands_title.add_css_class("heading");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.append(&servers_title);
    let password_note = gtk::Label::new(Some("密码以明文保存在本机 ~/.config/termdeck/config.json"));
    password_note.add_css_class("dim-label");
    password_note.set_xalign(0.0);
    content.append(&password_note);
    content.append(&servers_list);
    content.append(&add_server);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&commands_title);
    let group_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    group_line.append(&group_dd);
    group_line.append(&remove_group);
    content.append(&group_line);
    content.append(&commands_list);
    content.append(&add_command);
    let new_group_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    new_group_line.append(&add_group_entry);
    new_group_line.append(&add_group);
    content.append(&new_group_line);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&ops_title);
    content.append(&ops_line1);
    content.append(&ops_line2);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&ui_title);
    content.append(&font_line);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("取消");
    let save = gtk::Button::with_label("保存");
    save.add_css_class("suggested-action");
    buttons.append(&cancel);
    buttons.append(&save);
    content.append(&buttons);

    let scroller = gtk::ScrolledWindow::builder()
        .child(&content)
        .vexpand(true)
        .build();
    let dialog = adw::Dialog::builder().title("设置").child(&scroller).build();
    dialog.set_content_width(820);
    dialog.set_content_height(680);

    let original_scale = working.borrow().scale_percent;
    scale_spin.connect_value_changed({
        let state = Rc::clone(state);
        move |spin| apply_css(&state, spin.value())
    });
    cancel.connect_clicked({
        let state = Rc::clone(state);
        move |_| apply_css(&state, original_scale)
    });

    add_server.connect_clicked({
        let servers_list = servers_list.clone();
        move |_| add_server_row(&servers_list, &empty_server())
    });
    add_command.connect_clicked({
        let commands_list = commands_list.clone();
        move |_| add_command_row(&commands_list, "", "")
    });
    cancel.connect_clicked({
        let dialog = dialog.clone();
        move |_| {
            dialog.close();
        }
    });

    group_dd.connect_selected_notify({
        let commit_commands = Rc::clone(&commit_commands);
        let fill_commands = fill_commands.clone();
        let current_group = Rc::clone(&current_group);
        move |dd| {
            commit_commands();
            current_group.set(dd.selected() as usize);
            fill_commands(dd.selected() as usize);
        }
    });

    add_group.connect_clicked({
        let working = Rc::clone(&working);
        let add_group_entry = add_group_entry.clone();
        let refresh_group_dd = refresh_group_dd.clone();
        let group_dd = group_dd.clone();
        let fill_commands = fill_commands.clone();
        let current_group = Rc::clone(&current_group);
        move |_| {
            let name = add_group_entry.text().to_string();
            if name.is_empty() {
                return;
            }
            working.borrow_mut().groups.push(Group {
                name,
                commands: Vec::new(),
            });
            refresh_group_dd();
            let index = working.borrow().groups.len().saturating_sub(1);
            group_dd.set_selected(index as u32);
            current_group.set(index);
            fill_commands(index);
            add_group_entry.set_text("");
        }
    });

    remove_group.connect_clicked({
        let working = Rc::clone(&working);
        let refresh_group_dd = refresh_group_dd.clone();
        let group_dd = group_dd.clone();
        let fill_commands = fill_commands.clone();
        let current_group = Rc::clone(&current_group);
        move |_| {
            let index = current_group.get();
            if working.borrow().groups.len() <= 1 {
                return;
            }
            working.borrow_mut().groups.remove(index);
            let next = working.borrow().groups.len() - 1;
            refresh_group_dd();
            group_dd.set_selected(next as u32);
            current_group.set(next);
            fill_commands(next);
        }
    });

    save.connect_clicked({
        let state = Rc::clone(state);
        let working = Rc::clone(&working);
        let commit_commands = Rc::clone(&commit_commands);
        let servers_list = servers_list.clone();
        let dialog = dialog.clone();
        let scale_spin = scale_spin.clone();
        let upload_check = upload_check.clone();
        let download_check = download_check.clone();
        let delete_check = delete_check.clone();
        let copy_check = copy_check.clone();
        let cut_check = cut_check.clone();
        let paste_check = paste_check.clone();
        move |_| {
            commit_commands();
            let servers: Vec<Server> = collect_servers(&servers_list)
                .into_iter()
                .filter(|server| {
                    !server.name.trim().is_empty() || !server.host.trim().is_empty()
                })
                .collect();
            working.borrow_mut().servers = servers;
            working.borrow_mut().scale_percent = scale_spin.value();
            working.borrow_mut().show_upload = upload_check.is_active();
            working.borrow_mut().show_download = download_check.is_active();
            working.borrow_mut().show_delete = delete_check.is_active();
            working.borrow_mut().show_copy = copy_check.is_active();
            working.borrow_mut().show_cut = cut_check.is_active();
            working.borrow_mut().show_paste = paste_check.is_active();
            config::save(&working.borrow().clone());
            *state.config.borrow_mut() = working.borrow().clone();
            apply_theme(&state);
            update_selection_buttons(&state);
            update_local_buttons(&state);
            fill_servers(&state);
            fill_groups(&state);
            show_group(&state);
            dialog.close();
        }
    });

    dialog.present(Some(&state.window));
}
