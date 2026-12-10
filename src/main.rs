//! TermDeck — a terminal-first remote workspace.
//!
//! Saved servers sit at the top; the terminal fills the middle; preset
//! command buttons run underneath. The left dock shows the local folder and,
//! once an SSH session is up, the remote folder on the same connection.

mod app;
pub(crate) mod config;
mod files;
mod panes;
mod servers;
mod session;
mod terminal;
mod theme;

pub(crate) use app::*;
pub(crate) use files::*;
pub(crate) use panes::*;
pub(crate) use servers::*;
pub(crate) use session::*;
pub(crate) use terminal::*;
pub(crate) use theme::*;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::mpsc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use vte4::prelude::*;

use config::{Config, Group, Preset, Server};

#[derive(Clone)]
pub(crate) enum Kind {
    Local,
    Ssh { control: String, dest: String },
    Telnet,
    Serial,
    Rdp(String),
    Vnc(String),
}

#[derive(Clone)]
pub(crate) struct SessionSpec {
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
    pub(crate) fn local() -> Self {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        Self {
            title: "本地".into(),
            argv: vec![shell],
            kind: Kind::Local,
            env: Vec::new(),
            cwd: glib::home_dir().to_str().map(str::to_owned),
        }
    }

    pub(crate) fn parse(line: &str) -> Self {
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
    listing_tx: mpsc::Sender<RemoteListing>,
    listing_gen: Cell<u64>,
    listing_pending: Cell<bool>,
    listing_ok: Cell<bool>,
    listing_endpoint: RefCell<Option<(String, String)>>,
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
    pub(crate) fn new(spec: SessionSpec, state: &Rc<AppState>) -> Rc<Self> {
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

    pub(crate) fn spawn(&self) {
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
