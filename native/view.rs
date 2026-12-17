mod design;
mod dialogs;
mod entry_preview;
mod file_actions;
mod guide;
mod icons;
mod launch_settings;
mod layout;
mod motion;
mod notes;
mod processes;
mod scoop_manager;
mod settings_page;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    App, AppContext, Context, Entity, ExternalPaths, FocusHandle, KeyBinding, Keystroke,
    OperatingSystem, PathPromptOptions, ScrollStrategy, Task, UniformListScrollHandle, Window,
    WindowBounds, WindowId, actions,
};
use gpui_component::{
    Theme, ThemeMode, WindowExt,
    input::{InputEvent, InputState},
    notification::Notification,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::{
    catalog::{self, Catalog, Kind},
    index::{self, Snapshot},
    launch,
    storage::{Settings, Store},
};

const BUTTON_HEIGHT: f32 = 32.;

fn button(id: impl Into<gpui::ElementId>) -> gpui_component::button::Button {
    use gpui::Styled as _;
    gpui_component::button::Button::new(id)
        .h(gpui::px(BUTTON_HEIGHT))
        .cursor_pointer()
}

/// Compare watcher paths and saved workspace roots on the same normalized key.
/// Windows watchers may report a `\\?\` verbatim prefix while the root does not.
fn watch_key(path: &str) -> String {
    let key = crate::storage::path_key(path.strip_prefix("\\\\?\\").unwrap_or(path));
    if key.len() > 3 {
        key.trim_end_matches('\\').to_owned()
    } else {
        key
    }
}

actions!(
    superbay,
    [
        Find,
        Refresh,
        Previous,
        Next,
        Left,
        Right,
        Run,
        RunElevated,
        RunWithArgs,
        Pin,
        SelectAll,
        CopyPaths,
        PreviewSelection,
        EscapeWorkspace,
        EditNote,
        SaveNote,
        ToggleDetail,
        ClearFilters,
        OpenSettings
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, Some("SuperBay")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("Settings")),
        KeyBinding::new("escape", EscapeWorkspace, Some("Settings")),
        KeyBinding::new("ctrl-k", Find, Some("SuperBay")),
        KeyBinding::new("f5", Refresh, Some("SuperBay")),
        KeyBinding::new("ctrl-b", ToggleDetail, Some("SuperBay")),
        KeyBinding::new("ctrl-shift-f", ClearFilters, Some("SuperBay")),
        KeyBinding::new("up", Previous, Some("SuperBay && !Input")),
        KeyBinding::new("down", Next, Some("SuperBay && !Input")),
        KeyBinding::new("left", Left, Some("SuperBay && !Input")),
        KeyBinding::new("right", Right, Some("SuperBay && !Input")),
        KeyBinding::new("enter", Run, Some("SuperBay && !Input")),
        KeyBinding::new("ctrl-enter", RunElevated, Some("SuperBay")),
        KeyBinding::new("shift-enter", RunWithArgs, Some("SuperBay")),
        KeyBinding::new("ctrl-d", Pin, Some("SuperBay && !Input")),
        KeyBinding::new("ctrl-a", SelectAll, Some("SuperBay && !Input")),
        KeyBinding::new("ctrl-c", CopyPaths, Some("SuperBay && !Input")),
        KeyBinding::new("space", PreviewSelection, Some("SuperBay && !Input")),
        KeyBinding::new("escape", EscapeWorkspace, Some("SuperBay")),
        KeyBinding::new("f2", EditNote, Some("SuperBay && !Input")),
        KeyBinding::new("ctrl-s", SaveNote, Some("SuperBay")),
    ]);
}

