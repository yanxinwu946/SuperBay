//! 系统级通知的唯一出口。
//!
//! 应用内 toast 只服务正在看屏幕的人；启动器一旦被收起或切到后台，长任务
//! （Scoop 安装/更新、批量脚本）结束后就该走 Windows 通知中心，否则用户只能
//! 靠回来刷新才发现跑完了。所以这里统一判断前台，避免两套提示重复轰炸。

use gpui::{App, SharedString, SystemNotification, SystemNotificationAction, Window};

/// 通知上的动作按钮 id，与 `main.rs` 的响应处理约定一致。
pub(crate) const OPEN_HUB: &str = "open-hub";
pub(crate) const OPEN_UPDATE: &str = "open-update";

/// Scoop 收尾通知：窗口在前台时保持安静（活动条已经写明结果），退回后台才把
/// 结论送到通知中心；附一个「打开环境管理」按钮，点通知本体也能召回窗口。
pub(crate) fn scoop_task(
    window: &Window,
    cx: &App,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
) {
    if window.is_window_active() {
        return;
    }
    cx.show_system_notification(SystemNotification {
        // 同名 tag 会就地替换上一条，连续任务不会堆满通知中心。
        tag: "superbay-scoop".into(),
        title: title.into(),
        body: body.into(),
        actions: vec![SystemNotificationAction {
            id: OPEN_HUB.into(),
            label: "打开环境管理".into(),
        }],
    });
}

/// 后台检查发现新版本：只在通知中心留一条，点击直接落到「关于」里的更新卡片。
pub(crate) fn update_available(cx: &App, version: &str) {
    cx.show_system_notification(SystemNotification {
        tag: "superbay-update".into(),
        title: "SuperBay 有新版本".into(),
        body: format!("v{version} 已发布，点击查看更新说明").into(),
        actions: vec![SystemNotificationAction {
            id: OPEN_UPDATE.into(),
            label: "查看更新".into(),
        }],
    });
}
