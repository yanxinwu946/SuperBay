//! 子进程的窗口策略。
//!
//! 业务代码只说“隐藏窗口”或“新开控制台”，不直接写 Win32 的 creation flag。

use std::{ffi::OsStr, os::windows::process::CommandExt, process::Command};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

pub(crate) trait CommandPlatform {
    /// Pass one pre-quoted argument verbatim, keeping the Windows quoting rules
    /// in this module instead of every launcher.
    fn raw(&mut self, args: impl AsRef<OsStr>) -> &mut Self;
    /// 不弹窗，用于后台拉取、探测和更新。
    fn hide_console(&mut self) -> &mut Self;
    /// 需要时给命令行程序一个新控制台。
    fn console(&mut self, console: bool) -> &mut Self;
}

impl CommandPlatform for Command {
    fn raw(&mut self, args: impl AsRef<OsStr>) -> &mut Self {
        self.raw_arg(args)
    }

    fn hide_console(&mut self) -> &mut Self {
        self.creation_flags(CREATE_NO_WINDOW)
    }

    fn console(&mut self, console: bool) -> &mut Self {
        self.creation_flags(if console { CREATE_NEW_CONSOLE } else { 0 })
    }
}