pub fn report_startup_error(error: &str) {
    crate::platform::dialog::error(error);
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Scope {
    All,
    Pinned,
    Recent,
    Category(usize),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum CloseAction {
    Ask,
    Tray,
    Quit,
}

impl CloseAction {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Tray => "tray",
            Self::Quit => "quit",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ask => "每次询问",
            Self::Tray => "收起到托盘",
            Self::Quit => "退出程序",
        }
    }

    pub(crate) fn from_key(value: &str) -> Self {
        match value {
            "tray" => Self::Tray,
            "quit" => Self::Quit,
            _ => Self::Ask,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultSort {
    Relevance,
    Name,
    Type,
    LastUsed,
    Modified,
    Size,
}

impl ResultSort {
    const OPTIONS: [Self; 6] = [
        Self::Relevance,
        Self::Name,
        Self::Type,
        Self::LastUsed,
        Self::Modified,
        Self::Size,
    ];

    fn from_key(value: &str) -> Self {
        match value {
            "name" => Self::Name,
            "type" => Self::Type,
            "last_used" => Self::LastUsed,
            "modified" => Self::Modified,
            "size" => Self::Size,
            _ => Self::Relevance,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Name => "name",
            Self::Type => "type",
            Self::LastUsed => "last_used",
            Self::Modified => "modified",
            Self::Size => "size",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Relevance => "默认顺序",
            Self::Name => "名称",
            Self::Type => "类型",
            Self::LastUsed => "最近打开",
            Self::Modified => "最近修改",
            Self::Size => "文件大小",
        }
    }
}

pub struct Workspace {
    settings: Option<Settings>,
    root: Option<PathBuf>,
    catalog: Catalog,
    search: Entity<InputState>,
    query: String,
    selected: Option<usize>,
    hovered: Option<usize>,
    group_selection: HashSet<usize>,
    selection_anchor: Option<usize>,
    scope: Scope,
    kind: Option<Kind>,
    sort: ResultSort,
    dense: bool,
    grid: bool,
    columns: usize,
    results_width: Option<gpui::Pixels>,
    expanded_categories: HashSet<PathBuf>,
    results: Vec<usize>,
    list: UniformListScrollHandle,
    list_focus: FocusHandle,
    details: bool,
    scanning: bool,
    all_workspaces: bool,
    pending_scan: bool,
    pending_full: bool,
    pending_roots: HashSet<String>,
    generation: u64,
    root_catalog_cache: HashMap<String, Catalog>,
    error: Option<String>,
    watcher: Option<(RecommendedWatcher, Task<()>)>,
    backends: HashMap<PathBuf, launch::Backend>,
    hub_window: Option<gpui::WindowHandle<gpui_component::Root>>,
    settings_window: Option<gpui::WindowHandle<gpui_component::Root>>,
    notes: HashMap<PathBuf, notes::Draft>,
    launch_preview: entry_preview::LaunchPreview,
    plan_input_watch: Option<gpui::Subscription>,
    settings_page: Option<gpui::WeakEntity<settings_page::SettingsPage>>,
    guide: bool,
    tray: Option<crate::tray::Handle>,
    autostart: bool,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (settings, error) = match Settings::load() {
            Ok(settings) => (Some(settings), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let root = settings.as_ref().and_then(Settings::workspace);
        let guide = settings
            .as_ref()
            .is_some_and(|settings| !settings.guide_seen());
        let sort = ResultSort::from_key(
            settings
                .as_ref()
                .map(Settings::result_sort)
                .unwrap_or_default(),
        );
        let dense = settings.as_ref().is_some_and(Settings::dense_results);
        let grid = settings.as_ref().is_some_and(Settings::grid_results);
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索名称、拼音、标签、备注"));
        cx.subscribe_in(
            &search,
            window,
            |this, search, event, window, cx| match event {
                InputEvent::Change => {
                    this.query = catalog::normalize(search.read(cx).value().as_ref());
                    this.rebuild(true, cx);
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } if !window.has_active_dialog(cx) => {
                    this.run_selected(window, cx);
                }
                _ => {}
            },
        )
        .detach();
        cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx))
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.cancel_hotkey_recording(cx);
            }
        })
        .detach();
        let view = Self {
            settings,
            root,
            search,
            query: String::new(),
            selected: None,
            hovered: None,
            group_selection: HashSet::new(),
            selection_anchor: None,
            scope: Scope::All,
            kind: None,
            sort,
            dense,
            grid,
            columns: 1,
            results_width: None,
            expanded_categories: HashSet::new(),
            catalog: Catalog::default(),
            results: Vec::new(),
            list: UniformListScrollHandle::new(),
            list_focus: cx.focus_handle(),
            details: window.viewport_size().width >= gpui::px(1050.),
            scanning: false,
            all_workspaces: false,
            pending_scan: false,
            pending_full: false,
            pending_roots: HashSet::new(),
            generation: 0,
            root_catalog_cache: HashMap::new(),
            error,
            watcher: None,
            backends: HashMap::new(),
            hub_window: None,
            settings_window: None,
            notes: HashMap::new(),
            launch_preview: entry_preview::LaunchPreview::default(),
            plan_input_watch: None,
            settings_page: None,
            guide,
            tray: None,
            autostart: crate::autostart::enabled(),
        };
        view.apply_theme(window, cx);
        cx.on_next_frame(window, |this, window, cx| {
            if this.guide {
                this.list_focus.focus(window, cx);
            } else {
                this.focus_search(window, cx);
            }
            this.refresh(window, cx);
            this.watch(window, cx);
        });
        view
    }

    fn apply_theme(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings.as_ref().map(Settings::theme) {
            Some("light") => Theme::change(ThemeMode::Light, Some(window), cx),
            Some("dark") => Theme::change(ThemeMode::Dark, Some(window), cx),
            _ => Theme::sync_system_appearance(Some(window), cx),
        }
        layout::Palette::apply(cx);
        cx.notify();
    }

    fn set_theme(&mut self, next: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let message = match next {
            "light" => "浅色主题",
            "dark" => "深色主题",
            _ => "跟随系统主题",
        };
        match settings.set_theme(next) {
            Ok(()) => {
                self.apply_theme(window, cx);
                window.push_notification(message, cx);
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn set_terminal_shell(&mut self, shell: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let message = match shell {
            "powershell" => "默认终端已切换为 PowerShell",
            _ => "默认终端已切换为命令提示符",
        };
        match settings.set_terminal_shell(shell) {
            Ok(()) => {
                window.push_notification(message, cx);
                cx.notify();
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn notify_error(error: anyhow::Error, window: &mut Window, cx: &mut App) {
        crate::diagnostics::warn(format!("操作失败 · {error:#}"));
        window.push_notification(Notification::error(format!("{error:#}")), cx);
    }

    fn pick_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: Some("选择工具目录".into()),
        });
        cx.spawn_in(window, async move |view, cx| match selection.await {
            Ok(Ok(Some(paths))) => {
                if let Some(root) = paths.into_iter().next() {
                    let _ = cx.update(|window, cx| {
                        view.update(cx, |this, cx| {
                            if let Some(settings) = this.settings.as_mut() {
                                match settings.add_workspace(&root) {
                                    Ok(()) => this.activate_workspace(root, window, cx),
                                    Err(error) => Self::notify_error(error, window, cx),
                                }
                            }
                        })
                    });
                }
            }
            Ok(Err(error)) => {
                let _ = cx.update(|window, cx| Self::notify_error(error, window, cx));
            }
            _ => {}
        })
        .detach();
    }

    /// 悬停只记住“当前这一行”，动效层按它切换淡入/淡出，
    /// 状态没变就不重绘，避免鼠标掠过列表时整屏刷帧。
    pub(super) fn set_hovered(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.hovered != index {
            self.hovered = index;
            cx.notify();
        }
    }

    /// 从资源管理器拖进来的路径：目录直接收作工作区，其余情况给一句提示。
    /// 这是启动器最高频的“换目录”动作，比点开对话框选路径快得多。
    fn adopt_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = paths.paths().iter().find(|path| path.is_dir()).cloned() else {
            window.push_notification("拖入一个文件夹即可切换到该工作区", cx);
            return;
        };
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        if let Err(error) = settings.add_workspace(&root) {
            Self::notify_error(error, window, cx);
            return;
        }
        self.activate_workspace(root.clone(), window, cx);
        window.push_notification(format!("已切换到 {}", root.display()), cx);
    }

    fn switch_workspace(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        if let Err(error) = settings.set_workspace(&root) {
            Self::notify_error(error, window, cx);
            return;
        }
        self.activate_workspace(root, window, cx);
    }

    fn activate_workspace(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.root = Some(root);
        self.all_workspaces = false;
        if self.guide {
            self.dismiss_guide(window, cx);
        }
        self.reset_catalog(window, cx);
    }

    fn toggle_named_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        match settings.set_named_only(!settings.named_only()) {
            Ok(()) => self.reset_catalog(window, cx),
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn toggle_empty_categories(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let hide = !settings.hide_empty_categories();
        if let Err(error) = settings.set_hide_empty_categories(hide) {
            Self::notify_error(error, window, cx);
            return;
        }
        if hide
            && let Scope::Category(id) = self.scope
            && !self.catalog.categories[id].has_launchable_entries
        {
            self.scope = Scope::All;
            self.rebuild(true, cx);
        }
        cx.notify();
    }

    pub(crate) fn attach_tray(&mut self, handle: crate::tray::Handle) {
        self.tray = Some(handle);
    }

    pub(crate) fn close_action(&self) -> CloseAction {
        self.settings
            .as_ref()
            .map(|settings| CloseAction::from_key(settings.close_action()))
            .unwrap_or(CloseAction::Ask)
    }

    pub(crate) fn save_close_action(&mut self, action: CloseAction) -> anyhow::Result<()> {
        let Some(settings) = self.settings.as_mut() else {
            anyhow::bail!("无法读取应用设置");
        };
        settings.set_close_action(action.key())
    }

    fn set_close_action(
        &mut self,
        action: CloseAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.save_close_action(action) {
            Ok(()) => cx.notify(),
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    pub(crate) fn take_tray_hint(&mut self) -> bool {
        let Some(settings) = self.settings.as_mut() else {
            return false;
        };
        if settings.tray_hint_shown() {
            return false;
        }
        settings.set_tray_hint_shown(true).is_ok()
    }

    pub(crate) fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings_window(cx);
        let show_hint = self.take_tray_hint();
        crate::tray::hide(window);
        if show_hint && let Some(tray) = &self.tray {
            tray.hint();
        }
    }

    pub(crate) fn is_settings_window(&self, window: &Window) -> bool {
        self.settings_window
            .is_some_and(|handle| handle.window_id() == window.window_handle().window_id())
    }

    pub(crate) fn clear_settings_state(&mut self, window_id: WindowId, cx: &mut Context<Self>) {
        if self
            .settings_window
            .is_some_and(|handle| handle.window_id() == window_id)
        {
            self.settings_window = None;
        }
        self.settings_page = None;
        cx.notify();
    }

    pub(crate) fn close_settings_window(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.settings_window.take() else {
            self.settings_page = None;
            return;
        };
        if handle
            .update(cx, |_, window, _| window.remove_window())
            .is_err()
        {
            self.settings_page = None;
        }
    }

    pub(crate) fn quit_app(&mut self, cx: &mut Context<Self>) {
        crate::diagnostics::info("退出");
        self.settings_page = None;
        cx.quit();
    }

    /// Remember the window frame so the next launch lands where the user left
    /// it instead of resetting to the centered default every time.
    pub(crate) fn persist_window(&mut self, window: &Window, _cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(bounds) => (bounds, false),
        };
        let placement = crate::storage::WindowPlacement {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
            maximized,
        };
        if let Err(error) = settings.set_window_placement(placement) {
            crate::diagnostics::warn(format!("无法保存窗口位置 · {error:#}"));
        }
    }

    fn apply_hotkey(
        &mut self,
        hotkey: Option<Keystroke>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let Some(tray) = self.tray.clone() else {
            anyhow::bail!("托盘不可用，暂时无法设置快捷键");
        };
        let previous = tray.hotkey();
        tray.set_hotkey(hotkey.clone())?;
        let stored = hotkey
            .as_ref()
            .map(|hotkey| hotkey.unparse(OperatingSystem::Windows))
            .unwrap_or_default();
        let Some(settings) = self.settings.as_mut() else {
            let _ = tray.set_hotkey(previous);
            anyhow::bail!("无法读取应用设置");
        };
        if let Err(error) = settings.set_hotkey(&stored) {
            let _ = tray.set_hotkey(previous);
            return Err(error);
        }
        let message = match &hotkey {
            Some(hotkey) => format!(
                "唤起快捷键已更新为 {}",
                gpui_component::kbd::Kbd::format(hotkey)
            ),
            None => "已停用唤起快捷键".to_owned(),
        };
        window.push_notification(message, cx);
        cx.notify();
        Ok(())
    }

    fn set_start_minimized(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if enabled && self.tray.is_none() {
            Self::notify_error(anyhow::anyhow!("托盘不可用，无法在启动时隐藏"), window, cx);
            return;
        }
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        match settings.set_start_minimized(enabled) {
            Ok(()) => cx.notify(),
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn set_autostart(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        match crate::autostart::apply(enabled) {
            Ok(()) => {
                self.autostart = enabled;
                window.push_notification(
                    if enabled {
                        "登录 Windows 后将在托盘中启动"
                    } else {
                        "已关闭开机自动启动"
                    },
                    cx,
                );
                cx.notify();
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn search_all_workspaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.all_workspaces {
            self.all_workspaces = true;
            self.reset_catalog(window, cx);
        } else {
            self.scope = Scope::All;
            self.rebuild(true, cx);
        }
        self.focus_search(window, cx);
    }

    fn show_current_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.all_workspaces {
            self.all_workspaces = false;
            self.reset_catalog(window, cx);
        } else {
            self.scope = Scope::All;
            self.rebuild(true, cx);
        }
    }

    fn reset_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.scanning = false;
        self.pending_scan = false;
        self.pending_full = false;
        self.pending_roots.clear();
        self.root_catalog_cache.clear();
        self.catalog = Catalog::default();
        self.expanded_categories.clear();
        self.scope = Scope::All;
        self.kind = None;
        self.selected = None;
        self.launch_preview = entry_preview::LaunchPreview::default();
        self.rebuild(true, cx);
        self.refresh(window, cx);
        self.watch(window, cx);
    }

    fn workspace_roots(&self) -> Vec<(String, PathBuf)> {
        let mut roots = self
            .settings
            .as_ref()
            .filter(|_| self.all_workspaces)
            .map(Settings::presets)
            .unwrap_or_default();
        if let Some(root) = &self.root {
            let key = crate::storage::path_key(&root.to_string_lossy());
            let name = roots
                .iter()
                .find(|(_, path)| crate::storage::path_key(&path.to_string_lossy()) == key)
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| catalog::file_name(root));
            roots.insert(0, (name, root.clone()));
        }
        let mut seen = HashSet::new();
        roots.retain(|(_, path)| seen.insert(crate::storage::path_key(&path.to_string_lossy())));
        roots
    }

    fn toggle_workspace_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(settings)) = (&self.root, self.settings.as_mut()) else {
            return;
        };
        let mut presets = settings.presets();
        let key = crate::storage::path_key(&root.to_string_lossy());
        let message = if let Some(index) = presets
            .iter()
            .position(|(_, path)| crate::storage::path_key(&path.to_string_lossy()) == key)
        {
            presets.remove(index);
            "已移除工作区快捷入口"
        } else {
            presets.push((catalog::file_name(root), root.clone()));
            "已保存工作区快捷入口"
        };
        match settings.set_presets(&presets) {
            Ok(()) => {
                window.push_notification(message, cx);
                if self.all_workspaces {
                    self.reset_catalog(window, cx);
                }
                cx.notify();
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watcher = None;
        let roots = self.workspace_roots();
        if roots.is_empty() {
            return;
        }
        let watch_roots: Vec<String> = roots
            .iter()
            .map(|(_, root)| watch_key(&root.to_string_lossy()))
            .collect();
        let (sender, receiver) = async_channel::bounded(256);
        let overflow = Arc::new(AtomicBool::new(false));
        let watcher_overflow = overflow.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else { return };
            let send = |name: String| {
                if sender.try_send(name).is_err() {
                    watcher_overflow.store(true, Ordering::Relaxed);
                }
            };
            if event.paths.is_empty() {
                send("*".to_owned());
                return;
            }
            for path in &event.paths {
                if catalog::is_noise_path(path) {
                    continue;
                }
                let key = watch_key(&path.to_string_lossy());
                let mut matched = false;
                for root in &watch_roots {
                    if key == *root
                        || key
                            .strip_prefix(root.as_str())
                            .is_some_and(|rest| rest.starts_with('\\'))
                    {
                        send(root.clone());
                        matched = true;
                    }
                }
                if !matched {
                    // A path outside a known prefix still means the recursive
                    // watch saw something; fall back to a full refresh.
                    send("*".to_owned());
                }
            }
        })
        .and_then(|mut watcher| {
            let mut watched = HashSet::new();
            let mut first_error = None;
            for (_, root) in &roots {
                if let Ok(path) = root.canonicalize()
                    && watched.iter().all(|parent| !path.starts_with(parent))
                {
                    match watcher.watch(root, RecursiveMode::Recursive) {
                        Ok(()) => {
                            watched.insert(path);
                        }
                        Err(error) => {
                            first_error.get_or_insert(error);
                        }
                    }
                }
            }
            if watched.is_empty()
                && let Some(error) = first_error
            {
                return Err(error);
            }
            Ok(watcher)
        });
        match watcher {
            Ok(watcher) => {
                let timer = cx.background_executor().clone();
                let task = cx.spawn_in(window, async move |view, cx| {
                    // Trailing-edge debounce: a burst keeps pushing the deadline back
                    // until the stream goes quiet for one window, so one build or
                    // extraction collapses into a single refresh instead of a scan
                    // every 300 ms.
                    const QUIET: Duration = Duration::from_millis(160);
                    const DEADLINE: Duration = Duration::from_millis(1_800);
                    let absorb = |name: String, full: &mut bool, changed: &mut HashSet<String>| {
                        if name == "*" {
                            *full = true;
                        } else {
                            changed.insert(name);
                        }
                    };
                    loop {
                        let Ok(first) = receiver.recv().await else {
                            break;
                        };
                        let mut full = false;
                        let mut changed = HashSet::new();
                        absorb(first, &mut full, &mut changed);
                        let deadline = Instant::now() + DEADLINE;
                        loop {
                            timer.timer(QUIET).await;
                            let mut active = false;
                            while let Ok(name) = receiver.try_recv() {
                                absorb(name, &mut full, &mut changed);
                                active = true;
                            }
                            if !active || Instant::now() >= deadline {
                                break;
                            }
                        }
                        full |= overflow.swap(false, Ordering::Relaxed);
                        let update = if full {
                            Some(None)
                        } else if changed.is_empty() {
                            None
                        } else {
                            Some(Some(changed))
                        };
                        let Some(changed) = update else {
                            continue;
                        };
                        if cx
                            .update(|window, cx| {
                                view.update(cx, |this, cx| {
                                    this.refresh_changed(window, cx, changed)
                                })
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });
                self.watcher = Some((watcher, task));
            }
            Err(error) => {
                Self::notify_error(anyhow::anyhow!("无法监听工作区：{error}"), window, cx)
            }
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_changed(window, cx, None);
    }

    fn cached_root<'a>(
        changed: Option<&HashSet<String>>,
        key: &str,
        cache: &'a HashMap<String, Catalog>,
    ) -> Option<&'a Catalog> {
        match changed {
            Some(changed) if !changed.contains(key) => cache.get(key),
            _ => None,
        }
    }

    /// `changed` is `None` for a full scan, or the set of workspace roots whose
    /// contents changed. Unaffected roots are served from the in-memory catalog
    /// cache so a build in one workspace no longer rescans the others.
    fn refresh_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        changed: Option<HashSet<String>>,
    ) {
        let Some(settings) = &self.settings else {
            return;
        };
        let roots = self.workspace_roots();
        if roots.is_empty() {
            return;
        }
        if self.scanning {
            self.pending_scan = true;
            match &changed {
                Some(roots) => self.pending_roots.extend(roots.iter().cloned()),
                None => self.pending_full = true,
            }
            return;
        }
        self.scanning = true;
        self.error = None;
        let started = Instant::now();
        let generation = self.generation;
        let database = settings.database();
        let depth = settings.scan_depth();
        let named_only = settings.named_only();
        let executor = cx.background_executor().clone();
        let mut parts = Vec::with_capacity(roots.len());
        let mut scan_keys = HashMap::new();
        let mut tasks = Vec::new();
        for (index, (name, root)) in roots.iter().enumerate() {
            let key = watch_key(&root.to_string_lossy());
            let reused =
                Self::cached_root(changed.as_ref(), &key, &self.root_catalog_cache).cloned();
            if let Some(catalog) = reused {
                parts.push(Some(catalog));
                continue;
            }
            parts.push(None);
            scan_keys.insert(index, key);
            let name = name.clone();
            let root = root.clone();
            let database = database.clone();
            tasks.push(executor.spawn(async move {
                if let Ok(store) = Store::shared(&database)
                    && let Ok(Some(snapshot)) = index::load(&store, &root)
                    && index::fresh(&snapshot, &root)
                {
                    return (index, name, Ok(snapshot.to_catalog()), false);
                }
                let result = catalog::scan_workspace(&root, name.clone(), depth, named_only);
                if let Ok(catalog) = &result
                    && let Ok(store) = Store::shared(&database)
                {
                    let snapshot = Snapshot::from_catalog(catalog, &root);
                    let _ = index::save(&store, &root, &snapshot);
                }
                (index, name, result, true)
            }));
        }
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let mut unavailable = Vec::new();
            let mut refreshed = Vec::new();
            let mut failed_keys = Vec::new();
            let mut scanned = 0usize;
            for task in tasks {
                match task.await {
                    (index, _, Ok(catalog), from_scan) => {
                        if let Some(key) = scan_keys.get(&index) {
                            refreshed.push((key.clone(), catalog.clone()));
                        }
                        if from_scan {
                            scanned += 1;
                        }
                        parts[index] = Some(catalog);
                    }
                    (index, name, Err(error), _) => {
                        if let Some(key) = scan_keys.get(&index) {
                            failed_keys.push(key.clone());
                        }
                        unavailable.push((name, error));
                    }
                }
            }
            let warnings = match unavailable.as_slice() {
                [] => None,
                [(_, error)] => Some(format!("{error:#}")),
                _ => Some(format!(
                    "部分工作区不可用 · {}",
                    unavailable
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join("、")
                )),
            };
            let catalogs: Vec<_> = parts.into_iter().flatten().collect();
            let result = executor
                .spawn(async move { catalog::merge(catalogs, &database) })
                .await;
            match &result {
                Ok(catalog) => crate::diagnostics::info(format!(
                    "扫描完成 · {} 分类 / {} 条目 · {} ms · 重扫 {} / 复用 {} 个工作区",
                    catalog.categories.len(),
                    catalog.entries.len(),
                    started.elapsed().as_millis(),
                    scanned,
                    refreshed.len().saturating_sub(scanned)
                )),
                Err(error) => crate::diagnostics::error(format!("扫描失败 · {error:#}")),
            }
            if let Some(warning) = &warnings {
                crate::diagnostics::warn(format!("工作区提醒 · {warning}"));
            }
            let _ = cx.update(|window, cx| {
                view.update(cx, |this, cx| {
                    if generation != this.generation {
                        return;
                    }
                    this.scanning = false;
                    for key in failed_keys {
                        this.root_catalog_cache.remove(&key);
                    }
                    for (key, catalog) in refreshed {
                        this.root_catalog_cache.insert(key, catalog);
                    }
                    match result {
                        Ok(catalog) => {
                            this.error = warnings;
                            let category_path = match this.scope {
                                Scope::Category(index) => {
                                    Some(&this.catalog.categories[index].path)
                                }
                                _ => None,
                            };
                            if let Some(path) = category_path {
                                this.scope = catalog
                                    .categories
                                    .iter()
                                    .position(|category| &category.path == path)
                                    .map(Scope::Category)
                                    .unwrap_or(Scope::All);
                            }
                            this.selected = this.selected.and_then(|index| {
                                let path = &this.catalog.entries[index].path;
                                catalog.entries.iter().position(|entry| &entry.path == path)
                            });
                            if !this.group_selection.is_empty() {
                                let paths: HashSet<_> = this
                                    .group_selection
                                    .iter()
                                    .map(|&id| &this.catalog.entries[id].path)
                                    .collect();
                                this.group_selection = catalog
                                    .entries
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(id, entry)| {
                                        paths.contains(&entry.path).then_some(id)
                                    })
                                    .collect();
                            }
                            this.selection_anchor = this.selected;
                            this.catalog = catalog;
                            this.rebuild(false, cx);
                        }
                        Err(error) => this.error = Some(format!("{error:#}")),
                    }
                    if this.pending_full {
                        this.pending_full = false;
                        this.pending_roots.clear();
                        this.pending_scan = false;
                        this.refresh(window, cx);
                    } else if !this.pending_roots.is_empty() {
                        let roots = std::mem::take(&mut this.pending_roots);
                        this.pending_scan = false;
                        this.refresh_changed(window, cx, Some(roots));
                    } else {
                        this.pending_scan = false;
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    fn rebuild(&mut self, reset: bool, cx: &mut Context<Self>) {
        let has_query = !self.query.trim().is_empty();
        let query = has_query.then(|| crate::search::parse(&self.query));
        let hits: Vec<Option<u32>> = query
            .as_ref()
            .map(|query| {
                let mut scores = vec![None; self.catalog.entries.len()];
                for hit in crate::search::rank(&self.catalog.entries, query, 0) {
                    scores[hit.entry] = Some(hit.score);
                }
                scores
            })
            .unwrap_or_default();
        let mut ranked: Vec<_> = self
            .catalog
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let matches_scope = match self.scope {
                    Scope::All => true,
                    Scope::Pinned => entry.metadata.pinned,
                    Scope::Recent => {
                        !entry.metadata.last_run.is_empty() && !entry.metadata.recent_hidden
                    }
                    Scope::Category(id) => {
                        entry.category == id
                            || ((self.all_workspaces || id > 0)
                                && self.catalog.categories[entry.category]
                                    .path
                                    .starts_with(&self.catalog.categories[id].path))
                    }
                };
                if !matches_scope
                    || !entry.is_launchable()
                    || self.kind.is_some_and(|kind| !entry.kinds.contains(&kind))
                {
                    return None;
                }
                let score = match &query {
                    Some(_) => hits[index]?,
                    None => 0,
                };
                Some((index, score))
            })
            .collect();
        if has_query
            || self.scope == Scope::Recent
            || matches!(
                self.sort,
                ResultSort::Type | ResultSort::LastUsed | ResultSort::Modified | ResultSort::Size
            )
        {
            ranked.sort_unstable_by(|&(a, sa), &(b, sb)| {
                let first = &self.catalog.entries[a];
                let second = &self.catalog.entries[b];
                let by_recency = || second.metadata.last_run.cmp(&first.metadata.last_run);
                match self.sort {
                    ResultSort::Relevance => sb.cmp(&sa).then_with(|| {
                        if self.scope == Scope::Recent {
                            by_recency()
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    }),
                    ResultSort::Name => a.cmp(&b),
                    ResultSort::Type => first.kinds[0].cmp(&second.kinds[0]),
                    ResultSort::LastUsed => by_recency(),
                    ResultSort::Modified => second.modified.cmp(&first.modified),
                    ResultSort::Size => second.file_size.cmp(&first.file_size),
                }
                .then_with(|| a.cmp(&b))
            });
        }
        self.results = ranked.into_iter().map(|(index, _)| index).collect();
        if reset {
            self.group_selection.clear();
        } else if !self.group_selection.is_empty() {
            let visible: HashSet<_> = self.results.iter().copied().collect();
            self.group_selection.retain(|id| visible.contains(id));
            if self.group_selection.len() == 1 {
                self.selected = self.group_selection.drain().next();
            }
        }
        if reset
            || self
                .selected
                .is_none_or(|index| !self.results.contains(&index))
        {
            self.selected = self.results.first().copied();
        }
        if reset {
            self.selection_anchor = self.selected;
        }
        if reset && !self.results.is_empty() {
            self.list.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| input.focus(window, cx));
    }

    pub(crate) fn summon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.has_active_dialog(cx) && !self.guide {
            self.focus_search(window, cx);
        }
    }

    /// 托盘菜单「环境管理」：窗口已召回，这里只负责把面板打开或激活。
    pub(crate) fn open_tray_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.runtime_hub(window, cx);
        cx.notify();
    }

    /// 把后台任务进度写进托盘提示，`None` 表示回到空闲态。
    pub(crate) fn set_tray_status(&self, status: Option<&str>) {
        if let Some(tray) = &self.tray {
            tray.set_status(status);
        }
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.kind = None;
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.query.clear();
        self.rebuild(true, cx);
    }

    fn navigate(
        &mut self,
        forward: bool,
        step: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.results.is_empty() {
            return;
        }
        let position = self
            .selected
            .and_then(|id| self.results.iter().position(|value| *value == id));
        let position = if !self.list_focus.is_focused(window) {
            position.unwrap_or(0)
        } else if forward {
            position
                .map(|ix| (ix + step).min(self.results.len() - 1))
                .unwrap_or(0)
        } else {
            position.unwrap_or(0).saturating_sub(step)
        };
        self.list_focus.focus(window, cx);
        self.selected = Some(self.results[position]);
        self.selection_anchor = self.selected;
        self.group_selection.clear();
        self.list.scroll_to_item(
            position / self.columns,
            if forward {
                ScrollStrategy::Bottom
            } else {
                ScrollStrategy::Top
            },
        );
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&catalog::Entry> {
        self.selected.and_then(|id| self.catalog.entries.get(id))
    }

    fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.group_selection.is_empty() {
            self.pin_selection(None, window, cx);
            return;
        }
        let (Some(id), Some(settings)) = (self.selected, &self.settings) else {
            return;
        };
        let entry = &mut self.catalog.entries[id];
        let next = !entry.metadata.pinned;
        match Store::shared(&settings.database()).and_then(|db| db.pin(entry.data_path(), next)) {
            Ok(()) => {
                entry
                    .metadata
                    .stored_path
                    .get_or_insert_with(|| entry.path.clone());
                entry.metadata.pinned = next;
                self.rebuild(false, cx);
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    pub(super) fn remove_from_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selected_ids();
        let Some(database) = self.settings.as_ref().map(Settings::database) else {
            return;
        };
        let paths: Vec<_> = ids
            .iter()
            .filter_map(|&id| {
                let entry = &self.catalog.entries[id];
                (!entry.metadata.last_run.is_empty() && !entry.metadata.recent_hidden)
                    .then(|| entry.data_path().to_path_buf())
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        match Store::shared(&database).and_then(|store| store.hide_recent(&paths)) {
            Ok(_) => {
                for &id in &ids {
                    let entry = &mut self.catalog.entries[id];
                    if !entry.metadata.last_run.is_empty() {
                        entry.metadata.recent_hidden = true;
                    }
                }
                if self.scope == Scope::Recent {
                    self.rebuild(false, cx);
                } else {
                    cx.notify();
                }
                window.push_notification(format!("已从最近中移除 {} 项", paths.len()), cx);
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    pub(super) fn clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(database) = self.settings.as_ref().map(Settings::database) else {
            return;
        };
        match Store::shared(&database).and_then(|store| store.clear_recent()) {
            Ok(count) => {
                for entry in &mut self.catalog.entries {
                    if !entry.metadata.last_run.is_empty() {
                        entry.metadata.recent_hidden = true;
                    }
                }
                if self.scope == Scope::Recent {
                    self.rebuild(true, cx);
                } else {
                    cx.notify();
                }
                window.push_notification(
                    if count == 0 {
                        "最近使用已经是空的".to_owned()
                    } else {
                        format!("已清空最近使用 · {count} 项")
                    },
                    cx,
                );
            }
            Err(error) => Self::notify_error(error, window, cx),
        }
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.group_selection.is_empty()
            && let Some(id) = self.selected
        {
            self.run_entry(id, None, false, None, window, cx);
        }
    }

    fn run_entry(
        &mut self,
        id: usize,
        args: Option<&str>,
        admin: bool,
        chosen: Option<&std::path::Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = &self.catalog.entries[id];
        let choice = entry.metadata.chosen_entry.clone();
        let has_command = entry
            .metadata
            .command
            .as_deref()
            .is_some_and(|command| !command.trim().is_empty());
        let has_plan = entry
            .metadata
            .plans
            .first()
            .and_then(|plan| plan["command"].as_str())
            .is_some_and(|command| !command.trim().is_empty());
        // Enter and the primary button mean "start this entry". A saved launch
        // method is more specific than opening the folder, so the first plan is
        // the default action. Explicit candidates, arguments and elevation keep
        // their existing ordering.
        if chosen.is_none()
            && args.is_none()
            && !admin
            && choice.is_none()
            && !has_command
            && has_plan
        {
            let path = entry.path.clone();
            self.run_plan(path, 0, window, cx);
            return;
        }
        let request = launch::Request {
            args: args.unwrap_or_default(),
            elevate: admin,
            chosen: chosen.or(choice.as_deref()),
            plan: None,
        };
        self.dispatch(id, request, args, window, cx);
    }

    fn dispatch(
        &mut self,
        id: usize,
        request: launch::Request<'_>,
        args: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = &self.settings else {
            return;
        };
        let entry = &mut self.catalog.entries[id];
        if let Err(error) = launch::run(entry, request, settings.terminal()) {
            Self::notify_error(anyhow::anyhow!(launch_failure(&error)), window, cx);
            return;
        }
        match Store::shared(&settings.database())
            .and_then(|db| db.record_run(entry.data_path(), args))
        {
            Ok(time) => {
                entry
                    .metadata
                    .stored_path
                    .get_or_insert_with(|| entry.path.clone());
                entry.metadata.runs = entry.metadata.runs.saturating_add(1);
                entry.metadata.last_run = time;
                entry.metadata.recent_hidden = false;
                if let Some(args) = args {
                    entry.metadata.last_args = args.to_owned();
                }
                window.push_notification(format!("已打开 {}", entry.name), cx);
                self.rebuild(false, cx);
            }
            Err(error) => {
                Self::notify_error(error.context("入口已打开，保存运行记录失败"), window, cx)
            }
        }
    }

    fn location(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.selected_entry()
            && let Err(error) = launch::open_location(entry)
        {
            Self::notify_error(error, window, cx);
        }
    }
}

fn launch_failure(error: &anyhow::Error) -> String {
    let raw = format!("{error:#}");
    let lower = raw.to_lowercase();
    let reason = if lower.contains("os error 2")
        || lower.contains("os error 3")
        || lower.contains("找不到")
        || lower.contains("not found")
    {
        "路径不存在或已被移动"
    } else if lower.contains("os error 5")
        || lower.contains("拒绝访问")
        || lower.contains("access is denied")
    {
        "权限不足，可能被安全软件拦截"
    } else if lower.contains("参数") || lower.contains("invalid argument") {
        "启动参数不正确"
    } else {
        "启动失败"
    };
    format!("{reason}：{raw}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_untouched_roots_reuse_the_catalog_cache() {
        let mut cache = HashMap::new();
        cache.insert("d:\\work".to_owned(), Catalog::default());
        cache.insert("d:\\other".to_owned(), Catalog::default());
        assert!(Workspace::cached_root(None, "d:\\work", &cache).is_none());
        assert!(Workspace::cached_root(Some(&HashSet::new()), "d:\\work", &cache).is_some());
        let changed = HashSet::from(["d:\\work".to_owned()]);
        assert!(Workspace::cached_root(Some(&changed), "d:\\work", &cache).is_none());
        assert!(Workspace::cached_root(Some(&changed), "d:\\other", &cache).is_some());
    }

    #[test]
    fn launch_failure_explains_missing_paths() {
        let error = anyhow::anyhow!("启动 D:/gone.exe 失败：os error 2");
        assert!(launch_failure(&error).starts_with("路径不存在"));
    }

    #[test]
    fn launch_failure_explains_permission_errors() {
        let error = anyhow::anyhow!("CreateProcess failed: 拒绝访问。 (os error 5)");
        assert!(launch_failure(&error).starts_with("权限不足"));
    }

    #[test]
    fn launch_failure_explains_invalid_arguments() {
        let error = anyhow::anyhow!("invalid argument: --profile");
        assert!(launch_failure(&error).starts_with("启动参数不正确"));
    }

    #[test]
    fn launch_failure_falls_back_to_generic_reason() {
        let error = anyhow::anyhow!("unknown failure");
        assert!(launch_failure(&error).starts_with("启动失败"));
    }
}
