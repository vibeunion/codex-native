use super::*;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::list::{List, ListDelegate, ListItem, ListState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectThreadItem {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub pinned: bool,
    pub archived: bool,
    pub running: bool,
    pub needs_approval: bool,
    pub has_worktree: bool,
    pub has_changes: bool,
    pub has_errors: bool,
    pub has_goal: bool,
    pub unread: bool,
    pub tags: Vec<String>,
    pub initiator: cnx_protocol::SessionInitiator,
    pub initiator_label: Option<String>,
    pub is_draft_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectTreeGroup {
    pub root: PathBuf,
    pub name: String,
    pub is_active: bool,
    pub exists_on_disk: bool,
    pub threads: Vec<ProjectThreadItem>,
}

#[derive(Clone)]
pub(super) struct ProjectRequest {
    path: PathBuf,
    intent: ProjectIntent,
}

#[derive(Clone)]
pub(super) enum ProjectEvent {
    Switch(ProjectRequest),
    SyncRoots(Vec<(PathBuf, Option<String>, Option<String>, bool)>),
    OpenProjectThread {
        root: PathBuf,
        session_id: Option<String>,
        start_new: bool,
        start_worktree: bool,
    },
    MoveSessionToProject {
        session_id: String,
        target_root: PathBuf,
    },
    RefreshTree,
}

pub(crate) fn standalone_workspace_dir() -> PathBuf {
    cnx_runtime::default_managed_data_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("codex-native"))
        .join("standalone")
}

pub(crate) fn normalize_workspace_path(path: PathBuf) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path;
    };
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(drive) = raw.strip_prefix(r"\\?\") {
        if drive.as_bytes().get(1) == Some(&b':') {
            return PathBuf::from(drive);
        }
    }
    path
}

fn is_installed_app_or_system_launch_dir(dir: &Path) -> bool {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    is_installed_app_or_system_launch_dir_with_exe(dir, exe_dir.as_deref())
}

fn is_installed_app_or_system_launch_dir_with_exe(dir: &Path, exe_dir: Option<&Path>) -> bool {
    if dir == Path::new("/") {
        return true;
    }
    let lower = dir.to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(r"\windows\system32") || lower.ends_with("/windows/system32") {
        return true;
    }
    let norm_dir =
        normalize_workspace_path(dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()));
    if !norm_dir.join(".git").exists()
        && norm_dir.join("unins000.exe").is_file()
        && (norm_dir.join("AppIcon.ico").is_file() || norm_dir.join("coreutils").is_dir())
    {
        return true;
    }
    if let Some(exe_dir) = exe_dir {
        let norm_exe = normalize_workspace_path(
            exe_dir
                .canonicalize()
                .unwrap_or_else(|_| exe_dir.to_path_buf()),
        );
        if norm_dir == norm_exe
            && !norm_dir.join(".git").exists()
            && (norm_dir.join("AppIcon.ico").is_file()
                || norm_dir.join("unins000.exe").is_file()
                || norm_dir.join("coreutils").is_dir())
        {
            return true;
        }
    }
    false
}

pub(crate) fn resolve_default_startup_workspace_dir() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        let clean_cwd = normalize_workspace_path(cwd);
        if !is_installed_app_or_system_launch_dir(&clean_cwd) {
            return clean_cwd;
        }
    }
    if let Ok(registry) = desktop_state::ProjectRegistryStore::default_store().load() {
        for root in registry.roots() {
            if !is_standalone_workspace(&root)
                && !is_installed_app_or_system_launch_dir(&root)
                && root.is_dir()
            {
                return normalize_workspace_path(root);
            }
        }
    }
    ensure_standalone_workspace_dir()
}

pub(crate) fn ensure_standalone_workspace_dir() -> PathBuf {
    let raw = standalone_workspace_dir();
    let _ = std::fs::create_dir_all(&raw);
    normalize_workspace_path(raw.canonicalize().unwrap_or(raw))
}

pub(crate) fn is_standalone_workspace(path: &Path) -> bool {
    if path.file_name().and_then(|s| s.to_str()) != Some("standalone") {
        return false;
    }
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .is_some_and(|parent| matches!(parent, "codex-native" | ".codex-native"))
}

