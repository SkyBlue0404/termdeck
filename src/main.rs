//! TermDeck — a terminal-first remote workspace.
//!
//! Layout: a file panel on the left, the terminal filling the rest, preset
//! command buttons underneath (grouped per project), and session tabs with
//! WindTerm-style horizontal and vertical splits.
//!
//! SSH sessions share one OpenSSH control socket, so the file panel can list,
//! download and upload over the connection the terminal already logged in,
//! without asking for a password again.

mod config;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use vte4::prelude::*;

use config::{Config, Group};

#[derive(Clone)]
enum Kind {
    Local,
    Ssh { control: String, dest: String },
    Telnet,
    Serial,
    Rdp(String),
    Vnc(String),
}

/// What a pane runs: the argv, where to start it, and what it talks to.
#[derive(Clone)]
struct SessionSpec {
    title: String,
    argv: Vec<String>,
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
            cwd: glib::home_dir().to_str().map(str::to_owned),
        }
    }

    /// One line in the new-session box:
    /// `ssh user@host`, `telnet host 23`, `serial /dev/ttyUSB0 115200`,
    /// `rdp host`, `vnc host`, or empty for a local shell.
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
                    cwd: None,
                }
            }
            "rdp" => {
                let host = rest.first().copied().unwrap_or("localhost").to_string();
                Self {
                    title: host.clone(),
                    argv: Vec::new(),
                    kind: Kind::Rdp(host),
                    cwd: None,
                }
            }
            "vnc" => {
                let host = rest.first().copied().unwrap_or("localhost").to_string();
                Self {
                    title: host.clone(),
                    argv: Vec::new(),
                    kind: Kind::Vnc(host),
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
                    cwd: None,
                }
            }
        }
    }
}

struct AppState {
    window: adw::ApplicationWindow,
    tabs: adw::TabView,
    /// The terminal that last had the keyboard; presets and file actions go
    /// there.
    active: RefCell<Option<Rc<TerminalPane>>>,
    config: RefCell<Config>,
    preset_row: gtk::Box,
    group_dd: gtk::DropDown,
    file_list: gtk::ListBox,
    path_label: gtk::Label,
    remote_cwd: RefCell<String>,
    transfer_tx: mpsc::Sender<String>,
}

struct TerminalPane {
    root: gtk::ScrolledWindow,
    terminal: vte4::Terminal,
    spec: SessionSpec,
}

