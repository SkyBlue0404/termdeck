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
            let rows = collect_commands(&commands_list);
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
    let password_note =
        gtk::Label::new(Some("密码以明文保存在本机 ~/.config/termdeck/config.json"));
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
    let dialog = adw::Dialog::builder()
        .title("设置")
        .child(&scroller)
        .build();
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
                .filter(|server| !server.name.trim().is_empty() || !server.host.trim().is_empty())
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
