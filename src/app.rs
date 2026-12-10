//! Application window, shared UI state, and the top-level layout.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::*;

pub(crate) fn alert(window: &adw::ApplicationWindow, heading: &str, body: &str) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_response("close", "关闭");
    dialog.set_close_response("close");
    dialog.present(Some(window));
}

pub(crate) fn build_ui(app: &adw::Application) {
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
    let (listing_tx, listing_rx) = mpsc::channel::<RemoteListing>();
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
        listing_tx,
        listing_gen: Cell::new(0),
        listing_pending: Cell::new(false),
        listing_ok: Cell::new(false),
        listing_endpoint: RefCell::new(None),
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

    glib::timeout_add_local(Duration::from_millis(100), {
        let state = Rc::clone(&state);
        move || {
            while let Ok(listing) = listing_rx.try_recv() {
                apply_listing(&state, listing);
            }
            glib::ControlFlow::Continue
        }
    });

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
                    download(&state, &control, &dest, path, std::path::Path::new(&target));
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

    // Handy for screenshots and testing: open the settings dialog at startup.
    if std::env::var_os("TERMDECK_OPEN_SETTINGS").is_some() {
        open_settings(&state);
    }
}

pub(crate) fn schedule_refresh(state: &Rc<AppState>) {
    let state = Rc::clone(state);
    glib::idle_add_local_once(move || {
        show_local(&state);
        refresh_remote(&state);
    });
}

pub(crate) fn active_kind(state: &Rc<AppState>) -> Option<Kind> {
    state
        .active
        .borrow()
        .as_ref()
        .map(|pane| pane.spec.kind.clone())
}

pub(crate) fn ssh_endpoint(state: &Rc<AppState>) -> Option<(String, String)> {
    if let Some(Kind::Ssh { control, dest }) = active_kind(state) {
        return Some((control, dest));
    }
    state
        .active
        .borrow()
        .as_ref()
        .and_then(|pane| pane.manual.borrow().clone())
}

pub(crate) fn show_about(window: &adw::ApplicationWindow) {
    let dialog = adw::AboutDialog::builder()
        .application_name("TermDeck")
        .application_icon("io.github.termdeck.TermDeck")
        .developer_name("SkyBlue0404")
        .website("https://github.com/SkyBlue0404")
        .build();
    dialog.present(Some(window));
}
