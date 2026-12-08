//! TermDeck — a terminal-first remote workspace.
//!
//! Layout: a file panel on the left, the terminal filling the rest, preset
//! command buttons underneath (grouped per project), and session tabs with
//! WindTerm-style horizontal and vertical splits.

mod config;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use vte4::prelude::*;

use config::{Config, Group};

/// What a pane runs: the argv, and the title of the tab it opened from.
#[derive(Clone)]
struct SessionSpec {
    title: String,
    argv: Vec<String>,
}

impl SessionSpec {
    fn local() -> Self {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        Self {
            title: "本地".into(),
            argv: vec![shell],
        }
    }

    /// One line in the new-session box:
    /// `ssh user@host`, `telnet host 23`, `serial /dev/ttyUSB0 115200`,
    /// or empty for a local shell.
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
                let argv: Vec<String> = ["ssh"]
                    .iter()
                    .chain(rest.iter())
                    .map(|word| (*word).to_string())
                    .collect();
                let title = rest.last().copied().unwrap_or("ssh").to_string();
                Self { title, argv }
            }
            "telnet" => {
                let argv: Vec<String> = ["telnet"]
                    .iter()
                    .chain(rest.iter())
                    .map(|word| (*word).to_string())
                    .collect();
                let title = rest.first().copied().unwrap_or("telnet").to_string();
                Self { title, argv }
            }
            "serial" | "picocom" => {
                let device = rest.first().copied().unwrap_or("/dev/ttyUSB0");
                let baud = rest.get(1).copied().unwrap_or("115200");
                Self {
                    title: device.to_string(),
                    argv: vec!["picocom".into(), "-b".into(), baud.into(), device.into()],
                }
            }
            _ => Self {
                title: first.to_string(),
                argv: vec!["ssh".into(), line.to_string()],
            },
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
            move |_| *state.active.borrow_mut() = Some(pane.clone())
        });
        pane.terminal.add_controller(focus);

        pane.spawn();
        pane
    }

    fn spawn(&self) {
        let args: Vec<&str> = self.spec.argv.iter().map(String::as_str).collect();
        self.terminal.spawn_async(
            vte4::PtyFlags::DEFAULT,
            None,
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

    let split_h = gtk::Button::with_label("左右分屏");
    split_h.set_tooltip_text(Some("把当前终端左右复制一份"));
    header.pack_end(&split_h);

    let split_v = gtk::Button::with_label("上下分屏");
    split_v.set_tooltip_text(Some("把当前终端上下复制一份"));
    header.pack_end(&split_v);

    let tabs = adw::TabView::new();
    tabs.set_vexpand(true);

    // The left file dock.
    let file_list = gtk::ListBox::new();
    file_list.add_css_class("navigation-sidebar");
    file_list.set_activate_on_single_click(false);
    let file_scroller = gtk::ScrolledWindow::builder()
        .child(&file_list)
        .vexpand(true)
        .build();
    let dock = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let files_title = gtk::Label::new(Some("文件"));
    files_title.set_xalign(0.0);
    files_title.add_css_class("heading");
    files_title.set_margin_start(10);
    files_title.set_margin_end(10);
    files_title.set_margin_top(8);
    files_title.set_margin_bottom(8);
    dock.append(&files_title);
    dock.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    dock.append(&file_scroller);

    // AdwTabView keeps the pages; AdwTabBar draws the switchable tabs.
    let tab_bar = adw::TabBar::new();
    tab_bar.set_view(Some(&tabs));
    let tabs_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    tabs_box.append(&tab_bar);
    tabs_box.append(&tabs);

    let terminal_area = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&dock)
        .end_child(&tabs_box)
        .position(300)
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

    let state = Rc::new(AppState {
        window: window.clone(),
        tabs: tabs.clone(),
        active: RefCell::new(None),
        config: RefCell::new(config::load()),
        preset_row: preset_row.clone(),
        group_dd: group_dd.clone(),
        file_list: file_list.clone(),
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

    fill_groups(&state);
    group_dd.connect_selected_notify({
        let state = Rc::clone(&state);
        move |_| show_group(&state)
    });
    show_group(&state);
    fill_files(&state);

    open_tab(&state, SessionSpec::local());
    window.present();
}

fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', r#"'\''"#))
}

fn fill_files(state: &Rc<AppState>) {
    let list = &state.file_list;
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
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
        let label = gtk::Label::new(Some(&name));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.append(&label);
        row.set_child(Some(&line));
        if is_dir {
            row.set_activatable(true);
            let path = entry.path().to_string_lossy().to_string();
            let state = Rc::clone(state);
            row.connect_activate(move |_| {
                if let Some(pane) = state.active.borrow().clone() {
                    pane.terminal
                        .feed_child(format!("cd {} && ls\n", shell_quote(&path)).as_bytes());
                }
            });
        }
        list.append(&row);
    }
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
                pane.terminal.feed_child(format!("{command}\n").as_bytes());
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
}

fn new_session(state: &Rc<AppState>) {
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(
        "ssh user@host / telnet host 23 / serial /dev/ttyUSB0 115200（留空为本地）",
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
            open_tab(&state, SessionSpec::parse(&entry.text()));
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
