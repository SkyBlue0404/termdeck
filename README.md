# TermDeck

终端优先的远程工作台：命令交互是主界面，文件传输在左侧，预设命令在下方。

![TermDeck](docs/screenshot.png)

## 布局

```
┌──────────────┬─────────────────────────────────────┐
│              │                                     │
│   文件面板    │              终端                   │
│  （本地/远程） │                                     │
│              │                                     │
│              ├─────────────────────────────────────┤
│              │ [当前目录] [列出全部] [磁盘] [内存] …  │
└──────────────┴─────────────────────────────────────┘
```

- 终端占主区域，启动时打开本地登录 shell。
- 下方按钮点一下就把命令输入终端并执行；命令支持多行，会逐行、带间隔地输入，命令组可在设置里编辑。
- 左侧上方是本地目录，SSH 会话建立后下方显示同一个连接上的远程目录。

## 功能

- 本地 shell、SSH、Telnet、串口会话，支持多标签页和上下/左右分屏。
- 本地/远程文件面板：目录跟随、拖拽上传下载、全选/复制/剪切/粘贴/删除。
- 可配置的预设命令组，按组切换。
- 简洁 / 科技 / 黑夜三套主题，界面缩放可调。
- 配置保存在 `~/.config/termdeck/config.json`。

## 运行

```bash
cargo run
```

构建依赖：`libgtk-4-dev`、`libadwaita-1-dev`、`libvte-2.91-gtk4-dev`。

## 安装包（Debian / Ubuntu）

从 [Releases](https://github.com/SkyBlue0404/termdeck/releases) 下载 `termdeck_<版本>_amd64.deb`，然后：

```bash
sudo apt install ./termdeck_1.0.2_amd64.deb
```

也可以自己打包：`./scripts/build-deb.sh`，产物在 `target/deb/`。

> Windows 版暂不可用：终端组件 VTE 只有 Linux 实现，移植需要替换整个终端层。

## 项目结构

```
src/
  main.rs       应用入口、共享类型（AppState / TerminalPane）
  app.rs        主窗口与 build_ui、刷新调度
  session.rs    会话描述、SSH 控制连接与路径跟随
  terminal.rs   终端面板、标签页与分屏
  panes.rs      分屏布局：移动、交换、重命名、关闭
  files.rs      本地/远程文件面板、选择与传输
  servers.rs    已保存服务器、预设命令组、设置对话框
  theme.rs      主题选择与 CSS
  config.rs     配置文件读写
```

## 路线图

1. **会话**：更多连接类型与站点管理
2. **文件**：传输队列、断点续传
3. **命令**：按会话保存命令组
4. **多协议**：RDP / VNC（先调用外部客户端，再考虑内嵌）

## 说明

VTE 是 GTK4 组件，目前仅 Linux。若要支持 Windows/macOS，终端层需要换成
跨平台实现（例如 xterm.js + WebView），文件与 SSH 后端可以复用。

## 许可证

[Apache License 2.0](LICENSE)
