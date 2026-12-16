//! 原生对话框：启动早期窗口还没建好时，也要能把错误告诉用户。

use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

/// 阻塞式错误框。只用于启动失败等无法进入界面的场景。
pub(crate) fn error(message: &str) {
    // The message and caption outlive the synchronous call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("SuperBay"),
            MB_OK | MB_ICONERROR,
        );
    }
}