pub(crate) fn can_switch_cached_project(storage_read_failed: bool, _storage_error: &str) -> bool {
    !storage_read_failed
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProjectIntent {
    session_id: String,
    navigation_generation: u64,
    run_generation: u64,
}

impl EventEmitter<ProjectEvent> for PiDesktopApp {}

pub(super) fn project_name(path: &Path) -> String {
    path.file_name()
        .filter(|name| !name.is_empty())
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn validate_directory(path: &Path) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(path.is_absolute(), "Project path must be absolute");
    let path = normalize_workspace_path(path.canonicalize()?);
    anyhow::ensure!(path.is_dir(), "Project path must be a directory");
    Ok(path)
}

fn resolve_project(path: &Path, known: &[PathBuf]) -> anyhow::Result<PathBuf> {
    let canonical = validate_directory(path)?;
    // A known alias must keep its original workspace store key.
    Ok(known
        .iter()
        .find(|root| root.canonicalize().ok().as_ref() == Some(&canonical))
        .cloned()
        .unwrap_or(canonical))
}

fn can_leave(
    executing: bool,
    importing: bool,
    codex_importing: bool,
    pending_preview: bool,
    read_failed: bool,
) -> bool {
    !executing && !importing && !codex_importing && !pending_preview && !read_failed
}

fn selection_is_current(expected: &ProjectIntent, active: &ProjectIntent, executing: bool) -> bool {
    expected == active && !executing
}

pub(super) fn project_session(
    history: &HashMap<String, Session>,
    active_id: &str,
    start_task: bool,
    title: &str,
) -> Session {
    history
        .get(active_id)
        .filter(|_| !start_task)
        .cloned()
        .unwrap_or_else(|| Session::new(desktop_state::new_id(), title))
}

fn menu_row_height(font_size: Pixels) -> Pixels {
    (font_size * 1.5 + px(12.)).max(px(28.))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ProjectMenuSelection {
    LocalPath(PathBuf),
    CloneGitHub(String),
}

pub(super) struct ProjectList {
    roots: Vec<PathBuf>,
    visible: Vec<PathBuf>,
    current: PathBuf,
    empty_label: &'static str,
    current_label: &'static str,
    detected_clone: Option<(String, String)>,
    clone_prefix_label: &'static str,
}

impl ProjectList {
    pub(super) fn new(roots: Vec<PathBuf>, current: PathBuf) -> Self {
        Self {
            visible: roots.clone(),
            roots,
            current,
            empty_label: "No matching projects",
            current_label: "Current project",
            detected_clone: None,
            clone_prefix_label: "Clone from GitHub: ",
        }
    }

    fn filter(&mut self, query: &str) {
        self.detected_clone = crate::github::detect_github_clone_url(query);
        let query = query.trim().to_lowercase();
        self.visible = self
            .roots
            .iter()
            .filter(|path| path.to_string_lossy().to_lowercase().contains(&query))
            .cloned()
            .collect();
    }

    pub(super) fn selection_at(&self, index: IndexPath) -> Option<ProjectMenuSelection> {
        if index.section != 0 {
            return None;
        }
        if let Some((url, _)) = &self.detected_clone {
            if index.row == 0 {
                return Some(ProjectMenuSelection::CloneGitHub(url.clone()));
            }
            return self
                .visible
                .get(index.row - 1)
                .cloned()
                .map(ProjectMenuSelection::LocalPath);
        }
        self.visible
            .get(index.row)
            .cloned()
            .map(ProjectMenuSelection::LocalPath)
    }

    pub(super) fn path_at(&self, index: IndexPath) -> Option<&PathBuf> {
        if index.section != 0 {
            return None;
        }
        let row = if self.detected_clone.is_some() {
            index.row.checked_sub(1)?
        } else {
            index.row
        };
        self.visible.get(row)
    }
}

impl ListDelegate for ProjectList {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.visible.len() + usize::from(self.detected_clone.is_some())
    }

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.filter(query);
        cx.notify();
        Task::ready(())
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }

    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        if index.section == 0 && index.row == 0 {
            if let Some((url, slug)) = &self.detected_clone {
                let row_label = format!("{}{}", self.clone_prefix_label, slug);
                let tooltip_url = url.clone();
                return Some(
                    ListItem::new("project-detected-clone")
                        .h(menu_row_height(cx.theme().font_size))
                        .px(px(8.))
                        .py(px(6.))
                        .gap(px(8.))
                        .rounded(px(6.))
                        .line_height(relative(1.5))
                        .accessibility_label(row_label.clone())
                        .child(
                            h_flex()
                                .min_w_0()
                                .flex_1()
                                .gap(px(8.))
                                .child(
                                    Icon::new(Glyph::GitBranch)
                                        .size(px(16.))
                                        .flex_shrink_0()
                                        .text_color(cx.theme().primary),
                                )
                                .child(div().min_w_0().text_ellipsis().child(row_label)),
                        )
                        .tooltip(move |window, cx| {
                            Tooltip::new(tooltip_url.clone()).build(window, cx)
                        })
                        .text_size(cx.theme().font_size),
                );
            }
        }
        let path = self.path_at(index)?;
        let current = path == &self.current;
        Some(
            ListItem::new(("project", index.row))
                .h(menu_row_height(cx.theme().font_size))
                .px(px(8.))
                .py(px(6.))
                .gap(px(8.))
                .rounded(px(6.))
                .line_height(relative(1.5))
                .accessibility_label(if current {
                    format!("{} ({})", path.display(), self.current_label)
                } else {
                    path.display().to_string()
                })
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .gap(px(8.))
                        .child(
                            Icon::new(Glyph::Folder)
                                .size(px(16.))
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(div().min_w_0().text_ellipsis().child(project_name(path))),
                )
                .suffix(move |_, cx| {
                    div()
                        .size(px(16.))
                        .flex_shrink_0()
                        .when(current, |indicator| {
                            indicator.child(
                                Icon::new(Glyph::Check)
                                    .size(px(16.))
                                    .text_color(cx.theme().muted_foreground),
                            )
                        })
                })
                .tooltip({
                    let label = path.display().to_string();
                    move |window, cx| Tooltip::new(label.clone()).build(window, cx)
                })
                .text_size(cx.theme().font_size),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(8.))
            .min_w_0()
            .child(self.empty_label)
    }
}

impl PiDesktopApp {
    fn project_intent(&self) -> ProjectIntent {
        ProjectIntent {
            session_id: self.session.id.clone(),
            navigation_generation: self.project_nav.project_navigation_generation,
            run_generation: self.run_generation,
        }
    }