impl TerminalPane {
    fn new(spec: SessionSpec, state: &Rc<AppState>) -> Rc<Self> {
        let terminal = vte4::Terminal::new();
        terminal.set_hexpand(true);
        terminal.set_vexpand(true);
        terminal.set_scrollback_lines(10_000);
        terminal.set_cursor_blink_mode(vte4::CursorBlinkMode::On);

        let root = gtk::ScrolledWindow::builder()
            .child(&terminal)
            .hexpand(true)
            .vexpand(true)
            .build();

        let pane = Rc::new(Self {
            root,
            terminal,
            spec,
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
        self.terminal.spawn_async(
            vte4::PtyFlags::DEFAULT,
            self.spec.cwd.as_deref(),
            &args,
            &[],
            glib::SpawnFlags::DEFAULT,
            || {},
            -1,
            None::<&gio::Cancellable>,
            |result| {
                if let Err(err) = result {
                    eprintln!("termdeck: could not start the session: {err}");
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

fn build_ui(app: &adw::Application) {
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("TermDeck", "");
    header.set_title_widget(Some(&title));

    let new_button = gtk::Button::from_icon_name("tab-new-symbolic");
    new_button.set_tooltip_text(Some("新会话"));
    header.pack_start(&new_button);

    let split_h = gtk::Button::from_icon_name("view-dual-symbolic");
    split_h.set_tooltip_text(Some("左右分屏"));
    header.pack_end(&split_h);

    let split_v = gtk::Button::from_icon_name("view-grid-symbolic");
    split_v.set_tooltip_text(Some("上下分屏"));
    header.pack_end(&split_v);

    let tabs = adw::TabView::new();
    tabs.set_vexpand(true);
    let tab_bar = adw::TabBar::new();
    tab_bar.set_view(Some(&tabs));

    // Left dock: a path header with upload/refresh, then the listing.
    let path_label = gtk::Label::new(Some("本地 · ~"));
    path_label.set_xalign(0.0);
    path_label.set_hexpand(true);
    path_label.set_ellipsize(gtk::pango::EllipsizeMode::Start);

    let upload_button = gtk::Button::from_icon_name("document-send-symbolic");
    upload_button.set_tooltip_text(Some("上传到远程目录"));
    upload_button.add_css_class("flat");

    let refresh_button = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh_button.set_tooltip_text(Some("刷新"));
    refresh_button.add_css_class("flat");

    let dock_header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    dock_header.set_margin_start(10);
    dock_header.set_margin_end(6);
    dock_header.set_margin_top(6);
    dock_header.set_margin_bottom(6);
    dock_header.append(&path_label);
    dock_header.append(&upload_button);
    dock_header.append(&refresh_button);

    let file_list = gtk::ListBox::new();
    file_list.add_css_class("navigation-sidebar");
    file_list.set_activate_on_single_click(false);
    let file_scroller = gtk::ScrolledWindow::builder()
        .child(&file_list)
        .vexpand(true)
        .build();

    let dock = gtk::Box::new(gtk::Orientation::Vertical, 0);
    dock.append(&dock_header);
    dock.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    dock.append(&file_scroller);

    let tabs_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    tabs_box.append(&tab_bar);
    tabs_box.append(&tabs);

    let terminal_area = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&dock)
        .end_child(&tabs_box)
        .position(310)
        .resize_start_child(false)
        .shrink_start_child(false)
        .build();

    // The preset bar: a group selector, then that group's buttons.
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

    let (transfer_tx, transfer_rx) = mpsc::channel::<String>();

    let state = Rc::new(AppState {
        window: window.clone(),
        tabs: tabs.clone(),
        active: RefCell::new(None),
        config: RefCell::new(config::load()),
        preset_row: preset_row.clone(),
        group_dd: group_dd.clone(),
        file_list: file_list.clone(),
        path_label: path_label.clone(),
        remote_cwd: RefCell::new(".".into()),
        transfer_tx,
    });

    // Show transfer results without blocking the UI thread.
    glib::timeout_add_local(Duration::from_millis(200), {
        let window = window.clone();
        move || {
            while let Ok(message) = transfer_rx.try_recv() {
                let dialog =
                    adw::AlertDialog::new(Some("传输完成"), Some(message.as_str()));
                dialog.present(Some(&window));
            }
            glib::ControlFlow::Continue
        }
    });

    new_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| new_session(&state)
    });
    split_h.connect_clicked({
        let state = Rc::clone(&state);
        move |_| split_active(&state, gtk::Orientation::Horizontal)
    });
    split_v.connect_clicked({
        let state = Rc::clone(&state);
        move |_| split_active(&state, gtk::Orientation::Vertical)
    });
    refresh_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| refresh_panel(&state)
    });
    upload_button.connect_clicked({
        let state = Rc::clone(&state);
        move |_| upload_to_remote(&state)
    });

    fill_groups(&state);
    group_dd.connect_selected_notify({
        let state = Rc::clone(&state);
        move |_| show_group(&state)
    });
    show_group(&state);

    tabs.connect_selected_page_notify({
        let state = Rc::clone(&state);
        move |_| {
            *state.remote_cwd.borrow_mut() = ".".into();
            schedule_refresh(&state);
        }
    });

    open_tab(&state, SessionSpec::local());
    window.present();
}

fn schedule_refresh(state: &Rc<AppState>) {
    let state = Rc::clone(state);
    glib::idle_add_local_once(move || refresh_panel(&state));
}

fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', r#"'\''"#))
}

fn clear_list(list: &gtk::ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}

fn add_row(
    state: &Rc<AppState>,
    name: &str,
    is_dir: bool,
    action: Option<Box<dyn Fn() + 'static>>,
) {
    let row = gtk::ListBoxRow::new();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.set_margin_start(10);
    line.set_margin_end(10);
    line.set_margin_top(4);
    line.set_margin_bottom(4);
    line.append(&gtk::Image::from_icon_name(if is_dir {
        "folder-symbolic"
    } else {
        "text-x-generic-symbolic"
    }));
    let label = gtk::Label::new(Some(name));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&label);
    row.set_child(Some(&line));
    if let Some(action) = action {
        row.set_activatable(true);
        row.connect_activate(move |_| action());
    }
    state.file_list.append(&row);
}

