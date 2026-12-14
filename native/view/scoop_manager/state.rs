//! 状态层：活动记录、任务标记与库存快照。
//!
//! 本模块只持有可变状态与生命周期方法，不触发命令、也不渲染界面；
//! 命令执行位于 [`super::engine`]，界面呈现位于 [`super::ui`] 与视图层。

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
};

use crate::clock::LocalTime;
use gpui::WeakEntity;

use crate::{
    scoop::{Operation, Version},
    view::Workspace,
};

pub(crate) const MAX_ACTIVITIES: usize = 20;
pub(crate) const LOG_LIMIT: usize = 18_000;

#[derive(Clone)]
pub(crate) struct BoundTool {
    /// 工具条目名。
    pub(crate) name: String,
    /// 绑定的运行时族（Python / Java / Node …）。
    pub(crate) family: String,
    /// 钉住的具体版本；空表示未指定版本。
    pub(crate) version: String,
}

/// 包名 → 绑定到它的工具清单（反向索引，打开窗口时由父工作区算好传入）。
pub(crate) type BoundMap = HashMap<String, Vec<BoundTool>>;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) enum Pane {
    #[default]
    Inventory,
    Results,
}

/// 列表排序方式：默认按包名，其余按体积 / 版本数 / 最近安装。
#[derive(Clone, Copy, Eq, PartialEq, Default)]
pub(crate) enum Sort {
    #[default]
    Name,
    Size,
    Versions,
    Recent,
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
    pub(crate) started: LocalTime,
    pub(crate) finished: Option<LocalTime>,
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
            started: LocalTime::now(),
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
            activity.finished = Some(LocalTime::now());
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
    /// 主工作区弱引用：任务进度要回写到托盘提示与窗口标题。
    pub(crate) owner: Option<WeakEntity<Workspace>>,
    /// 软件源清单的本地索引；与根目录一起保存，换根目录即视为过期。
    pub(crate) index: Option<Rc<crate::scoop::index::Index>>,
    pub(crate) index_root: Option<PathBuf>,
    pub(crate) index_busy: bool,
    /// 搜索页勾选待安装的目标（`bucket/name`）。
    pub(crate) install_queue: HashSet<String>,
    /// 搜索页键盘光标所在的目标。
    pub(crate) cursor: Option<String>,
    /// 列表排序方式。
    pub(crate) sort: Sort,
    /// 按软件源过滤；`None` 表示全部。
    pub(crate) bucket: Option<String>,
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
