//! Terminal pane layout: split, move, swap, rename and close.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::*;

pub(crate) fn show_pane_menu(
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

pub(crate) fn find_pane_in(state: &Rc<AppState>, widget: &gtk::Widget) -> Option<Rc<TerminalPane>> {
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

pub(crate) fn detach_pane(source: &Rc<TerminalPane>, state: &Rc<AppState>) {
    let Some(parent) = source.root.parent() else {
        return;
    };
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

pub(crate) fn move_pane_to_tab(
    state: &Rc<AppState>,
    source: &Rc<TerminalPane>,
    page: &adw::TabPage,
) {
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

pub(crate) fn rename_pane(state: &Rc<AppState>, title: &Rc<RefCell<String>>, label: &gtk::Label) {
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
    let dialog = adw::Dialog::builder()
        .title("重命名分屏")
        .child(&box_)
        .build();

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

pub(crate) fn swap_panes(a: &Rc<TerminalPane>, b: &Rc<TerminalPane>) {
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

pub(crate) fn move_or_swap(
    source: &Rc<TerminalPane>,
    target: &Rc<TerminalPane>,
    state: &Rc<AppState>,
) {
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

pub(crate) fn insert_beside(target: &Rc<TerminalPane>, root: &gtk::Box) {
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

pub(crate) fn close_holder_page(state: &Rc<AppState>, holder: &gtk::Widget) {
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
