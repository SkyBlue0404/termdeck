//! Saved servers, preset command groups, and the settings dialog.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib};
use vte4::prelude::*;

use crate::*;

pub(crate) fn fill_servers(state: &Rc<AppState>) {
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

pub(crate) fn fill_groups(state: &Rc<AppState>) {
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

pub(crate) fn selected_group(state: &Rc<AppState>) -> Option<Group> {
    let config = state.config.borrow();
    config
        .groups
        .get(state.group_dd.selected() as usize)
        .cloned()
}

pub(crate) fn attach_server_menu(button: &gtk::Button, state: Rc<AppState>, spec: SessionSpec) {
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
            split_with_spec(
                &split_state,
                split_spec.clone(),
                gtk::Orientation::Horizontal,
            );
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

pub(crate) fn show_group(state: &Rc<AppState>) {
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
                let terminal = pane.terminal.clone();
                let lines: Vec<String> = command.lines().map(str::to_string).collect();
                if lines.is_empty() {
                    terminal.feed_child(b"\n");
                } else {
                    for (index, line) in lines.into_iter().enumerate() {
                        let terminal = terminal.clone();
                        glib::timeout_add_local_once(
                            Duration::from_millis(120 * index as u64),
                            move || {
                                terminal.feed_child(format!("{line}\n").as_bytes());
                            },
                        );
                    }
                }
                pane.terminal.grab_focus();
            }
        });
        state.preset_row.append(&button);
    }
}