fn active_kind(state: &Rc<AppState>) -> Option<Kind> {
    state
        .active
        .borrow()
        .as_ref()
        .map(|pane| pane.spec.kind.clone())
}

fn refresh_panel(state: &Rc<AppState>) {
    clear_list(&state.file_list);
    match active_kind(state) {
        Some(Kind::Ssh { control, dest }) => show_remote(state, &control, &dest),
        _ => show_local(state),
    }
}

fn show_local(state: &Rc<AppState>) {
    state.path_label.set_text("本地 · ~");
    let home = glib::home_dir();
    let mut entries: Vec<_> = std::fs::read_dir(&home)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    entries.sort_by_key(|entry| {
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        (!is_dir, entry.file_name())
    });
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let action = if is_dir {
            let state = Rc::clone(state);
            let path = entry.path().to_string_lossy().to_string();
            Some(Box::new(move || {
                if let Some(pane) = state.active.borrow().clone() {
                    pane.terminal
                        .feed_child(format!("cd {} && ls\n", shell_quote(&path)).as_bytes());
                }
            }) as Box<dyn Fn()>)
        } else {
            None
        };
        add_row(state, &name, is_dir, action);
    }
}

fn show_remote(state: &Rc<AppState>, control: &str, dest: &str) {
    let cwd = state.remote_cwd.borrow().clone();
    state.path_label.set_text(&format!("远程 · {cwd}"));
    let command = format!("cd -- {} && ls -1p", shell_quote(&cwd));
    let output = std::process::Command::new("ssh")
        .args(["-S", control, "-T", dest, "--", &command])
        .output();

    match output {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                let line = line.trim_end();
                if line.is_empty() || line == "./" || line == "../" {
                    continue;
                }
                let is_dir = line.ends_with('/');
                let name = line.trim_end_matches('/').to_string();
                let action: Option<Box<dyn Fn()>> = if is_dir {
                    let state = Rc::clone(state);
                    let control = control.to_string();
                    let dest = dest.to_string();
                    let path = if cwd == "." {
                        format!("./{name}")
                    } else {
                        format!("{}/{}", cwd.trim_end_matches('/'), name)
                    };
                    Some(Box::new(move || {
                        *state.remote_cwd.borrow_mut() = path.clone();
                        show_remote(&state, &control, &dest);
                    }))
                } else {
                    let state = Rc::clone(state);
                    let control = control.to_string();
                    let dest = dest.to_string();
                    let path = if cwd == "." {
                        format!("./{name}")
                    } else {
                        format!("{}/{}", cwd.trim_end_matches('/'), name)
                    };
                    Some(Box::new(move || {
                        download(&state, &control, &dest, &path);
                    }))
                };
                add_row(state, &name, is_dir, action);
            }
        }
        Ok(output) => {
            let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
            add_row(
                state,
                &format!("无法列出远程目录：{message}"),
                false,
                None,
            );
        }
        Err(err) => add_row(state, &format!("无法运行 ssh：{err}"), false, None),
    }
}

