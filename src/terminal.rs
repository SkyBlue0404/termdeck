//! Terminal pane widget plus tab and split operations.

use std::rc::Rc;

use adw::prelude::*;

use crate::*;

pub(crate) fn open_tab(state: &Rc<AppState>, spec: SessionSpec) {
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

pub(crate) fn close_pane(root: &gtk::Widget) {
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

pub(crate) fn split_active(state: &Rc<AppState>, orientation: gtk::Orientation) {
    let spec = state.active.borrow().as_ref().map(|pane| pane.spec.clone());
    if let Some(spec) = spec {
        split_with_spec(state, spec, orientation);
    }
}

pub(crate) fn split_with_spec(
    state: &Rc<AppState>,
    spec: SessionSpec,
    orientation: gtk::Orientation,
) {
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

pub(crate) fn launch_external(kind: &Kind, window: &adw::ApplicationWindow) {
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
