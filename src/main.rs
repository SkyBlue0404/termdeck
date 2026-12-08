//! TermDeck — a terminal-first remote workspace.
//!
//! Layout: a file panel on the left, the terminal as the main surface on the
//! right, and a row of preset command buttons under it. The buttons type into
//! the terminal, the way a macro pad would, so the workflow stays command
//! first and the file panel is there when a transfer is needed.

use adw::prelude::*;
use gtk::{gio, glib};
use vte4::prelude::*;

/// Preset commands shown under the terminal: (command, button label).
const QUICK_COMMANDS: &[(&str, &str)] = &[
    ("pwd", "当前目录"),
    ("ls -la", "列出全部"),
    ("df -h", "磁盘"),
    ("free -h", "内存"),
    ("top", "进程"),
    ("git status", "Git 状态"),
];

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("io.github.termdeck.TermDeck")
        .build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &adw::Application) {
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("TermDeck", "终端工作台");
    header.set_title_widget(Some(&title));

    let terminal = vte4::Terminal::new();
    terminal.set_hexpand(true);
    terminal.set_vexpand(true);
    terminal.set_scrollback_lines(10_000);
    terminal.set_cursor_blink_mode(vte4::CursorBlinkMode::On);
    spawn_shell(&terminal);

    let terminal_scroller = gtk::ScrolledWindow::builder()
        .child(&terminal)
        .vexpand(true)
        .build();

    let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
    right.append(&terminal_scroller);
    right.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    right.append(&quick_commands(&terminal));

    let left = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let files_title = gtk::Label::new(Some("文件"));
    files_title.set_xalign(0.0);
    files_title.add_css_class("heading");
    files_title.set_margin_start(10);
    files_title.set_margin_end(10);
    files_title.set_margin_top(8);
    files_title.set_margin_bottom(8);
    left.append(&files_title);
    left.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    left.append(&local_files());

    let split = gtk::Paned::builder()
        .orientation(gtk::Orientation::Horizontal)
        .start_child(&left)
        .end_child(&right)
        .position(320)
        .resize_start_child(false)
        .shrink_start_child(false)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&split));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("TermDeck")
        .default_width(1200)
        .default_height(760)
        .content(&toolbar)
        .build();
    window.present();
    terminal.grab_focus();
}

/// The row of preset command buttons. Each one types its command into the
/// terminal and leaves the cursor there, so it can be edited before Enter if
/// the command takes arguments.
fn quick_commands(terminal: &vte4::Terminal) -> gtk::ScrolledWindow {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_margin_start(8);
    row.set_margin_end(8);
    row.set_margin_top(6);
    row.set_margin_bottom(6);

    for (command, label) in QUICK_COMMANDS {
        let button = gtk::Button::with_label(label);
        button.set_tooltip_text(Some(command));
        button.add_css_class("pill");
        let terminal = terminal.clone();
        let command = command.to_string();
        button.connect_clicked(move |_| {
            // One click runs the command, as the preset pads in MobaXterm do.
            terminal.feed_child(format!("{command}\n").as_bytes());
            terminal.grab_focus();
        });
        row.append(&button);
    }

    gtk::ScrolledWindow::builder()
        .child(&row)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .build()
}

/// A first look at the local home folder. A remote file panel (SFTP/SCP)
/// comes next; this keeps the layout honest until that backend is in.
fn local_files() -> gtk::ScrolledWindow {
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");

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
        line.set_margin_top(5);
        line.set_margin_bottom(5);
        let icon = gtk::Image::from_icon_name(if is_dir {
            "folder-symbolic"
        } else {
            "text-x-generic-symbolic"
        });
        let label = gtk::Label::new(Some(&name));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.append(&icon);
        line.append(&label);
        row.set_child(Some(&line));
        list.append(&row);
    }

    gtk::ScrolledWindow::builder()
        .child(&list)
        .vexpand(true)
        .build()
}

/// Start the user's login shell in the home folder.
fn spawn_shell(terminal: &vte4::Terminal) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    let home = glib::home_dir();
    let cwd = home.to_str().map(str::to_owned);
    terminal.spawn_async(
        vte4::PtyFlags::DEFAULT,
        cwd.as_deref(),
        &[shell.as_str()],
        &[],
        glib::SpawnFlags::DEFAULT,
        || {},
        -1,
        None::<&gio::Cancellable>,
        |result| {
            if let Err(err) = result {
                eprintln!("termdeck: could not start the shell: {err}");
            }
        },
    );
}
