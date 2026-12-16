//! 启动外部程序。
//!
//! 只有这里直接调用 `ShellExecuteW`；上层传路径、参数、工作目录和是否需要
//! 管理员权限，不关心 Win32 的宽字符与返回码约定。

use anyhow::{Result, bail};
use std::{ffi::OsStr, path::Path};
use windows::{
    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    core::PCWSTR,
};

pub(crate) fn execute(target: &OsStr, args: &str, cwd: &Path, admin: bool) -> Result<()> {
    let target = wide(target)?;
    let args = wide(args)?;
    let cwd = wide(cwd)?;
    let verb = wide(if admin { "runas" } else { "open" })?;
    // ShellExecuteW borrows these NUL-terminated buffers for this call only.
    let code = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR(cwd.as_ptr()),
            SW_SHOWNORMAL,
        )
    }
    .0 as isize;
    if code <= 32 {
        bail!("Windows 无法启动这个入口（错误码 {code}）");
    }
    Ok(())
}

fn wide(value: impl AsRef<OsStr>) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;

    let mut value: Vec<u16> = value.as_ref().encode_wide().collect();
    if value.contains(&0) {
        bail!("启动参数包含无效字符");
    }
    value.push(0);
    Ok(value)
}