#[allow(dead_code)]
pub(crate) fn row_parts(row: &gtk::ListBoxRow) -> Vec<gtk::Entry> {
    let mut entries = Vec::new();
    let Some(child) = row.child() else {
        return entries;
    };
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

#[allow(dead_code)]
pub(crate) fn empty_server() -> Server {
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

fn attach_field(
    grid: &gtk::Grid,
    label: &str,
    widget: &impl IsA<gtk::Widget>,
    row: i32,
) {
    let text = gtk::Label::new(Some(label));
    text.add_css_class("field-label");
    text.set_xalign(1.0);
    grid.attach(&text, 0, row, 1, 1);
    grid.attach(widget, 1, row, 1, 1);
}

#[allow(dead_code)]
pub(crate) fn add_server_row(list: &gtk::ListBox, server: &Server) {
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

#[allow(dead_code)]
pub(crate) fn collect_server_entries(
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

#[allow(dead_code)]
pub(crate) fn collect_servers(list: &gtk::ListBox) -> Vec<Server> {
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

#[allow(dead_code)]
pub(crate) fn add_command_row(list: &gtk::ListBox, label: &str, command: &str) {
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
    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
    remove.add_css_class("flat");
    let row_clone = row.clone();
    let list_clone = list.clone();
    remove.connect_clicked(move |_| {
        list_clone.remove(&row_clone);
    });
    line.append(&label_entry);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    line.append(&spacer);
    line.append(&remove);

    let buffer = gtk::TextBuffer::new(None);
    buffer.set_text(command);
    let view = gtk::TextView::with_buffer(&buffer);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_top_margin(4);
    view.set_bottom_margin(4);
    view.set_left_margin(4);
    view.set_right_margin(4);
    let scroller = gtk::ScrolledWindow::builder()
        .child(&view)
        .height_request(64)
        .build();

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 4);
    vbox.set_margin_start(6);
    vbox.set_margin_end(6);
    vbox.set_margin_top(4);
    vbox.set_margin_bottom(4);
    vbox.append(&line);
    vbox.append(&scroller);
    row.set_child(Some(&vbox));
    list.append(&row);
}

#[allow(dead_code)]
pub(crate) fn collect_rows(list: &gtk::ListBox) -> Vec<(String, String)> {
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

#[allow(dead_code)]
fn first_entry(widget: &gtk::Widget) -> Option<gtk::Entry> {
    if let Ok(entry) = widget.clone().downcast::<gtk::Entry>() {
        return Some(entry);
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = first_entry(&current) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

#[allow(dead_code)]
fn first_text_view(widget: &gtk::Widget) -> Option<gtk::TextView> {
    if let Ok(view) = widget.clone().downcast::<gtk::TextView>() {
        return Some(view);
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = first_text_view(&current) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

#[allow(dead_code)]
pub(crate) fn collect_commands(list: &gtk::ListBox) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut index = 0;
    while let Some(row) = list.row_at_index(index) {
        if let Some(child) = row.child() {
            let label = first_entry(&child)
                .map(|entry| entry.text().to_string())
                .unwrap_or_default();
            let command = first_text_view(&child)
                .map(|view| {
                    view.buffer()
                        .text(&view.buffer().start_iter(), &view.buffer().end_iter(), true)
                        .to_string()
                })
                .unwrap_or_default();
            if !label.is_empty() || !command.is_empty() {
                out.push((label, command));
            }
        }
        index += 1;
    }
    out
}

pub(crate) fn open_settings(state: &Rc<AppState>) {
    let working = Rc::new(RefCell::new(state.config.borrow().clone()));

    // ---- Servers: list on the left, one editor on the right ----
    let servers_data: Rc<RefCell<Vec<Server>>> =
        Rc::new(RefCell::new(working.borrow().servers.clone()));
    let current_server = Rc::new(Cell::new(-1i32));
    let server_loading = Rc::new(Cell::new(false));

    let servers_list = gtk::ListBox::new();
    servers_list.add_css_class("navigation-sidebar");
    servers_list.set_activate_on_single_click(true);
    let servers_scroller = gtk::ScrolledWindow::builder()
        .child(&servers_list)
        .width_request(180)
        .height_request(150)
        .build();

    let s_name = gtk::Entry::new();
    s_name.set_placeholder_text(Some("服务器名称"));
    let s_kind = gtk::DropDown::from_strings(&["SSH", "Telnet", "串口", "RDP", "VNC"]);
    let s_host = gtk::Entry::new();
    s_host.set_placeholder_text(Some("IP / 主机 / 串口设备"));
    s_host.set_hexpand(true);
    let s_port = gtk::Entry::new();
    s_port.set_placeholder_text(Some("端口"));
    s_port.set_width_chars(8);
    let s_user = gtk::Entry::new();
    s_user.set_placeholder_text(Some("用户名"));
    s_user.set_width_chars(10);
    let s_pass = gtk::Entry::new();
    s_pass.set_placeholder_text(Some("密码"));
    s_pass.set_visibility(false);
    s_pass.set_width_chars(12);

    let server_grid = gtk::Grid::builder()
        .row_spacing(6)
        .column_spacing(10)
        .build();
    server_grid.set_hexpand(true);
    attach_field(&server_grid, "名称", &s_name, 0);
    attach_field(&server_grid, "类型", &s_kind, 1);
    attach_field(&server_grid, "主机", &s_host, 2);
    attach_field(&server_grid, "端口", &s_port, 3);
    attach_field(&server_grid, "用户名", &s_user, 4);
    attach_field(&server_grid, "密码", &s_pass, 5);
    let port_hint = gtk::Label::new(Some("串口连接时填波特率"));
    port_hint.add_css_class("dim-label");
    port_hint.set_xalign(0.0);
    server_grid.attach(&port_hint, 1, 6, 1, 1);
    let server_editor = gtk::Box::new(gtk::Orientation::Vertical, 6);
    server_editor.set_hexpand(true);
    server_editor.append(&server_grid);

    let kind_label = |index: u32| match index {
        1 => "telnet",
        2 => "serial",
        3 => "rdp",
        4 => "vnc",
        _ => "ssh",
    };
    let kind_index = |kind: &str| match kind {
        "telnet" => 1,
        "serial" => 2,
        "rdp" => 3,
        "vnc" => 4,
        _ => 0,
    };

    let commit_server = {
        let servers_data = Rc::clone(&servers_data);
        let current_server = Rc::clone(&current_server);
        let server_loading = Rc::clone(&server_loading);
        let s_name = s_name.clone();
        let s_kind = s_kind.clone();
        let s_host = s_host.clone();
        let s_port = s_port.clone();
        let s_user = s_user.clone();
        let s_pass = s_pass.clone();
        Rc::new(move || {
            if server_loading.get() {
                return;
            }
            let index = current_server.get();
            if index < 0 {
                return;
            }
            if let Some(server) = servers_data.borrow_mut().get_mut(index as usize) {
                server.name = s_name.text().to_string();
                server.kind = kind_label(s_kind.selected()).to_string();
                server.host = s_host.text().to_string();
                server.port = s_port.text().to_string();
                server.user = s_user.text().to_string();
                server.password = s_pass.text().to_string();
                server.target = String::new();
            }
        })
    };

    let refresh_servers_list = {
        let servers_data = Rc::clone(&servers_data);
        let servers_list = servers_list.clone();
        Rc::new(move || {
            while let Some(row) = servers_list.row_at_index(0) {
                servers_list.remove(&row);
            }
            for server in servers_data.borrow().iter() {
                let row = gtk::ListBoxRow::new();
                row.add_css_class("preview-row");
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                line.set_margin_start(8);
                line.set_margin_end(8);
                line.set_margin_top(6);
                line.set_margin_bottom(6);
                line.append(&gtk::Image::from_icon_name("network-server-symbolic"));
                let texts = gtk::Box::new(gtk::Orientation::Vertical, 1);
                texts.set_hexpand(true);
                let name = if server.name.trim().is_empty() {
                    "(未命名)"
                } else {
                    server.name.as_str()
                };
                let title = gtk::Label::new(Some(name));
                title.add_css_class("preview-title");
                title.set_xalign(0.0);
                let subtitle = gtk::Label::new(Some(&format!(
                    "{} · {}",
                    server.kind.to_uppercase(),
                    if server.host.is_empty() { "-" } else { &server.host }
                )));
                subtitle.add_css_class("field-label");
                subtitle.set_xalign(0.0);
                texts.append(&title);
                texts.append(&subtitle);
                line.append(&texts);
                row.set_child(Some(&line));
                servers_list.append(&row);
            }
        })
    };

    // Selecting a server loads its fields into the one editor.
    servers_list.connect_row_selected({
        let commit_server = Rc::clone(&commit_server);
        let servers_data = Rc::clone(&servers_data);
        let current_server = Rc::clone(&current_server);
        let server_loading = Rc::clone(&server_loading);
        let s_name = s_name.clone();
        let s_kind = s_kind.clone();
        let s_host = s_host.clone();
        let s_port = s_port.clone();
        let s_user = s_user.clone();
        let s_pass = s_pass.clone();
        move |_, row| {
            commit_server();
            let Some(row) = row else {
                current_server.set(-1);
                return;
            };
            let index = row.index();
            let server = servers_data.borrow().get(index as usize).cloned();
            server_loading.set(true);
            current_server.set(index);
            if let Some(server) = server {
                s_name.set_text(&server.name);
                s_kind.set_selected(kind_index(&server.kind));
                s_host.set_text(&server.host);
                s_port.set_text(&server.port);
                s_user.set_text(&server.user);
                s_pass.set_text(&server.password);
                let placeholder = if server.kind == "serial" {
                    "波特率"
                } else {
                    "端口"
                };
                s_port.set_placeholder_text(Some(placeholder));
            } else {
                s_name.set_text("");
                s_host.set_text("");
                s_port.set_text("");
                s_user.set_text("");
                s_pass.set_text("");
            }
            server_loading.set(false);
        }
    });

    s_kind.connect_selected_notify({
        let commit_server = Rc::clone(&commit_server);
        let s_port = s_port.clone();
        let server_loading = Rc::clone(&server_loading);
        move |dd| {
            let (placeholder, default) = match dd.selected() {
                1 => ("端口", "23"),
                2 => ("波特率", "115200"),
                3 => ("端口", "3389"),
                4 => ("端口", "5900"),
                _ => ("端口", "22"),
            };
            s_port.set_placeholder_text(Some(placeholder));
            if !server_loading.get() && s_port.text().is_empty() {
                s_port.set_text(default);
            }
            commit_server();
        }
    });

    for field in [&s_host, &s_port, &s_user, &s_pass] {
        field.connect_changed({
            let commit_server = Rc::clone(&commit_server);
            move |_| commit_server()
        });
    }
    s_name.connect_changed({
        let commit_server = Rc::clone(&commit_server);
        let refresh_servers_list = Rc::clone(&refresh_servers_list);
        let current_server = Rc::clone(&current_server);
        let servers_list = servers_list.clone();
        let server_loading = Rc::clone(&server_loading);
        move |_| {
            if server_loading.get() {
                return;
            }
            commit_server();
            let index = current_server.get();
            if index >= 0 {
                refresh_servers_list();
                if let Some(row) = servers_list.row_at_index(index) {
                    servers_list.select_row(Some(&row));
                }
            }
        }
    });

    let add_server = gtk::Button::with_label("添加服务器");
    add_server.add_css_class("settings-button");
    let remove_server = gtk::Button::with_label("删除服务器");
    remove_server.add_css_class("settings-button");

    // ---- Preset commands: list on the left, one editor on the right ----
    let presets: Rc<RefCell<Vec<Preset>>> = Rc::new(RefCell::new(Vec::new()));
    let current_preset = Rc::new(Cell::new(-1i32));
    let loading = Rc::new(Cell::new(false));
    let current_group = Rc::new(Cell::new(0usize));

    let commands_list = gtk::ListBox::new();
    commands_list.add_css_class("navigation-sidebar");
    commands_list.set_activate_on_single_click(true);
    let commands_scroller = gtk::ScrolledWindow::builder()
        .child(&commands_list)
        .width_request(180)
        .height_request(220)
        .build();

    let name_entry = gtk::Entry::new();
    name_entry.set_placeholder_text(Some("按钮名称"));
    let command_buffer = gtk::TextBuffer::new(None);
    let command_view = gtk::TextView::with_buffer(&command_buffer);
    command_view.set_wrap_mode(gtk::WrapMode::WordChar);
    command_view.set_top_margin(4);
    command_view.set_bottom_margin(4);
    command_view.set_left_margin(4);
    command_view.set_right_margin(4);
    let command_scroller = gtk::ScrolledWindow::builder()
        .child(&command_view)
        .vexpand(true)
        .height_request(160)
        .build();
    let editor = gtk::Box::new(gtk::Orientation::Vertical, 4);
    editor.set_hexpand(true);
    let command_label = gtk::Label::new(Some("命令内容（可多行）"));
    command_label.add_css_class("field-label");
    command_label.set_xalign(0.0);
    editor.append(&command_label);
    editor.append(&command_scroller);

    let group_dd = gtk::DropDown::from_strings(&["通用"]);

    let commit_editor = {
        let presets = Rc::clone(&presets);
        let current_preset = Rc::clone(&current_preset);
        let loading = Rc::clone(&loading);
        let name_entry = name_entry.clone();
        let command_buffer = command_buffer.clone();
        Rc::new(move || {
            if loading.get() {
                return;
            }
            let index = current_preset.get();
            if index < 0 {
                return;
            }
            if let Some(preset) = presets.borrow_mut().get_mut(index as usize) {
                preset.label = name_entry.text().to_string();
                preset.command = command_buffer
                    .text(
                        &command_buffer.start_iter(),
                        &command_buffer.end_iter(),
                        true,
                    )
                    .to_string();
            }
        })
    };

    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_list: Rc<dyn Fn()> = {
        let presets = Rc::clone(&presets);
        let commands_list = commands_list.clone();
        let refresh_slot = Rc::clone(&refresh_slot);
        Rc::new(move || {
            while let Some(row) = commands_list.row_at_index(0) {
                commands_list.remove(&row);
            }
            let len = presets.borrow().len();
            for index in 0..len {
                let text = {
                    let presets = presets.borrow();
                    let label = &presets[index].label;
                    if label.trim().is_empty() {
                        "(未命名)".to_string()
                    } else {
                        label.clone()
                    }
                };
                let row = gtk::ListBoxRow::new();
                row.add_css_class("preview-row");
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                line.set_margin_start(8);
                line.set_margin_end(4);
                line.set_margin_top(4);
                line.set_margin_bottom(4);
                let label = gtk::Label::new(Some(&text));
                label.add_css_class("preview-title");
                label.set_xalign(0.0);
                label.set_hexpand(true);
                let up = gtk::Button::from_icon_name("go-up-symbolic");
                up.add_css_class("flat");
                up.add_css_class("compact");
                up.set_tooltip_text(Some("上移"));
                up.set_sensitive(index > 0);
                up.set_can_focus(false);
                let down = gtk::Button::from_icon_name("go-down-symbolic");
                down.add_css_class("flat");
                down.add_css_class("compact");
                down.set_tooltip_text(Some("下移"));
                down.set_sensitive(index + 1 < len);
                down.set_can_focus(false);
                let delete = gtk::Button::from_icon_name("user-trash-symbolic");
                delete.add_css_class("flat");
                delete.add_css_class("compact");
                delete.set_tooltip_text(Some("删除"));
                delete.set_can_focus(false);

                up.connect_clicked({
                    let presets = Rc::clone(&presets);
                    let refresh_slot = Rc::clone(&refresh_slot);
                    let commands_list = commands_list.clone();
                    move |_| {
                        if index == 0 {
                            return;
                        }
                        presets.borrow_mut().swap(index, index - 1);
                        if let Some(refresh) = refresh_slot.borrow().as_ref() {
                            refresh();
                        }
                        if let Some(row) = commands_list.row_at_index((index - 1) as i32) {
                            commands_list.select_row(Some(&row));
                        }
                    }
                });
                down.connect_clicked({
                    let presets = Rc::clone(&presets);
                    let refresh_slot = Rc::clone(&refresh_slot);
                    let commands_list = commands_list.clone();
                    move |_| {
                        {
                            let len = presets.borrow().len();
                            if index + 1 >= len {
                                return;
                            }
                        }
                        presets.borrow_mut().swap(index, index + 1);
                        if let Some(refresh) = refresh_slot.borrow().as_ref() {
                            refresh();
                        }
                        if let Some(row) = commands_list.row_at_index((index + 1) as i32) {
                            commands_list.select_row(Some(&row));
                        }
                    }
                });
                delete.connect_clicked({
                    let presets = Rc::clone(&presets);
                    let refresh_slot = Rc::clone(&refresh_slot);
                    let commands_list = commands_list.clone();
                    move |_| {
                        {
                            let mut presets = presets.borrow_mut();
                            if index < presets.len() {
                                presets.remove(index);
                            }
                        }
                        if let Some(refresh) = refresh_slot.borrow().as_ref() {
                            refresh();
                        }
                        let next = index.saturating_sub(1);
                        if let Some(row) = commands_list.row_at_index(next as i32) {
                            commands_list.select_row(Some(&row));
                        } else {
                            commands_list.select_row(None::<&gtk::ListBoxRow>);
                        }
                    }
                });

                line.append(&label);
                line.append(&up);
                line.append(&down);
                line.append(&delete);
                row.set_child(Some(&line));

                attach_drag(&row, format!("cmd:{index}"));
                attach_drop(&row, {
                    let presets = Rc::clone(&presets);
                    let refresh_slot = Rc::clone(&refresh_slot);
                    let commands_list = commands_list.clone();
                    move |payload| {
                        let Some(from) = payload.strip_prefix("cmd:") else {
                            return;
                        };
                        let Ok(from) = from.parse::<usize>() else {
                            return;
                        };
                        if from == index {
                            return;
                        }
                        let item = {
                            let mut presets = presets.borrow_mut();
                            if from >= presets.len() {
                                return;
                            }
                            presets.remove(from)
                        };
                        let to = if from < index { index - 1 } else { index };
                        presets.borrow_mut().insert(to, item);
                        if let Some(refresh) = refresh_slot.borrow().as_ref() {
                            refresh();
                        }
                        if let Some(row) = commands_list.row_at_index(to as i32) {
                            commands_list.select_row(Some(&row));
                        }
                    }
                });
                commands_list.append(&row);
            }

        })
    };
    *refresh_slot.borrow_mut() = Some(Rc::clone(&refresh_list));

    let add_command_button = gtk::Button::with_label("＋ 添加命令");
    add_command_button.add_css_class("flat");
    add_command_button.add_css_class("preview-row");
    add_command_button.set_halign(gtk::Align::Fill);
    add_command_button.connect_clicked({
        let presets = Rc::clone(&presets);
        let refresh_slot = Rc::clone(&refresh_slot);
        let commands_list = commands_list.clone();
        move |_| {
            presets.borrow_mut().push(Preset {
                label: String::new(),
                command: String::new(),
            });
            if let Some(refresh) = refresh_slot.borrow().as_ref() {
                refresh();
            }
            let last = presets.borrow().len() as i32 - 1;
            if let Some(row) = commands_list.row_at_index(last) {
                commands_list.select_row(Some(&row));
            }
        }
    });

    let load_group = {
        let working = Rc::clone(&working);
        let presets = Rc::clone(&presets);
        let current_group = Rc::clone(&current_group);
        let current_preset = Rc::clone(&current_preset);
        let loading = Rc::clone(&loading);
        let refresh_list = Rc::clone(&refresh_list);
        let commands_list = commands_list.clone();
        let name_entry = name_entry.clone();
        let command_buffer = command_buffer.clone();
        Rc::new(move |index: usize| {
            current_group.set(index);
            *presets.borrow_mut() = working
                .borrow()
                .groups
                .get(index)
                .map(|group| group.commands.clone())
                .unwrap_or_default();
            current_preset.set(-1);
            loading.set(true);
            name_entry.set_text("");
            command_buffer.set_text("");
            loading.set(false);
            refresh_list();
            let first = commands_list.row_at_index(0);
            match first {
                Some(row) => commands_list.select_row(Some(&row)),
                None => commands_list.select_row(None::<&gtk::ListBoxRow>),
            }
        })
    };

    let write_group = {
        let working = Rc::clone(&working);
        let presets = Rc::clone(&presets);
        let current_group = Rc::clone(&current_group);
        Rc::new(move || {
            let index = current_group.get();
            if let Some(group) = working.borrow_mut().groups.get_mut(index) {
                group.commands = presets.borrow().clone();
            }
        })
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

    // Selecting a command loads it into the single editor.
    commands_list.connect_row_selected({
        let commit_editor = Rc::clone(&commit_editor);
        let presets = Rc::clone(&presets);
        let current_preset = Rc::clone(&current_preset);
        let loading = Rc::clone(&loading);
        let name_entry = name_entry.clone();
        let command_buffer = command_buffer.clone();
        move |_, row| {
            commit_editor();
            match row {
                Some(row) => {
                    let index = row.index();
                    if index as usize >= presets.borrow().len() {
                        return;
                    }
                    let preset = presets.borrow().get(index as usize).cloned();
                    loading.set(true);
                    current_preset.set(index);
                    if let Some(preset) = preset {
                        name_entry.set_text(&preset.label);
                        command_buffer.set_text(&preset.command);
                    }
                    loading.set(false);
                }
                None => {
                    current_preset.set(-1);
                    loading.set(true);
                    name_entry.set_text("");
                    command_buffer.set_text("");
                    loading.set(false);
                }
            }
        }
    });

    // Edits are written back as they happen.
    name_entry.connect_changed({
        let commit_editor = Rc::clone(&commit_editor);
        let refresh_list = Rc::clone(&refresh_list);
        let current_preset = Rc::clone(&current_preset);
        let commands_list = commands_list.clone();
        let loading = Rc::clone(&loading);
        move |_| {
            if loading.get() {
                return;
            }
            commit_editor();
            let index = current_preset.get();
            if index >= 0 {
                refresh_list();
                if let Some(row) = commands_list.row_at_index(index) {
                    loading.set(false);
                    commands_list.select_row(Some(&row));
                }
            }
        }
    });
    command_buffer.connect_changed({
        let commit_editor = Rc::clone(&commit_editor);
        move |_| commit_editor()
    });

    let add_group_entry = gtk::Entry::new();
    add_group_entry.set_placeholder_text(Some("新分组名称"));
    let add_group = gtk::Button::with_label("添加分组");
    add_group.add_css_class("settings-button");
    let remove_group = gtk::Button::with_label("删除当前分组");
    remove_group.add_css_class("settings-button");

    // ---- Appearance and scale ----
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

    // ---- Layout ----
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
    let password_note =
        gtk::Label::new(Some("密码以明文保存在本机 ~/.config/termdeck/config.json"));
    password_note.add_css_class("dim-label");
    password_note.set_xalign(0.0);
    let server_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    server_card.add_css_class("settings-card");
    server_card.append(&servers_title);
    server_card.append(&password_note);
    let server_split = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    server_split.set_height_request(150);
    server_split.append(&servers_scroller);
    server_split.append(&server_editor);
    server_card.append(&server_split);
    let server_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    server_buttons.append(&add_server);
    server_buttons.append(&remove_server);
    server_card.append(&server_buttons);
    content.append(&server_card);

    let commands_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    commands_card.add_css_class("settings-card");
    commands_card.append(&commands_title);
    let group_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    group_line.append(&group_dd);
    group_line.append(&remove_group);
    commands_card.append(&group_line);

    let command_split = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    command_split.set_height_request(240);
    let commands_column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    commands_column.append(&commands_scroller);
    commands_column.append(&add_command_button);
    command_split.append(&commands_column);
    let editor_column = gtk::Box::new(gtk::Orientation::Vertical, 4);
    editor_column.set_hexpand(true);
    let name_label = gtk::Label::new(Some("按钮名称"));
    name_label.add_css_class("field-label");
    name_label.set_xalign(0.0);
    editor_column.append(&name_label);
    editor_column.append(&name_entry);
    editor_column.append(&editor);
    command_split.append(&editor_column);
    commands_card.append(&command_split);

    let new_group_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    new_group_line.append(&add_group_entry);
    new_group_line.append(&add_group);
    commands_card.append(&new_group_line);
    content.append(&commands_card);

    let appearance_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    appearance_card.add_css_class("settings-card");
    appearance_card.append(&ops_title);
    appearance_card.append(&ops_line1);
    appearance_card.append(&ops_line2);
    appearance_card.append(&ui_title);
    appearance_card.append(&font_line);
    content.append(&appearance_card);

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
    let dialog = adw::Dialog::builder()
        .title("设置")
        .child(&scroller)
        .build();
    dialog.set_content_width(860);
    dialog.set_content_height(720);

    // ---- Wiring ----
    let original_scale = working.borrow().scale_percent;
    scale_spin.connect_value_changed({
        let state = Rc::clone(state);
        move |spin| apply_css(&state, spin.value())
    });
    cancel.connect_clicked({
        let state = Rc::clone(state);
        move |_| apply_css(&state, original_scale)
    });
    cancel.connect_clicked({
        let dialog = dialog.clone();
        move |_| {
            dialog.close();
        }
    });

    add_server.connect_clicked({
        let servers_data = Rc::clone(&servers_data);
        let refresh_servers_list = Rc::clone(&refresh_servers_list);
        let servers_list = servers_list.clone();
        move |_| {
            servers_data.borrow_mut().push(Server {
                name: String::new(),
                kind: "ssh".into(),
                host: String::new(),
                port: String::new(),
                user: String::new(),
                password: String::new(),
                target: String::new(),
            });
            refresh_servers_list();
            let index = servers_data.borrow().len() as i32 - 1;
            if let Some(row) = servers_list.row_at_index(index) {
                servers_list.select_row(Some(&row));
            }
        }
    });

    remove_server.connect_clicked({
        let servers_data = Rc::clone(&servers_data);
        let current_server = Rc::clone(&current_server);
        let refresh_servers_list = Rc::clone(&refresh_servers_list);
        let servers_list = servers_list.clone();
        move |_| {
            let index = current_server.get();
            if index < 0 {
                return;
            }
            {
                let mut servers = servers_data.borrow_mut();
                if (index as usize) < servers.len() {
                    servers.remove(index as usize);
                }
            }
            refresh_servers_list();
            let next = (index - 1).max(0);
            if let Some(row) = servers_list.row_at_index(next) {
                servers_list.select_row(Some(&row));
            } else {
                servers_list.select_row(None::<&gtk::ListBoxRow>);
                current_server.set(-1);
            }
        }
    });

    group_dd.connect_selected_notify({
        let write_group = Rc::clone(&write_group);
        let load_group = Rc::clone(&load_group);
        move |dd| {
            write_group();
            load_group(dd.selected() as usize);
        }
    });

    add_group.connect_clicked({
        let working = Rc::clone(&working);
        let add_group_entry = add_group_entry.clone();
        let refresh_group_dd = refresh_group_dd.clone();
        let group_dd = group_dd.clone();
        let load_group = Rc::clone(&load_group);
        let write_group = Rc::clone(&write_group);
        move |_| {
            let name = add_group_entry.text().to_string();
            if name.is_empty() {
                return;
            }
            write_group();
            working.borrow_mut().groups.push(Group {
                name,
                commands: Vec::new(),
            });
            refresh_group_dd();
            let index = working.borrow().groups.len() - 1;
            group_dd.set_selected(index as u32);
            load_group(index);
            add_group_entry.set_text("");
        }
    });

    remove_group.connect_clicked({
        let working = Rc::clone(&working);
        let refresh_group_dd = refresh_group_dd.clone();
        let group_dd = group_dd.clone();
        let load_group = Rc::clone(&load_group);
        move |_| {
            let index = group_dd.selected() as usize;
            if working.borrow().groups.len() <= 1 {
                return;
            }
            working.borrow_mut().groups.remove(index);
            let next = working.borrow().groups.len().saturating_sub(1);
            refresh_group_dd();
            group_dd.set_selected(next as u32);
            load_group(next);
        }
    });

    save.connect_clicked({
        let state = Rc::clone(state);
        let working = Rc::clone(&working);
        let commit_editor = Rc::clone(&commit_editor);
        let write_group = Rc::clone(&write_group);
        let commit_server = Rc::clone(&commit_server);
        let servers_data = Rc::clone(&servers_data);
        let dialog = dialog.clone();
        let scale_spin = scale_spin.clone();
        let upload_check = upload_check.clone();
        let download_check = download_check.clone();
        let delete_check = delete_check.clone();
        let copy_check = copy_check.clone();
        let cut_check = cut_check.clone();
        let paste_check = paste_check.clone();
        move |_| {
            commit_editor();
            write_group();
            commit_server();
            let servers: Vec<Server> = servers_data
                .borrow()
                .iter()
                .filter(|server| !server.name.trim().is_empty() || !server.host.trim().is_empty())
                .cloned()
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

    refresh_servers_list();
    if let Some(row) = servers_list.row_at_index(0) {
        servers_list.select_row(Some(&row));
    }
    load_group(0);
    dialog.present(Some(&state.window));
    let adjust = scroller.vadjustment();
    let focus_target = servers_list.clone();
    let ticks = std::rc::Rc::new(Cell::new(0));
    glib::timeout_add_local(Duration::from_millis(150), move || {
        if ticks.get() == 2 {
            focus_target.grab_focus();
        }
        adjust.set_value(0.0);
        ticks.set(ticks.get() + 1);
        if ticks.get() >= 10 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}
