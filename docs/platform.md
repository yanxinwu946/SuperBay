# 平台边界

Windows 相关的调用集中在 `native/platform/`。业务模块只表达意图，不直接写 Win32 调用、注册表路径或 `creation_flags`。

## 分层

| 模块 | 对外能力 | 直接依赖 |
| --- | --- | --- |
| `platform::autostart` | 开机自启的读写 | 注册表 |
| `platform::clock` | 单调时钟 | `windows` |
| `platform::dialog` | 启动早期的原生错误框 | `MessageBoxW` |
| `platform::hotkey` | 全局热键注册与事件 | `windows` |
| `platform::process` | 隐藏窗口 / 新开控制台 | `CommandExt` |
| `platform::shell` | 用默认程序打开路径、提权启动 | `ShellExecuteW` |
| `platform::single_instance` | 单实例互斥 | `windows` |
| `platform::tray` | 托盘图标与菜单 | `windows` |

## 规则

- `native/platform/` 以外不出现 `use windows::`、`MessageBoxW`、`ShellExecuteW` 或注册表 API。
- 子进程的窗口策略统一用 `platform::process::CommandPlatform` 的 `hide_console()` / `console(bool)`，业务代码不再传 `0x08000000` 这类常量。
- 打开路径、URL、提权启动统一走 `platform::shell::execute`；不要各自拼 `Command::new("cmd")`。
- 平台层返回 `anyhow::Result` 或明确的事件，不把 Win32 错误码抛给界面；错误文案在这一层转换成用户能理解的中文。
- 新增平台能力时先加模块和最小接口，再改调用方；不允许页面或业务模块直接引用 `windows` crate。

## 现状

`launch`、`scoop`、`updater` 已经改用 `process` 的窗口策略，`view` 的启动错误框走 `dialog`，`launch` 的外部打开走 `shell`。其余平台调用仍在各自模块内，后续按同一规则收口。
