//! 状态层：活动记录、任务标记与库存快照。
//!
//! 本模块只持有可变状态与生命周期方法，不触发命令、也不渲染界面；
//! 命令执行位于 [`super::engine`]，界面呈现位于 [`super::ui`] 与视图层。

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use chrono::{DateTime, Local};

use crate::scoop::{Operation, Version};

pub(crate) const MAX_ACTIVITIES: usize = 20;
pub(crate) const LOG_LIMIT: usize = 18_000;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) enum Pane {
    #[default]
    Inventory,
    Results,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum TaskState {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub(crate) state: TaskState,
}

pub(crate) struct Activity {
    pub(crate) id: u64,
    pub(crate) title: String,
    pub(crate) started: DateTime<Local>,
    pub(crate) finished: Option<DateTime<Local>>,
    pub(crate) state: TaskState,
    pub(crate) done: usize,
    pub(crate) total: usize,
    pub(crate) failed: Vec<String>,
    pub(crate) summary: String,
    pub(crate) log: String,
    pub(crate) expanded: bool,
}

impl Manager {
    pub(crate) fn begin_activity(&mut self, title: impl Into<String>, targets: &[String]) -> u64 {
        let id = self.next_activity;
        self.next_activity += 1;
        self.activities.push(Activity {
            id,
            title: title.into(),
            total: targets.len().max(1),
            started: Local::now(),
            finished: None,
            state: TaskState::Running,
            done: 0,
            failed: Vec::new(),
            summary: String::new(),
            log: String::new(),
            expanded: false,
        });
        if self.activities.len() > MAX_ACTIVITIES {
            let excess = self.activities.len() - MAX_ACTIVITIES;
            self.activities.drain(..excess);
        }
        id
    }

    pub(crate) fn activity_mut(&mut self, id: u64) -> Option<&mut Activity> {
        self.activities
            .iter_mut()
            .find(|activity| activity.id == id)
    }

    pub(crate) fn finish_activity(
        &mut self,
        id: u64,
        state: TaskState,
        summary: String,
        failed: Vec<String>,
        log: String,
    ) {
        if let Some(activity) = self.activity_mut(id) {
            activity.state = state;
            activity.finished = Some(Local::now());
            activity.done = activity.total;
            activity.summary = summary;
            activity.failed = failed;
            if !log.is_empty() {
                activity.log = log;
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Manager {
    pub(crate) inventory_root: Option<PathBuf>,
    pub(crate) versions: Vec<Version>,
    pub(crate) selected: Option<(String, String)>,
    pub(crate) multiple: HashSet<(String, String)>,
    pub(crate) anchor: Option<(String, String)>,
    pub(crate) results: Option<(Operation, Rc<[crate::scoop::ObjectRow]>)>,
    pub(crate) result_root: Option<PathBuf>,
    pub(crate) result_checked: HashSet<usize>,
    pub(crate) busy: bool,
    pub(crate) pane: Pane,
    pub(crate) activities: Vec<Activity>,
    pub(crate) next_activity: u64,
    pub(crate) marks: HashMap<String, Mark>,
    /// 收藏置顶的包名（镜像配置持久层，视图读写都经此状态）。
    pub(crate) favorites: HashSet<String>,
    /// 当前展开内联详情的软件包名。
    pub(crate) expanded: Option<String>,
}

/// 截断超长日志，按字符边界裁剪并加上省略前缀。
pub(crate) fn trim_log(log: &mut String) {
    if log.len() <= LOG_LIMIT {
        return;
    }
    let mut cut = log.len() - LOG_LIMIT;
    while cut < log.len() && !log.is_char_boundary(cut) {
        cut += 1;
    }
    log.drain(..cut);
    log.insert_str(0, "…\n");
}