    pub(super) fn project_menu(&self, trigger: Button, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let list = self.project_nav.project_menu.clone();
        let standalone_owner = weak.clone();
        let footer_owner = weak.clone();
        let clone_owner = weak.clone();
        let import_owner = weak.clone();
        let standalone_label = self.tr("无项目独立会话", "Standalone Chat (No Project)");
        let footer_label = self.tr("打开文件夹...", "Open Folder...");
        let clone_label = self.tr("从 GitHub 克隆...", "Clone from GitHub...");
        let import_label = self.tr("从 Codex 导入...", "Import from Codex...");
        let clone_prefix_label = self.tr("从 GitHub 克隆：", "Clone from GitHub: ");
        let placeholder = self.tr("搜索项目...", "Search projects...");
        let error = self.project_nav.project_error.clone();
        let busy = self.project_nav.project_selecting || self.any_session_executing();
        let import_disabled = busy || self.codex_import.codex_import_running;
        let clone_busy = self.ws_ops.clone_repo_busy;
        let empty_label = self.tr("未找到项目", "No matching projects");
        let current_label = self.tr("当前项目", "Current project");
        let font_size = self.ui_text(14.);
        self.project_nav.project_menu.update(cx, |list, _| {
            list.delegate_mut().empty_label = empty_label;
            list.delegate_mut().current_label = current_label;
            list.delegate_mut().clone_prefix_label = clone_prefix_label;
        });
        Popover::new("composer-project-menu")
            .p_0()
            .w(px(288.))
            .anchor(Anchor::BottomLeft)
            .offset(px(4.))
            .open(self.project_nav.project_menu_open)
            .track_focus(&self.project_nav.project_menu.focus_handle(cx))
            .on_open_change(move |open, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.project_nav.project_menu_open = *open;
                    if *open {
                        this.project_nav.project_menu.update(cx, |list, cx| {
                            list.set_query("", window, cx);
                            list.focus(window, cx);
                        });
                    }
                    cx.notify();
                });
            })
            .trigger(
                trigger
                    .track_focus(&self.project_nav.project_trigger_focus)
                    .disabled(busy),
            )
            .content(move |_, _, cx| {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .when(!error.is_empty(), |panel| {
                        panel.child(
                            div()
                                .px(px(8.))
                                .py(px(4.))
                                .text_color(cx.theme().danger)
                                .child(error.clone()),
                        )
                    })
                    .child(
                        List::new(&list)
                            .search_placeholder(placeholder)
                            .max_h(px(240.))
                            .p(px(4.)),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .p(px(4.))
                            .child(
                                Button::new("project-standalone-chat")
                                    .ghost()
                                    .h((font_size * 1.625 + px(8.)).max(px(28.)))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .w_full()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.))
                                            .text_size(font_size)
                                            .line_height(relative(1.625))
                                            .child(Icon::new(Glyph::MessageSquare).size(px(16.)))
                                            .child(standalone_label),
                                    )
                                    .accessibility_label(standalone_label)
                                    .disabled(busy)
                                    .on_click({
                                        let owner = standalone_owner.clone();
                                        move |_, _, cx| {
                                            let _ = owner.update(cx, |this, cx| {
                                                this.project_nav.project_menu_open = false;
                                                this.start_standalone_conversation(cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("project-open-folder")
                                    .ghost()
                                    .h((font_size * 1.625 + px(8.)).max(px(28.)))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .w_full()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.))
                                            .text_size(font_size)
                                            .line_height(relative(1.625))
                                            .child(Icon::new(Glyph::FolderPlus).size(px(16.)))
                                            .child(footer_label),
                                    )
                                    .accessibility_label(footer_label)
                                    .disabled(busy)
                                    .on_click({
                                        let owner = footer_owner.clone();
                                        move |_, window, cx| {
                                            let _ = owner.update(cx, |this, cx| {
                                                this.select_project(None, window, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("project-clone-github")
                                    .ghost()
                                    .h((font_size * 1.625 + px(8.)).max(px(28.)))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .w_full()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.))
                                            .text_size(font_size)
                                            .line_height(relative(1.625))
                                            .child(Icon::new(Glyph::GitBranch).size(px(16.)))
                                            .child(clone_label),
                                    )
                                    .accessibility_label(clone_label)
                                    .disabled(clone_busy)
                                    .on_click({
                                        let owner = clone_owner.clone();
                                        move |_, window, cx| {
                                            let _ = owner.update(cx, |this, cx| {
                                                this.project_nav.project_menu_open = false;
                                                this.open_clone_repo_modal(None, window, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("project-import-codex")
                                    .ghost()
                                    .h((font_size * 1.625 + px(8.)).max(px(28.)))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .w_full()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap(px(8.))
                                            .text_size(font_size)
                                            .line_height(relative(1.625))
                                            .child(Icon::new(Glyph::Download).size(px(16.)))
                                            .child(import_label),
                                    )
                                    .accessibility_label(import_label)
                                    .disabled(import_disabled)
                                    .on_click({
                                        let owner = import_owner.clone();
                                        move |_, window, cx| {
                                            let _ = owner.update(cx, |this, cx| {
                                                this.open_codex_import_wizard(window, cx);
                                            });
                                        }
                                    }),
                            ),
                    )
            })
    }

    fn project_failure(&mut self, message: String, cx: &mut Context<Self>) {
        self.project_nav.project_error = message;
        self.project_nav.project_menu_open = true;
        cx.notify();
    }

    pub(crate) fn select_project(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project_nav.project_selecting {
            return;
        }
        if !can_leave(
            false,
            self.agentconfig.agentconfig_fetching,
            self.codex_import.codex_import_running,
            self.agentconfig.agentconfig_pending_raw.is_some()
                || self.agentconfig.agentconfig_pending_preview.is_some(),
            self.persistence.storage_read_failed,
        ) {
            self.project_failure(
                self.tr(
                    "当前导入或历史读取尚未完成，无法切换项目。",
                    "Finish the active import or history recovery before switching projects.",
                )
                .into(),
                cx,
            );
            return;
        }
        self.project_nav.project_error.clear();
        self.project_nav.project_menu_open = false;
        self.project_nav.project_selecting = true;
        let intent = self.project_intent();
        let roots = self
            .project_nav
            .project_menu
            .read(cx)
            .delegate()
            .roots
            .clone();
        let picker = path.is_none().then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(self.tr("打开项目文件夹", "Open project folder").into()),
            })
        });
        self.project_nav.project_selection = Some(cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Option<PathBuf>> = async {
                let path = match picker {
                    Some(receiver) => receiver.await??.and_then(|paths| paths.into_iter().next()),
                    None => path,
                };
                let Some(path) = path else { return Ok(None) };
                cx.background_executor()
                    .spawn(async move { resolve_project(&path, &roots).map(Some) })
                    .await
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.project_nav.project_selecting = false;
                if !selection_is_current(&intent, &this.project_intent(), false) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Some(path)) => {
                        cx.emit(ProjectEvent::Switch(ProjectRequest { path, intent }))
                    }
                    Ok(None) => this.project_nav.project_trigger_focus.focus(window, cx),
                    Err(_) => this.project_failure(
                        this.tr(
                            "无法打开文件夹，请检查路径和访问权限。",
                            "Could not open folder. Check its path and permissions.",
                        )
                        .into(),
                        cx,
                    ),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save_before_project_switch(&mut self, cx: &mut Context<Self>) -> bool {
        if !can_leave(
            false,
            self.agentconfig.agentconfig_fetching,
            self.codex_import.codex_import_running,
            self.agentconfig.agentconfig_pending_raw.is_some()
                || self.agentconfig.agentconfig_pending_preview.is_some(),
            self.persistence.storage_read_failed,
        ) {
            self.project_failure(
                self.tr(
                    "当前项目尚未就绪，无法切换。",
                    "Current project is not ready to switch.",
                )
                .into(),
                cx,
            );
            return false;
        }
        self.draft_state.drafts.insert(
            self.session.id.clone(),
            self.input_state.read(cx).value().to_string(),
        );
        self.persist_active_session_sync();
        if !can_switch_cached_project(
            self.persistence.storage_read_failed,
            &self.persistence.storage_error,
        ) {
            self.project_failure(self.persistence.storage_error.clone(), cx);
            return false;
        }
        true
    }
}

const MAX_CACHED_WORKSPACES: usize = 4;

fn select_workspace_eviction_candidates(
    lru: &std::collections::VecDeque<PathBuf>,
    active: &Path,
    is_busy: impl Fn(&Path) -> bool,
    max_cached: usize,
) -> Vec<PathBuf> {
    let total = lru.len();
    if total <= max_cached {
        return Vec::new();
    }
    let mut excess = total - max_cached;
    let mut evict = Vec::new();
    for path in lru {
        if excess == 0 {
            break;
        }
        if path == active || is_busy(path) {
            continue;
        }
        evict.push(path.clone());
        excess -= 1;
    }
    evict
}

/// The window and deep-link receiver outlive cached workspace entities so background runs stay alive across project switches.
pub(super) struct DesktopShell {
    current: Entity<PiDesktopApp>,
    workspaces: HashMap<PathBuf, Entity<PiDesktopApp>>,
    workspace_lru: std::collections::VecDeque<PathBuf>,
    subscriptions: HashMap<PathBuf, Subscription>,
    _shell_subscriptions: Vec<Subscription>,
    roots: Vec<PathBuf>,
    registry_store: desktop_state::ProjectRegistryStore,
    registry: desktop_state::ProjectRegistry,
    runtime_keys: HashMap<PathBuf, String>,
    project_tree_cache:
        HashMap<PathBuf, (bool, Option<std::time::SystemTime>, Vec<ProjectThreadItem>)>,
    tree_refresh_in_flight: bool,
}

fn filter_visible_roots(registry: &desktop_state::ProjectRegistry, current: &Path) -> Vec<PathBuf> {
    let mut filtered: Vec<PathBuf> = registry
        .roots()
        .into_iter()
        .filter(|path| !is_standalone_workspace(path))
        .filter(|path| path == current || path.is_dir() || registry.is_offline_allowed(path))
        .collect();
    if !is_standalone_workspace(current) && !filtered.iter().any(|path| path == current) {
        filtered.insert(0, current.to_path_buf());
    }
    filtered
}

#[cfg(test)]
fn build_threads_from_sessions(sessions: Vec<(&Session, bool, bool)>) -> Vec<ProjectThreadItem> {
    let mut items: Vec<ProjectThreadItem> = sessions
        .into_iter()
        .filter(|(s, running, _)| *running || !s.messages.is_empty())
        .map(|(s, running, needs_approval)| {
            let (initiator, initiator_label) = cnx_protocol::effective_session_initiator(
                s.initiator,
                s.initiator_label.as_deref(),
                s.source,
                &s.title,
            );
            ProjectThreadItem {
                id: s.id.clone(),
                title: s.title.clone(),
                created_at: s.created_at,
                updated_at: s.updated_at,
                pinned: s.pinned,
                archived: s.archived,
                running,
                needs_approval,
                has_worktree: s.worktree_branch.is_some(),
                has_changes: false,
                has_errors: false,
                has_goal: false,
                unread: false,
                tags: s.tags.clone(),
                initiator,
                initiator_label,
                is_draft_only: false,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    items
}

fn build_threads_from_summaries(
    summaries: Vec<desktop_state::SessionSummary>,
) -> Vec<ProjectThreadItem> {
    let mut items: Vec<ProjectThreadItem> = summaries
        .into_iter()
        .filter(|s| s.message_count > 0 || s.has_draft)
        .map(|s| {
            let is_draft_only = s.message_count == 0 && s.has_draft;
            let (initiator, initiator_label) = s.effective_initiator();
            ProjectThreadItem {
                id: s.id,
                title: s.title,
                created_at: s.created_at,
                updated_at: s.updated_at,
                pinned: s.pinned,
                archived: s.archived,
                running: false,
                needs_approval: false,
                has_worktree: s.has_worktree,
                has_changes: s.has_changes,
                has_errors: s.has_errors,
                has_goal: false,
                unread: false,
                tags: Vec::new(),
                initiator,
                initiator_label,
                is_draft_only,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    items
}

impl DesktopShell {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = cx.new(|cx| PiDesktopApp::new(window, cx));
        let current_dir = current.read(cx).workspace_dir.clone();
        let registry_store = desktop_state::ProjectRegistryStore::default_store();
        let mut registry = registry_store.load().unwrap_or_default();
        let stored_current = if is_standalone_workspace(&current_dir) {
            current_dir.clone()
        } else {
            let upserted = registry.upsert(current_dir.clone(), None, None, desktop_state::now());
            let _ = registry_store.save(&registry);
            upserted
        };
        let roots = filter_visible_roots(&registry, &stored_current);
        let mut workspace_lru = std::collections::VecDeque::new();
        workspace_lru.push_back(current_dir.clone());
        let mut workspaces = HashMap::new();
        workspaces.insert(current_dir.clone(), current.clone());
        let mut subscriptions = HashMap::new();
        subscriptions.insert(
            current_dir.clone(),
            cx.subscribe_in(&current, window, Self::on_project_event),
        );
        let shell_subscriptions = vec![
            cx.on_app_quit(|this, cx| {
                this.flush_all_workspaces_sync(cx);
                crate::diagnostics::finalize_process_clean_shutdown();
                async {}
            }),
            cx.on_release(|this, cx| {
                this.flush_all_workspaces_sync(cx);
                crate::diagnostics::finalize_process_clean_shutdown();
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.on_shell_window_geometry_event(false, window, cx);
            }),
            cx.observe_window_visibility(window, |this, _visibility, window, cx| {
                this.on_shell_window_geometry_event(true, window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.on_shell_window_geometry_event(true, window, cx);
            }),
            cx.observe_window_display(window, |this, window, cx| {
                this.on_shell_window_geometry_event(true, window, cx);
            }),
        ];
        let mut shell = Self {
            current,
            workspaces,
            workspace_lru,
            subscriptions,
            _shell_subscriptions: shell_subscriptions,
            roots,
            registry_store,
            registry,
            runtime_keys: HashMap::new(),
            project_tree_cache: HashMap::new(),
            tree_refresh_in_flight: false,
        };
        shell.sync_current_project_metadata(cx);
        shell
    }

    pub(crate) fn on_shell_window_geometry_event(
        &mut self,
        arm_settle_probes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entities: Vec<Entity<PiDesktopApp>> = self.workspaces.values().cloned().collect();
        if !entities.iter().any(|e| e == &self.current) {
            entities.push(self.current.clone());
        }
        let current = self.current.clone();
        for entity in entities {
            let force = arm_settle_probes && entity == current;
            entity.update(cx, |app, cx| {
                app.on_host_window_geometry_changed(force, window, cx);
            });
        }
        cx.notify();
        if arm_settle_probes {
            cx.spawn_in(window, async move |this, cx| {
                for delay_ms in [45_u64, 180_u64] {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(delay_ms))
                        .await;
                    if this
                        .update_in(cx, |shell, window, cx| {
                            shell.on_shell_window_geometry_event(false, window, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn flush_all_workspaces_sync(&mut self, cx: &mut App) {
        let mut entities: Vec<Entity<PiDesktopApp>> = self.workspaces.values().cloned().collect();
        if !entities.iter().any(|e| e == &self.current) {
            entities.push(self.current.clone());
        }
        for entity in entities {
            entity.update(cx, |app, cx| {
                let val = app.input_state.read(cx).value().to_string();
                if val.trim().is_empty() {
                    app.draft_state.drafts.remove(&app.session.id);
                } else {
                    app.draft_state.drafts.insert(app.session.id.clone(), val);
                }
                app.persist_active_session_sync();
            });
        }
    }

    pub(crate) fn current_app(&self) -> Entity<PiDesktopApp> {
        self.current.clone()
    }

    fn collect_workspace_threads(&self, root: &Path, cx: &App) -> (bool, Vec<ProjectThreadItem>) {
        if let Some(entity) = self.workspaces.get(root) {
            let app = entity.read(cx);
            let mut items: Vec<ProjectThreadItem> = app
                .session_summaries
                .values()
                .filter(|s| s.id != app.session.id)
                .filter(|s| {
                    app.is_session_executing(&s.id)
                        || s.message_count > 0
                        || app.session_has_unsent_draft_payload(&s.id)
                })
                .map(|s| {
                    let state = app.task_states.get(&s.id);
                    let has_draft = app.session_has_unsent_draft_payload(&s.id);
                    let (initiator, initiator_label) = app.sidebar_effective_initiator(
                        &s.id,
                        s.initiator,
                        s.initiator_label.as_deref(),
                        s.source,
                        &s.title,
                    );
                    ProjectThreadItem {
                        id: s.id.clone(),
                        title: s.title.clone(),
                        created_at: s.created_at,
                        updated_at: s.updated_at,
                        pinned: s.pinned,
                        archived: s.archived,
                        running: app.is_session_executing(&s.id),
                        needs_approval: app.session_needs_approval(&s.id),
                        has_worktree: s.has_worktree,
                        has_changes: s.has_changes
                            || state.is_some_and(|st| !st.file_changes.is_empty()),
                        has_errors: s.has_errors || state.is_some_and(|st| st.error.is_some()),
                        has_goal: state.and_then(|st| st.goal.as_ref()).is_some(),
                        unread: app.unread_completed_sessions.contains(&s.id)
                            || app
                                .auto_state
                                .automation_inbox
                                .iter()
                                .any(|i| !i.archived && i.unread && i.session_id == s.id),
                        tags: app
                            .preferences
                            .session_tags
                            .get(&s.id)
                            .cloned()
                            .unwrap_or_default(),
                        initiator,
                        initiator_label,
                        is_draft_only: s.message_count == 0 && has_draft,
                    }
                })
                .collect();
            let active = &app.session;
            let active_running = app.is_session_executing(&active.id);
            let active_has_draft = app.session_has_unsent_draft_payload(&active.id);
            if active_running || !active.messages.is_empty() || active_has_draft {
                let state = app.task_states.get(&active.id);
                let (initiator, initiator_label) = app.sidebar_effective_initiator(
                    &active.id,
                    active.initiator,
                    active.initiator_label.as_deref(),
                    active.source,
                    &active.title,
                );
                items.push(ProjectThreadItem {
                    id: active.id.clone(),
                    title: active.title.clone(),
                    created_at: active.created_at,
                    updated_at: active.updated_at,
                    pinned: active.pinned,
                    archived: active.archived,
                    running: active_running,
                    needs_approval: app.session_needs_approval(&active.id),
                    has_worktree: active.worktree_branch.is_some(),
                    has_changes: state.is_some_and(|st| !st.file_changes.is_empty()),
                    has_errors: state.is_some_and(|st| st.error.is_some()),
                    has_goal: state.and_then(|st| st.goal.as_ref()).is_some(),
                    unread: app.unread_completed_sessions.contains(&active.id)
                        || app
                            .auto_state
                            .automation_inbox
                            .iter()
                            .any(|i| !i.archived && i.unread && i.session_id == active.id),
                    tags: app
                        .preferences
                        .session_tags
                        .get(&active.id)
                        .cloned()
                        .unwrap_or_default(),
                    initiator,
                    initiator_label,
                    is_draft_only: active.messages.is_empty() && active_has_draft,
                });
            }
            items.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            });
            (true, items)
        } else if let Some((exists, _, cached_threads)) = self.project_tree_cache.get(root) {
            (*exists, cached_threads.clone())
        } else {
            (true, Vec::new())
        }
    }

    fn collect_standalone_threads(&self, cx: &App) -> Vec<ProjectThreadItem> {
        let raw = standalone_workspace_dir();
        let canon = raw.canonicalize().unwrap_or_else(|_| raw.clone());
        let (_, threads) = if self.workspaces.contains_key(&canon)
            || self.project_tree_cache.contains_key(&canon)
        {
            self.collect_workspace_threads(&canon, cx)
        } else {
            self.collect_workspace_threads(&raw, cx)
        };
        threads
    }

    fn build_project_tree_groups(&self, cx: &App) -> Vec<ProjectTreeGroup> {
        let active_dir = self.current.read(cx).workspace_dir.clone();
        let mut groups = Vec::with_capacity(self.roots.len());
        for root in &self.roots {
            if is_standalone_workspace(root) {
                continue;
            }
            let name = self
                .registry
                .display_name(root)
                .map(str::to_string)
                .unwrap_or_else(|| project_name(root));
            let is_active = *root == active_dir;
            let (exists_on_disk, threads) = self.collect_workspace_threads(root, cx);
            groups.push(ProjectTreeGroup {
                root: root.clone(),
                name,
                is_active,
                exists_on_disk,
                threads,
            });
        }
        groups
    }

    fn apply_project_tree_groups(
        &self,
        tree: Vec<ProjectTreeGroup>,
        standalone_threads: Vec<ProjectThreadItem>,
        cx: &mut Context<Self>,
    ) {
        let roots = self.roots.clone();
        self.current.update(cx, |app, cx| {
            let current_dir = app.workspace_dir.clone();
            app.project_nav.project_tree_groups = tree;
            app.project_nav.standalone_threads = standalone_threads;
            app.project_nav.project_menu.update(cx, |list, cx| {
                *list.delegate_mut() = ProjectList::new(roots, current_dir);
                cx.notify();
            });
            cx.notify();
        });
    }

    fn schedule_background_tree_refresh(&mut self, cx: &mut Context<Self>) {
        if self.tree_refresh_in_flight {
            return;
        }
        type CachedTreeMeta = (bool, Option<std::time::SystemTime>);
        let mut candidate_roots = self.roots.clone();
        let standalone_raw = standalone_workspace_dir();
        if standalone_raw.is_dir() {
            let standalone_canon = standalone_raw.canonicalize().unwrap_or(standalone_raw);
            if !candidate_roots.contains(&standalone_canon) {
                candidate_roots.push(standalone_canon);
            }
        }
        let pending: Vec<(PathBuf, Option<CachedTreeMeta>)> = candidate_roots
            .iter()
            .filter(|root| !self.workspaces.contains_key(*root))
            .map(|root| {
                let prev = self
                    .project_tree_cache
                    .get(root)
                    .map(|(exists, mtime, _)| (*exists, *mtime));
                (root.clone(), prev)
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        self.tree_refresh_in_flight = true;
        cx.spawn(async move |this, cx| {
            let updates = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::new();
                    for (root, prev) in pending {
                        let exists = root.is_dir();
                        let store = desktop_state::Store::for_workspace(&root);
                        let mtime = std::fs::metadata(store.path())
                            .and_then(|m| m.modified())
                            .ok();
                        let needs_reload = match prev {
                            None => true,
                            Some((prev_exists, prev_mtime)) => {
                                prev_exists != exists || prev_mtime != mtime
                            }
                        };
                        if needs_reload {
                            let threads = store
                                .load_session_summaries()
                                .map(build_threads_from_summaries)
                                .unwrap_or_default();
                            out.push((root, exists, mtime, threads));
                        }
                    }
                    out
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tree_refresh_in_flight = false;
                if updates.is_empty() {
                    return;
                }
                for (root, exists, mtime, threads) in updates {
                    this.project_tree_cache
                        .insert(root, (exists, mtime, threads));
                }
                let tree = this.build_project_tree_groups(cx);
                let standalone = this.collect_standalone_threads(cx);
                this.apply_project_tree_groups(tree, standalone, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_current_project_metadata(&mut self, cx: &mut Context<Self>) {
        let tree = self.build_project_tree_groups(cx);
        let standalone = self.collect_standalone_threads(cx);
        self.apply_project_tree_groups(tree, standalone, cx);
        self.schedule_background_tree_refresh(cx);
    }

    fn on_project_event(
        &mut self,
        source: &Entity<PiDesktopApp>,
        event: &ProjectEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ProjectEvent::Switch(request) => self.switch_project(source, request, window, cx),
            ProjectEvent::SyncRoots(entries) => self.sync_roots(source, entries, cx),
            ProjectEvent::OpenProjectThread {
                root,
                session_id,
                start_new,
                start_worktree,
            } => self.open_project_thread(
                root.clone(),
                session_id.clone(),
                *start_new,
                *start_worktree,
                window,
                cx,
            ),
            ProjectEvent::MoveSessionToProject {
                session_id,
                target_root,
            } => {
                self.move_session_to_project(session_id.clone(), target_root.clone(), window, cx);
            }
            ProjectEvent::RefreshTree => {
                self.sync_current_project_metadata(cx);
                cx.notify();
            }
        }
    }

    fn sync_roots(
        &mut self,
        source: &Entity<PiDesktopApp>,
        entries: &[(PathBuf, Option<String>, Option<String>, bool)],
        cx: &mut Context<Self>,
    ) {
        if source != &self.current {
            return;
        }
        let now = desktop_state::now();
        for (path, name, codex_project_id, allow_offline) in entries {
            if path.is_dir() || *allow_offline {
                self.registry.upsert_with_offline(
                    path.clone(),
                    name.clone(),
                    codex_project_id.clone(),
                    now,
                    *allow_offline,
                );
            }
        }
        let _ = self.registry_store.save(&self.registry);
        let current_dir = self.current.read(cx).workspace_dir.clone();
        self.roots = filter_visible_roots(&self.registry, &current_dir);
        self.sync_current_project_metadata(cx);
        cx.notify();
    }

    fn activate_workspace_root(
        &mut self,
        target_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<PiDesktopApp>> {
        if !self
            .current
            .update(cx, |app, cx| app.save_before_project_switch(cx))
        {
            return None;
        }
        let current_dir = self.current.read(cx).workspace_dir.clone();
        self.workspaces
            .insert(current_dir.clone(), self.current.clone());
        let source_key = self.current.read(cx).api_key.clone();
        self.runtime_keys.insert(current_dir, source_key);

        let next = if let Some(cached) = self.workspaces.get(&target_path).cloned() {
            cached.update(cx, |app, cx| app.refresh_cached_docs_async(cx));
            cached
        } else {
            let runtime_key = self.runtime_keys.get(&target_path).cloned();
            let created = cx.new(|cx| {
                PiDesktopApp::for_workspace(target_path.clone(), true, runtime_key, window, cx)
            });
            if created.read(cx).persistence.storage_read_failed {
                let error = created.read(cx).persistence.storage_error.clone();
                self.current.update(cx, |app, cx| {
                    app.project_failure(error, cx);
                    app.project_nav.project_trigger_focus.focus(window, cx);
                });
                return None;
            }
            created.update(cx, |app, _| app.persist_active_session_sync());
            self.subscriptions.insert(
                target_path.clone(),
                cx.subscribe_in(&created, window, Self::on_project_event),
            );
            self.workspaces.insert(target_path.clone(), created.clone());
            created
        };

        if !is_standalone_workspace(&target_path) {
            self.registry
                .upsert(target_path.clone(), None, None, desktop_state::now());
            let _ = self.registry_store.save(&self.registry);
        }
        self.roots = filter_visible_roots(&self.registry, &target_path);
        self.workspace_lru.retain(|p| p != &target_path);
        self.workspace_lru.push_back(target_path.clone());
        let evict_paths = select_workspace_eviction_candidates(
            &self.workspace_lru,
            &target_path,
            |path| {
                self.workspaces.get(path).is_some_and(|entity| {
                    let app = entity.read(cx);
                    app.is_executing || !app.active_runs.is_empty()
                })
            },
            MAX_CACHED_WORKSPACES,
        );
        for evict in evict_paths {
            self.workspaces.remove(&evict);
            self.subscriptions.remove(&evict);
            self.workspace_lru.retain(|p| p != &evict);
        }
        self.current = next.clone();
        {
            let active = self.current.read(cx);
            cnx_app::crash_sentinel::update_active_context_in_root(
                &desktop_state::state_root(),
                Some(&active.workspace_dir),
                Some(&active.session.id),
                Some(&active.session.title),
                active.any_session_executing(),
                desktop_state::now(),
            );
            tracing::info!(
                workspace = %active.workspace_dir.display(),
                session_id = %active.session.id,
                "Activated workspace root"
            );
        }
        self.sync_current_project_metadata(cx);
        Some(next)
    }

    fn switch_project(
        &mut self,
        source: &Entity<PiDesktopApp>,
        request: &ProjectRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source != &self.current
            || !selection_is_current(
                &request.intent,
                &self.current.read(cx).project_intent(),
                false,
            )
        {
            return;
        }
        // Keep the existing store key for an alias of the current project.
        if self.current.read(cx).workspace_dir == request.path {
            self.current
                .update(cx, |app, cx| app.new_conversation(window, cx));
            self.sync_current_project_metadata(cx);
            return;
        }
        if let Some(next) = self.activate_workspace_root(request.path.clone(), window, cx) {
            next.update(cx, |app, cx| app.focus_composer(window, cx));
            cx.notify();
        }
    }

    fn open_project_thread(
        &mut self,
        root: PathBuf,
        session_id: Option<String>,
        start_new: bool,
        start_worktree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same_root = self.current.read(cx).workspace_dir == root;
        let target_entity = if same_root {
            Some(self.current.clone())
        } else {
            self.activate_workspace_root(root, window, cx)
        };
        let Some(entity) = target_entity else {
            return;
        };
        entity.update(cx, |app, cx| {
            if start_worktree {
                app.new_worktree_conversation(window, cx);
            } else if start_new {
                app.new_conversation(window, cx);
            } else if let Some(sid) = session_id {
                app.activate_conversation(&sid, window, cx);
            }
            app.focus_composer(window, cx);
        });
        self.sync_current_project_metadata(cx);
        cx.notify();
    }

    fn move_session_to_project(
        &mut self,
        session_id: String,
        target_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current.read(cx).workspace_dir == target_root {
            return;
        }
        let taken = self.current.update(cx, |app, cx| {
            app.take_session_for_project_move(&session_id, &target_root, window, cx)
        });
        let Some(moved_session) = taken else {
            return;
        };
        let Some(target_entity) = self.activate_workspace_root(target_root, window, cx) else {
            return;
        };
        target_entity.update(cx, |app, cx| {
            app.adopt_moved_session(moved_session, window, cx);
        });
        self.sync_current_project_metadata(cx);
        cx.notify();
    }

    pub(super) fn receive_agentconfig_url(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.current
            .update(cx, |app, cx| app.receive_agentconfig_url(url, window, cx));
    }

    pub(super) fn handle_cli_launch(
        &mut self,
        payload: crate::single_instance::CliLaunchPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ws) = payload.workspace {
            if self.current.read(cx).workspace_dir != ws {
                let _ = self.activate_workspace_root(ws, window, cx);
            }
        }
        if let Some(url) = payload.url {
            self.receive_agentconfig_url(&url, window, cx);
        }
        if let Some(ide_ctx) = payload.ide_context {
            let _ = cnx_runtime::write_ide_context_snapshot(
                &cnx_runtime::default_ide_context_path(),
                &ide_ctx,
            );
            self.current.update(cx, |app, cx| {
                app.codex_eco.ide_context = Some(ide_ctx);
                app.codex_eco.ide_context_attached = true;
                cx.notify();
            });
        }
        crate::window_geometry::restore_and_activate_native_window(window);
        self.on_shell_window_geometry_event(true, window, cx);
        cx.activate(true);
        if let Some(tid) = payload
            .thread_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            self.current.update(cx, |app, cx| {
                if app.conversations.iter().any(|c| c.id == tid) {
                    app.activate_conversation(tid, window, cx);
                }
            });
        }
        if let Some(section) = payload
            .settings_section
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let target_section = crate::settings::section_from_key(Some(section));
            self.current.update(cx, |app, cx| {
                app.settings_ui.show_settings = true;
                app.settings_ui.settings_section = target_section;
                cx.notify();
            });
        }
        if let Some(file_path) = payload.file_path.filter(|p| !p.trim().is_empty()) {
            let file_line = payload.file_line;
            let attach = payload.attach_to_session;
            self.current.update(cx, |app, cx| {
                if attach {
                    let _ = app.attach_external_file_to_active_session(&file_path, cx);
                } else {
                    app.open_file_preview_with_line(file_path, file_line, cx);
                }
            });
        }
        if let Some(pr_num) = payload.pr_number {
            self.current.update(cx, |app, cx| {
                app.overlay_ui.right_panel_tab = RightPanelTab::GitHub;
                app.review_ui.review_visible = true;
                app.status_message = format!("Opening PR #{pr_num}...");
                app.refresh_github_panel(cx);
                app.load_pr_diff_into_review(pr_num, cx);
            });
        }
        if let Some(prompt) = payload.prompt.filter(|p| !p.trim().is_empty()) {
            self.current.update(cx, |app, cx| {
                app.new_conversation(window, cx);
                app.session.initiator = cnx_protocol::SessionInitiator::AgentDelegated;
                app.session.initiator_label = Some("CLI".into());
                app.session_summaries.insert(
                    app.session.id.clone(),
                    desktop_state::SessionSummary::from_session(&app.session),
                );
                app.submit_prompt(prompt, cx);
            });
        }
        cx.notify();
    }
}

impl Render for DesktopShell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.current.clone()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::resolve_project;
    use super::{
        can_leave, menu_row_height, project_name, project_session, selection_is_current,
        validate_directory, ProjectIntent, ProjectList,
    };
    use cnx_runtime::Session;
    use gpui_kit::component::IndexPath;
    use gpui_kit::px;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    #[test]
    fn project_search_matches_name_path_and_case_without_changing_identity() {
        let a = PathBuf::from("/projects/Alpha");
        let b = PathBuf::from("/clients/Beta");
        let mut list = ProjectList::new(vec![a.clone(), b.clone()], a.clone());
        for query in ["alpha", " PROJECTS ", "/projects/Al"] {
            list.filter(query);
            assert_eq!(list.visible, vec![a.clone()]);
        }
        list.filter("CLIENTS");
        assert_eq!(list.path_at(IndexPath::new(0)), Some(&b));
        assert_eq!(list.current, a);
        assert!(list.path_at(IndexPath::new(1)).is_none());
        list.filter("missing");
        assert!(list.visible.is_empty());
        list.filter("");
        assert_eq!(list.visible.len(), 2);
    }

    #[test]
    fn selection_results_do_not_follow_task_changes_or_running_work() {
        let request = ProjectIntent {
            session_id: "draft-a".into(),
            navigation_generation: 0,
            run_generation: 0,
        };
        assert!(selection_is_current(&request, &request, false));
        assert!(!selection_is_current(&request, &request, true));
        for current in [
            ProjectIntent {
                session_id: "draft-b".into(),
                ..request.clone()
            },
            ProjectIntent {
                navigation_generation: 2,
                ..request.clone()
            },
            ProjectIntent {
                run_generation: 1,
                ..request.clone()
            },
        ] {
            assert!(!selection_is_current(&request, &current, false));
        }
        for (executing, importing, codex_importing, pending_preview, read_failed) in [
            (true, false, false, false, false),
            (false, true, false, false, false),
            (false, false, true, false, false),
            (false, false, false, true, false),
            (false, false, false, false, true),
        ] {
            assert!(!can_leave(
                executing,
                importing,
                codex_importing,
                pending_preview,
                read_failed
            ));
        }
        assert!(can_leave(false, false, false, false, false));
    }

    #[test]
    fn project_paths_reject_files_missing_and_relative_roots() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("file");
        std::fs::write(&file, b"fixture").unwrap();
        assert!(validate_directory(&file).is_err());
        assert!(validate_directory(&temp.path().join("missing")).is_err());
        assert!(validate_directory(Path::new(".")).is_err());
        assert_eq!(
            validate_directory(temp.path()).unwrap(),
            temp.path().canonicalize().unwrap()
        );
        assert_eq!(project_name(Path::new("/projects/Alpha")), "Alpha");
        assert_eq!(project_name(Path::new("/")), "/");
    }

    #[cfg(unix)]
    #[test]
    fn known_project_aliases_preserve_the_original_history_key() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let alias = temp.path().join("alias");
        std::fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        assert_eq!(
            resolve_project(&root, std::slice::from_ref(&alias)).unwrap(),
            alias
        );
        assert_eq!(
            resolve_project(&alias, std::slice::from_ref(&root)).unwrap(),
            root
        );
        assert_eq!(
            resolve_project(&alias, &[]).unwrap(),
            root.canonicalize().unwrap()
        );
    }

    #[test]
    fn project_selection_starts_a_new_task_without_replacing_target_history() {
        let previous = Session::new("target-task", "Existing target conversation");
        let mut history = HashMap::new();
        history.insert(previous.id.clone(), previous.clone());
        let resumed = project_session(&history, &previous.id, false, "New task");
        assert_eq!(resumed.id, previous.id);
        let fresh = project_session(&history, &previous.id, true, "New task");
        assert_ne!(fresh.id, previous.id);
        assert_eq!(fresh.title, "New task");
        assert!(fresh.messages.is_empty());
        assert_eq!(history.len(), 1);
        assert_eq!(history[&previous.id].title, previous.title);
    }

    #[test]
    fn project_menu_rows_keep_large_interface_text_inside_the_frame() {
        for font_size in 12..=20 {
            let text = px(font_size as f32);
            assert_eq!(menu_row_height(text), (text * 1.5 + px(12.)).max(px(28.)));
        }
    }

    #[test]
    fn cached_project_switching_allows_background_execution_and_sorts_pinned_threads() {
        assert!(super::can_switch_cached_project(false, ""));
        assert!(!super::can_switch_cached_project(true, ""));
        assert!(super::can_switch_cached_project(false, "disk full"));

        let mut old_pinned = Session::new("pinned-old", "Pinned Thread");
        old_pinned.pinned = true;
        old_pinned.updated_at = 100;
        old_pinned.messages.push(cnx_runtime::Message::user("hi"));

        let mut newer = Session::new("normal-new", "New Thread");
        newer.updated_at = 500;
        newer.messages.push(cnx_runtime::Message::user("hello"));

        let empty_idle = Session::new("empty", "Empty");
        let items = super::build_threads_from_sessions(vec![
            (&newer, false, false),
            (&old_pinned, true, false),
            (&empty_idle, false, false),
        ]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "pinned-old");
        assert!(items[0].pinned);
        assert!(items[0].running);
        assert_eq!(items[1].id, "normal-new");
    }

    #[test]
    fn lru_workspace_eviction_skips_active_and_busy_workspaces() {
        let mut lru = std::collections::VecDeque::from([
            PathBuf::from("/ws/a"),
            PathBuf::from("/ws/b"),
            PathBuf::from("/ws/c"),
            PathBuf::from("/ws/d"),
            PathBuf::from("/ws/e"),
            PathBuf::from("/ws/f"),
        ]);
        let evict = super::select_workspace_eviction_candidates(
            &lru,
            Path::new("/ws/f"),
            |p| p == Path::new("/ws/a"),
            4,
        );
        // /ws/a is busy so skip it and pick /ws/b and /ws/c
        assert_eq!(evict, vec![PathBuf::from("/ws/b"), PathBuf::from("/ws/c")]);
        for p in &evict {
            lru.retain(|item| item != p);
        }
        assert_eq!(lru.len(), 4);
    }

    #[test]
    fn project_list_detects_pasted_github_url_without_matching_normal_queries() {
        let alpha = PathBuf::from("/tmp/alpha");
        let beta = PathBuf::from("/tmp/beta");
        let mut list = ProjectList::new(vec![alpha.clone(), beta], alpha.clone());

        list.filter("alpha");
        assert!(list.detected_clone.is_none());
        assert_eq!(
            list.selection_at(IndexPath::new(0)),
            Some(super::ProjectMenuSelection::LocalPath(alpha.clone()))
        );

        list.filter("openai/codex");
        assert!(list.detected_clone.is_none());

        list.filter("https://github.com/rust-lang/rust/tree/main");
        assert_eq!(
            list.detected_clone,
            Some((
                "https://github.com/rust-lang/rust.git".into(),
                "rust-lang/rust".into()
            ))
        );
        assert_eq!(
            list.selection_at(IndexPath::new(0)),
            Some(super::ProjectMenuSelection::CloneGitHub(
                "https://github.com/rust-lang/rust.git".into()
            ))
        );
        assert!(list.path_at(IndexPath::new(0)).is_none());

        list.filter("");
        assert!(list.detected_clone.is_none());
        assert_eq!(
            list.selection_at(IndexPath::new(0)),
            Some(super::ProjectMenuSelection::LocalPath(alpha))
        );
    }

    #[test]
    fn standalone_workspace_detection_excludes_managed_standalone_from_project_roots() {
        let managed = PathBuf::from("/Users/dev/.codex-native/standalone");
        let app_support =
            PathBuf::from("/Users/dev/Library/Application Support/codex-native/standalone");
        let normal_repo = PathBuf::from("/Users/dev/workspace/standalone");
        let regular_proj = PathBuf::from("/Users/dev/workspace/codex-native");

        assert!(super::is_standalone_workspace(&managed));
        assert!(super::is_standalone_workspace(&app_support));
        assert!(!super::is_standalone_workspace(&normal_repo));
        assert!(!super::is_standalone_workspace(&regular_proj));

        let mut reg = crate::desktop_state::ProjectRegistry::default();
        reg.upsert_with_offline(managed.clone(), None, None, 10, true);
        reg.upsert_with_offline(regular_proj.clone(), None, None, 20, true);
        let roots = super::filter_visible_roots(&reg, &managed);
        assert_eq!(roots, vec![regular_proj]);
    }

    #[test]
    fn windows_verbatim_paths_and_installer_launch_dirs_normalize_cleanly() {
        assert_eq!(
            super::normalize_workspace_path(PathBuf::from(r"\\?\C:\Users\dev\repo")),
            PathBuf::from(r"C:\Users\dev\repo")
        );
        assert_eq!(
            super::normalize_workspace_path(PathBuf::from(r"\\?\UNC\srv\share\repo")),
            PathBuf::from(r"\\srv\share\repo")
        );
        assert!(super::is_installed_app_or_system_launch_dir_with_exe(
            Path::new("/"),
            None
        ));
        assert!(super::is_installed_app_or_system_launch_dir_with_exe(
            Path::new(r"C:\Windows\System32"),
            None
        ));

        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path().join("app");
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::write(install_dir.join("unins000.exe"), b"stub").unwrap();
        assert!(super::is_installed_app_or_system_launch_dir_with_exe(
            &install_dir,
            Some(&install_dir)
        ));

        std::fs::create_dir_all(install_dir.join(".git")).unwrap();
        assert!(!super::is_installed_app_or_system_launch_dir_with_exe(
            &install_dir,
            Some(&install_dir)
        ));
    }
}
