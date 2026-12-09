//! Session specs and SSH control-connection helpers.

use std::rc::Rc;

use gtk::glib;
use vte4::prelude::*;

use crate::*;

pub(crate) fn poll_follow(state: &Rc<AppState>) {
    if !state.follow.get() {
        return;
    }
    let Some(pane) = state.active.borrow().clone() else {
        return;
    };

    // A manual `ssh` typed into a local terminal: remember its destination
    // and try to open our own control connection to the same host.
    if matches!(pane.spec.kind, Kind::Local) {
        let detected = pane.pid.get().and_then(|pid| find_ssh_child(pid.0));
        let current = pane.manual.borrow().clone();
        match (detected, current) {
            (Some((dest, port, control)), None) => {
                *pane.manual.borrow_mut() = Some((control.clone(), dest.clone()));
                std::thread::spawn(move || ensure_master(&dest, &port, &control));
                retry_remote(state, 15);
            }
            (None, Some(_)) => {
                *pane.manual.borrow_mut() = None;
            }
            _ => {}
        }
    }

    let manual = pane.manual.borrow().clone();
    let mut local_path = None;
    let mut remote_path = None;

    if let Some(uri) = pane.terminal.current_directory_uri() {
        if let Ok((path, _host)) = glib::filename_from_uri(&uri) {
            let path = path.to_string_lossy().to_string();
            let is_remote = matches!(pane.spec.kind, Kind::Ssh { .. }) || manual.is_some();
            if is_remote {
                remote_path = Some(path);
            } else {
                local_path = Some(path);
            }
        }
    } else if matches!(pane.spec.kind, Kind::Local) && manual.is_none() {
        if let Some(pid) = pane.pid.get() {
            if let Ok(path) = std::fs::read_link(format!("/proc/{}/cwd", pid.0)) {
                local_path = Some(path.to_string_lossy().to_string());
            }
        }
    }

    if let Some(path) = local_path {
        if *state.local_cwd.borrow() != path {
            *state.local_cwd.borrow_mut() = path;
            show_local(state);
        }
    }
    if let Some(path) = remote_path {
        if *state.remote_cwd.borrow() != path {
            *state.remote_cwd.borrow_mut() = path;
            refresh_remote(state);
        }
    }
}

pub(crate) fn find_ssh_child(shell_pid: i32) -> Option<(String, String, String)> {
    let children =
        std::fs::read_to_string(format!("/proc/{shell_pid}/task/{shell_pid}/children")).ok()?;
    for child in children.split_whitespace() {
        if let Some(found) = ssh_args_of(child) {
            return Some(found);
        }
        if let Ok(grand) = std::fs::read_to_string(format!("/proc/{child}/task/{child}/children")) {
            for inner in grand.split_whitespace() {
                if let Some(found) = ssh_args_of(inner) {
                    return Some(found);
                }
            }
        }
    }
    None
}

pub(crate) fn ssh_args_of(pid: &str) -> Option<(String, String, String)> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    if comm.trim() != "ssh" {
        return None;
    }
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<String> = raw
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect();
    parse_ssh_command(&args)
}

pub(crate) fn parse_ssh_command(args: &[String]) -> Option<(String, String, String)> {
    let mut port = "22".to_string();
    let mut dest = None;
    let mut index = 1;
    let takes_value = [
        "-p", "-l", "-i", "-o", "-F", "-J", "-b", "-c", "-D", "-E", "-e", "-L", "-m", "-O", "-Q",
        "-R", "-S", "-w",
    ];
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            if let Some(next) = args.get(index + 1) {
                dest = Some(next.clone());
            }
            break;
        }
        if arg.starts_with('-') {
            if arg == "-p" {
                if let Some(value) = args.get(index + 1) {
                    port = value.clone();
                }
            }
            if takes_value.contains(&arg.as_str()) {
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        dest = Some(arg.clone());
        break;
    }
    let dest = dest?;
    let control = control_path(&format!("{dest}:{port}"));
    Some((dest, port, control))
}

pub(crate) fn ensure_master(dest: &str, port: &str, control: &str) {
    let (user, host) = match dest.split_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, dest),
    };
    let mut command = std::process::Command::new("ssh");
    command.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=4",
        "-o",
        "ControlMaster=yes",
        "-o",
        "ControlPersist=600",
        "-o",
        &format!("ControlPath={control}"),
    ]);
    if port != "22" {
        command.arg("-p").arg(port);
    }
    if let Some(user) = user {
        command.arg("-l").arg(user);
    }
    let _ = command.arg(host).arg("true").output();
}

pub(crate) fn spec_from_server(server: &Server) -> SessionSpec {
    let kind = if server.kind.is_empty() {
        "ssh"
    } else {
        server.kind.as_str()
    };
    match kind {
        "telnet" => {
            let mut argv = vec!["telnet".to_string(), server.host.clone()];
            if !server.port.is_empty() {
                argv.push(server.port.clone());
            }
            SessionSpec {
                title: server.name.clone(),
                argv,
                env: Vec::new(),
                kind: Kind::Telnet,
                cwd: None,
            }
        }
        "serial" => {
            let device = if server.host.is_empty() {
                "/dev/ttyUSB0"
            } else {
                server.host.as_str()
            };
            let baud = if server.port.is_empty() {
                "115200"
            } else {
                server.port.as_str()
            };
            SessionSpec {
                title: server.name.clone(),
                argv: vec!["picocom".into(), "-b".into(), baud.into(), device.into()],
                env: Vec::new(),
                kind: Kind::Serial,
                cwd: None,
            }
        }
        "rdp" => SessionSpec {
            title: server.name.clone(),
            argv: Vec::new(),
            env: Vec::new(),
            kind: Kind::Rdp(server.host.clone()),
            cwd: None,
        },
        "vnc" => SessionSpec {
            title: server.name.clone(),
            argv: Vec::new(),
            env: Vec::new(),
            kind: Kind::Vnc(server.host.clone()),
            cwd: None,
        },
        _ => {
            if server.host.is_empty() && !server.target.is_empty() {
                let mut spec = SessionSpec::parse(&format!("ssh {}", server.target));
                spec.title = server.name.clone();
                return spec;
            }
            let dest = if server.user.is_empty() {
                server.host.clone()
            } else {
                format!("{}@{}", server.user, server.host)
            };
            let control = control_path(&format!("{dest}:{}", server.port));
            let mut argv: Vec<String> = Vec::new();
            let mut env: Vec<String> = Vec::new();
            if server.password.is_empty() {
                argv.push("ssh".into());
            } else {
                argv.extend(["sshpass".into(), "-e".into(), "ssh".into()]);
                env.push(format!("SSHPASS={}", server.password));
            }
            argv.extend([
                "-o".into(),
                "ControlMaster=auto".into(),
                "-o".into(),
                format!("ControlPath={control}"),
                "-o".into(),
                "ControlPersist=600".into(),
            ]);
            if !server.port.is_empty() {
                argv.push("-p".into());
                argv.push(server.port.clone());
            }
            if !server.user.is_empty() {
                argv.push("-l".into());
                argv.push(server.user.clone());
            }
            argv.push(server.host.clone());
            SessionSpec {
                title: server.name.clone(),
                argv,
                env,
                kind: Kind::Ssh { control, dest },
                cwd: None,
            }
        }
    }
}