fn download(state: &Rc<AppState>, control: &str, dest: &str, remote_path: &str) {
    let target_dir = glib::home_dir().join("Downloads");
    let tx = state.transfer_tx.clone();
    let control = control.to_string();
    let dest = dest.to_string();
    let remote = remote_path.to_string();
    std::thread::spawn(move || {
        let result = std::process::Command::new("scp")
            .arg("-o")
            .arg(format!("ControlPath={control}"))
            .arg(format!("{dest}:{}", shell_quote(&remote)))
            .arg(&target_dir)
            .output();
        let message = match result {
            Ok(output) if output.status.success() => {
                format!("已下载到 {}", target_dir.display())
            }
            Ok(output) => format!(
                "下载失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(err) => format!("下载失败：{err}"),
        };
        let _ = tx.send(message);
    });
}

fn upload_to_remote(state: &Rc<AppState>) {
    let Some(Kind::Ssh { control, dest }) = active_kind(state) else {
        let dialog = adw::AlertDialog::new(
            Some("上传"),
            Some("当前会话不是 SSH，文件面板没有远程目录。"),
        );
        dialog.present(Some(&state.window));
        return;
    };
    let cwd = state.remote_cwd.borrow().clone();
    let dialog = gtk::FileDialog::builder().title("上传到远程目录").build();
    let window = state.window.clone();
    let state = Rc::clone(state);
    dialog.open(
        Some(&window),
        None::<&gio::Cancellable>,
        move |result| {
            let Ok(file) = result else { return };
            let Some(path) = file.path() else { return };
            let tx = state.transfer_tx.clone();
            let remote_dir = if cwd == "." {
                ".".to_string()
            } else {
                cwd.clone()
            };
            let control = control.clone();
            let dest = dest.clone();
            std::thread::spawn(move || {
                let result = std::process::Command::new("scp")
                    .arg("-o")
                    .arg(format!("ControlPath={control}"))
                    .arg(&path)
                    .arg(format!("{dest}:{}/", shell_quote(&remote_dir)))
                    .output();
                let message = match result {
                    Ok(output) if output.status.success() => {
                        format!("已上传 {}", path.display())
                    }
                    Ok(output) => format!(
                        "上传失败：{}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                    Err(err) => format!("上传失败：{err}"),
                };
                let _ = tx.send(message);
            });
        },
    );
}

fn fill_groups(state: &Rc<AppState>) {
    let config = state.config.borrow();
    let names: Vec<&str> = config
        .groups
        .iter()
        .map(|group| group.name.as_str())
        .collect();
    let model = gtk::StringList::new(&names);
    state.group_dd.set_model(Some(&model));
    state.group_dd.set_selected(0);
}

fn selected_group(state: &Rc<AppState>) -> Option<Group> {
    let config = state.config.borrow();
    config
        .groups
        .get(state.group_dd.selected() as usize)
        .cloned()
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
        let pane_state = Rc::clone(state);
        let command = preset.command.clone();
        button.connect_clicked(move |_| {
            if let Some(pane) = pane_state.active.borrow().clone() {
                pane.terminal
                    .feed_child(format!("{command}\n").as_bytes());
                pane.terminal.grab_focus();
            }
        });
        state.preset_row.append(&button);
    }
}

fn open_tab(state: &Rc<AppState>, spec: SessionSpec) {
    let pane = TerminalPane::new(spec.clone(), state);
    // The tab's child is always a one-child box: splitting replaces that
    // child with a paned, so the parent type stays predictable.
    let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    holder.append(&pane.root);
    let page = state.tabs.append(&holder);
    page.set_title(&spec.title);
    state.tabs.set_selected_page(&page);
    *state.active.borrow_mut() = Some(pane.clone());
    pane.terminal.grab_focus();
    schedule_refresh(state);
}

fn split_active(state: &Rc<AppState>, orientation: gtk::Orientation) {
    let Some(pane) = state.active.borrow().clone() else {
        return;
    };
    let new_pane = TerminalPane::new(pane.spec.clone(), state);
    let paned = gtk::Paned::builder()
        .orientation(orientation)
        .resize_start_child(true)
        .resize_end_child(true)
        .build();

    let Some(parent) = pane.root.parent() else {
        return;
    };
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
        let dialog = adw::AlertDialog::new(
            Some("无法打开远程桌面"),
            Some(format!("启动 {program} 失败：{err}\n请先安装对应的客户端。").as_str()),
        );
        dialog.present(Some(window));
    }
}

fn new_session(state: &Rc<AppState>) {
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(
        "ssh user@host / telnet host 23 / serial /dev/ttyUSB0 115200 / rdp host / vnc host（留空为本地）",
    ));

    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 12);
    box_.set_margin_top(12);
    box_.set_margin_bottom(12);
    box_.set_margin_start(12);
    box_.set_margin_end(12);
    box_.append(&entry);

    let connect = gtk::Button::with_label("连接");
    connect.add_css_class("suggested-action");
    connect.set_halign(gtk::Align::End);
    box_.append(&connect);

    let dialog = adw::Dialog::builder()
        .title("新会话")
        .child(&box_)
        .build();

    let do_connect = {
        let state = Rc::clone(state);
        let entry = entry.clone();
        let dialog = dialog.clone();
        move || {
            let spec = SessionSpec::parse(&entry.text());
            match &spec.kind {
                Kind::Rdp(_) | Kind::Vnc(_) => {
                    launch_external(&spec.kind, &state.window);
                }
                _ => open_tab(&state, spec),
            }
            dialog.close();
        }
    };
    connect.connect_clicked({
        let do_connect = do_connect.clone();
        move |_| do_connect()
    });
    entry.connect_activate({
        let do_connect = do_connect.clone();
        move |_| do_connect()
    });

    dialog.present(Some(&state.window));
}
