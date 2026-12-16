//! 与 Windows 打交道的唯一入口。
//!
//! 业务与界面只调用这里的函数，不直接引用 `windows` crate、注册表或
//! `ShellExecuteW`。这样替换实现、写测试和以后移植都只需要改这一层。

pub(crate) mod autostart;
pub(crate) mod clock;
pub(crate) mod dialog;
pub(crate) mod hotkey;
pub(crate) mod process;
pub(crate) mod shell;
pub(crate) mod single_instance;
pub(crate) mod tray;
