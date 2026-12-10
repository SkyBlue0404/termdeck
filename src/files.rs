//! Local and remote file panes: listing, selection, transfer and menus.

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::*;

/// A remote directory listing finished in the background.
pub(crate) struct RemoteListing {
    pub(crate) generation: u64,
    pub(crate) control: String,
    pub(crate) dest: String,
    pub(crate) cwd: String,
    pub(crate) entries: Result<Vec<(String, bool)>, String>,
}

pub(crate) fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', r#"'\''"#))
}

pub(crate) fn remote_join(cwd: &str, name: &str) -> String {
    if cwd == "." {
        format!("./{name}")
    } else if cwd == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", cwd.trim_end_matches('/'), name)
    }
}

pub(crate) fn remote_parent(cwd: &str) -> String {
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

pub(crate) fn clear_list(list: &gtk::ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}

pub(crate) fn row_with_icon(name: &str, is_dir: bool) -> gtk::ListBoxRow {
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

pub(crate) fn on_click(row: &gtk::ListBoxRow, action: impl Fn() + 'static) {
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

pub(crate) fn shift_held(gesture: &gtk::GestureClick) -> bool {
    gesture
        .current_event()
        .map(|event| {
            event
                .modifier_state()
                .contains(gdk::ModifierType::SHIFT_MASK)
        })
        .unwrap_or(false)
}

pub(crate) fn on_click_mods(row: &gtk::ListBoxRow, action: impl Fn(i32, bool) + 'static) {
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

pub(crate) fn attach_drag(row: &gtk::ListBoxRow, payload: String) {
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

pub(crate) fn attach_drop(
    widget: &(impl IsA<gtk::Widget> + Clone),
    handler: impl Fn(String) + 'static,
) {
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

pub(crate) fn show_local(state: &Rc<AppState>) {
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

    let mut entries: Vec<_> = std::fs::read_dir(&cwd)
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

pub(crate) fn refresh_remote(state: &Rc<AppState>) -> bool {
    let Some((control, dest)) = ssh_endpoint(state) else {
        // Invalidate any listing still in flight for a session that is gone.
        state.listing_gen.set(state.listing_gen.get() + 1);
        state.listing_pending.set(false);
        state.listing_ok.set(false);
        *state.listing_endpoint.borrow_mut() = None;
        clear_list(&state.remote_list);
        state.remote_path.set_text("远程（连接 SSH 后显示）");
        let row = row_with_icon("当前会话不是 SSH", false);
        state.remote_list.append(&row);
        update_selection_buttons(state);
        return false;
    };
    let endpoint = (control.clone(), dest.clone());
    if state.listing_pending.get() {
        let same = state.listing_endpoint.borrow().as_ref() == Some(&endpoint);
        if same {
            return state.listing_ok.get();
        }
        // A different session is asking now; the old result will be ignored.
        state.listing_gen.set(state.listing_gen.get() + 1);
        state.listing_pending.set(false);
    }
    let cwd = state.remote_cwd.borrow().clone();
    state.remote_path.set_text(&format!("远程 · {cwd}"));
    clear_list(&state.remote_list);
    let reading = row_with_icon("正在读取远程目录…", false);
    state.remote_list.append(&reading);

    let generation = state.listing_gen.get() + 1;
    state.listing_gen.set(generation);
    state.listing_pending.set(true);
    state.listing_ok.set(false);
    *state.listing_endpoint.borrow_mut() = Some(endpoint);

    let tx = state.listing_tx.clone();
    let command = format!("cd -- {} && pwd && ls -1p", shell_quote(&cwd));
    let control_copy = control.clone();
    let dest_copy = dest.clone();
    let requested = cwd.clone();
    std::thread::spawn(move || {
        let output = std::process::Command::new("timeout")
            .args([
                "8",
                "ssh",
                "-S",
                &control_copy,
                "-T",
                &dest_copy,
                "--",
                &command,
            ])
            .output();
        let (cwd, entries) = match output {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                let mut lines = text.lines();
                let actual = lines.next().unwrap_or(&requested).trim().to_string();
                let cwd = if actual.is_empty() {
                    requested.clone()
                } else {
                    actual
                };
                let mut entries = Vec::new();
                for line in lines {
                    let line = line.trim_end();
                    if line.is_empty() || line == "./" || line == "../" {
                        continue;
                    }
                    let is_dir = line.ends_with('/');
                    let name = line.trim_end_matches('/').to_string();
                    entries.push((name, is_dir));
                }
                (cwd, Ok(entries))
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let message = if stderr.is_empty() && output.status.code() == Some(124) {
                    "读取超时（8 秒）".to_string()
                } else {
                    stderr
                };
                (requested.clone(), Err(message))
            }
            Err(err) => (requested.clone(), Err(err.to_string())),
        };
        let _ = tx.send(RemoteListing {
            generation,
            control: control_copy,
            dest: dest_copy,
            cwd,
            entries,
        });
    });
    false
}

pub(crate) fn apply_listing(state: &Rc<AppState>, listing: RemoteListing) {
    if listing.generation != state.listing_gen.get() {
        return;
    }
    state.listing_pending.set(false);
    let Some((control, dest)) = ssh_endpoint(state) else {
        return;
    };
    if control != listing.control || dest != listing.dest {
        return;
    }

    clear_list(&state.remote_list);
    let cwd = listing.cwd.clone();
    *state.remote_cwd.borrow_mut() = cwd.clone();
    state.remote_path.set_text(&format!("远程 · {cwd}"));
    state.selected_remote.borrow_mut().clear();
    state.row_paths.borrow_mut().clear();
    state.remote_checks.borrow_mut().clear();
    state.remote_anchor.set(-1);

    let entries = match listing.entries {
        Ok(entries) => {
            state.listing_ok.set(true);
            entries
        }
        Err(message) => {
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
            update_selection_buttons(state);
            return;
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

    for (name, is_dir) in entries {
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
            attach_drag(&row, format!("remote:{path}"));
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
        }
        state.remote_list.append(&row);
    }
    update_selection_buttons(state);
}

pub(crate) fn retry_remote(state: &Rc<AppState>, left: u32) {
    let state = Rc::clone(state);
    glib::timeout_add_local_once(Duration::from_millis(700), move || {
        if state.listing_ok.get() || !matches!(active_kind(&state), Some(Kind::Ssh { .. })) {
            return;
        }
        refresh_remote(&state);
        if left > 1 {
            retry_remote(&state, left - 1);
        }
    });
}

pub(crate) fn download(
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
        let name = remote.rsplit('/').next().unwrap_or("download").to_string();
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

pub(crate) fn upload_file(state: &Rc<AppState>, local_path: &str, remote_dir: &str) {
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

pub(crate) fn upload_to_remote(state: &Rc<AppState>) {
    if ssh_endpoint(state).is_none() {
        alert(
            &state.window,
            "上传",
            "当前会话不是 SSH，文件面板没有远程目录。",
        );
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

pub(crate) fn select_remote_range(state: &Rc<AppState>, from: i32, to: i32, select: bool) {
    let (low, high) = if from <= to { (from, to) } else { (to, from) };
    let mut selected = state.selected_remote.borrow_mut();
    for index in low..=high {
        let Some(row) = state.remote_list.row_at_index(index) else {
            continue;
        };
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

pub(crate) fn select_local_range(state: &Rc<AppState>, from: i32, to: i32, select: bool) {
    let (low, high) = if from <= to { (from, to) } else { (to, from) };
    let mut selected = state.local_selected.borrow_mut();
    for index in low..=high {
        let Some(row) = state.local_list.row_at_index(index) else {
            continue;
        };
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

pub(crate) fn selected_or_local(state: &Rc<AppState>, path: &str) -> Vec<String> {
    let selected = state.local_selected.borrow();
    if selected.contains(path) {
        selected.iter().cloned().collect()
    } else {
        vec![path.to_string()]
    }
}

pub(crate) fn set_local_clipboard_paths(state: &Rc<AppState>, paths: Vec<String>, cut: bool) {
    *state.local_clipboard.borrow_mut() = Some((paths, cut));
    update_local_buttons(state);
}

pub(crate) fn upload_paths(state: &Rc<AppState>, paths: Vec<String>) {
    let Some(_) = ssh_endpoint(state) else { return };
    let remote = state.remote_cwd.borrow().clone();
    for path in paths {
        upload_file(state, &path, &remote);
    }
}

pub(crate) fn delete_local_paths(state: &Rc<AppState>, paths: Vec<String>) {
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

pub(crate) fn show_local_menu(state: &Rc<AppState>, path: &str, x: f64, y: f64) {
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
    add("粘贴", Box::new(move || paste_into_local(&paste_state)));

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

pub(crate) fn show_file_menu(state: &Rc<AppState>, path: &str, x: f64, y: f64) {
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

pub(crate) fn selected_or(state: &Rc<AppState>, path: &str) -> Vec<String> {
    let selected = state.selected_remote.borrow();
    if selected.contains(path) {
        selected.iter().cloned().collect()
    } else {
        vec![path.to_string()]
    }
}

pub(crate) fn set_clipboard(state: &Rc<AppState>, paths: Vec<String>, cut: bool) {
    *state.clipboard.borrow_mut() = Some((paths, cut));
    update_selection_buttons(state);
}

pub(crate) fn delete_paths(state: &Rc<AppState>, paths: Vec<String>) {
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

pub(crate) fn paste_into_remote(state: &Rc<AppState>) {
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

pub(crate) fn all_remote_selected(state: &Rc<AppState>) -> bool {
    let total = state.row_paths.borrow().len();
    total > 0 && state.selected_remote.borrow().len() >= total
}

pub(crate) fn all_local_selected(state: &Rc<AppState>) -> bool {
    let total = state.local_row_paths.borrow().len();
    total > 0 && state.local_selected.borrow().len() >= total
}

pub(crate) fn toggle_select_all_remote(state: &Rc<AppState>) {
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

pub(crate) fn toggle_select_all_local(state: &Rc<AppState>) {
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

pub(crate) fn update_selection_buttons(state: &Rc<AppState>) {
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

pub(crate) fn update_local_buttons(state: &Rc<AppState>) {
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

pub(crate) fn apply_action_visibility(state: &Rc<AppState>) {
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

pub(crate) fn copy_remote_selection(state: &Rc<AppState>, cut: bool) {
    let paths: Vec<String> = state.selected_remote.borrow().iter().cloned().collect();
    if paths.is_empty() {
        return;
    }
    set_clipboard(state, paths, cut);
}

pub(crate) fn upload_selected(state: &Rc<AppState>) {
    let paths: Vec<String> = state.local_selected.borrow().iter().cloned().collect();
    upload_paths(state, paths);
}

pub(crate) fn copy_local_selection(state: &Rc<AppState>, cut: bool) {
    let paths: Vec<String> = state.local_selected.borrow().iter().cloned().collect();
    if paths.is_empty() {
        return;
    }
    *state.local_clipboard.borrow_mut() = Some((paths, cut));
    update_local_buttons(state);
}

pub(crate) fn paste_into_local(state: &Rc<AppState>) {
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

pub(crate) fn delete_local_selected(state: &Rc<AppState>) {
    let paths: Vec<String> = state.local_selected.borrow().iter().cloned().collect();
    delete_local_paths(state, paths);
}

pub(crate) fn download_selected(state: &Rc<AppState>) {
    let Some((control, dest)) = ssh_endpoint(state) else {
        return;
    };
    let target = state.local_cwd.borrow().clone();
    let paths: Vec<String> = state.selected_remote.borrow().iter().cloned().collect();
    for path in paths {
        download(state, &control, &dest, &path, std::path::Path::new(&target));
    }
}

pub(crate) fn delete_selected(state: &Rc<AppState>) {
    let paths: Vec<String> = state.selected_remote.borrow().iter().cloned().collect();
    delete_paths(state, paths);
}

pub(crate) fn perform_delete(state: &Rc<AppState>, paths: &[String]) {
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
