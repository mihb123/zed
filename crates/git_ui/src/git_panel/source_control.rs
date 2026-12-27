use super::graph_model::{
    GraphCommit, GraphRefs, GraphRow, LaneColor, NodeId, RowKind, Swimlane, build_rows, merge_base,
    reachable_from_refs,
};
use super::*;
use crate::git_graph::file_diff_stat;
use crate::solo_diff_view::{CommitFileRevision, existing_project_path};
use editor::items::TabDecoration;
use git::repository::CommitFileStatus;
use git::status::{DiffTreeType, StatusCode, TreeDiffStatus};
use gpui::{
    AnyView, Bounds, DragMoveEvent, EntityId, FontWeight, Global, Hsla, PathBuilder, canvas, fill,
    img, point, rgb, size, svg,
};
use settings::GitPanelLayout;
use util::paths::natural_sort;

mod commit_hover_card;

use commit_hover_card::CommitHoverCard;

const FONT_FAMILY: &str = "Source Control Sans";
const FONT_SIZE: Pixels = px(13.);
const HEADER_FONT_SIZE: Pixels = px(12.);
const DESCRIPTION_FONT_SIZE: Pixels = px(11.7);
const EDITOR_TRAILING_SPACE: Pixels = px(20.);
const ROW_HEIGHT: Pixels = px(22.);
const LANE_WIDTH: f32 = 11.;
const LANE_CURVE_RADIUS: f32 = 5.;
const DEFAULT_GRAPH_HEIGHT: Pixels = px(258.);
const MIN_CHANGES_HEIGHT: Pixels = px(180.);
const MAX_INPUT_LINES: usize = 6;

pub(super) fn is_enabled(cx: &App) -> bool {
    GitPanelSettings::get_global(cx).layout == GitPanelLayout::SourceControl
}

struct IncomingChanges {
    repository: EntityId,
    letters: Rc<HashMap<RepoPath, char>>,
}

#[derive(Default)]
struct GlobalIncomingChanges(HashMap<EntityId, IncomingChanges>);

impl Global for GlobalIncomingChanges {}

pub(super) fn release_incoming_changes_with_panel(cx: &mut Context<GitPanel>) {
    let panel_id = cx.entity_id();
    cx.on_release(move |_, cx| {
        cx.default_global::<GlobalIncomingChanges>()
            .0
            .remove(&panel_id);
    })
    .detach();
}

pub(crate) fn tab_decoration(
    project: &Entity<Project>,
    project_path: &ProjectPath,
    cx: &App,
) -> Option<TabDecoration> {
    if !is_enabled(cx) {
        return None;
    }
    let (repository, repo_path) = project
        .read(cx)
        .git_store()
        .read(cx)
        .repository_and_path_for_project_path(project_path, cx)?;
    let status = repository
        .read(cx)
        .status_for_path(&repo_path)
        .map(|entry| entry.status);
    let incoming = cx
        .try_global::<GlobalIncomingChanges>()
        .and_then(|incoming| {
            incoming
                .0
                .values()
                .find(|changes| changes.repository == repository.entity_id())?
                .letters
                .get(&repo_path)
                .copied()
        });

    let palette = Palette::new(cx);
    let (suffix, color) = match status {
        Some(status) => {
            let (letter, color) = status_letter(status, None, palette);
            (status_label(letter, incoming), color)
        }
        None => {
            let incoming = incoming?;
            let color = match incoming {
                'A' => palette.added,
                'D' => palette.deleted,
                _ => palette.modified,
            };
            (format!("↓{incoming}"), color)
        }
    };
    Some(TabDecoration {
        suffix: suffix.into(),
        color: Color::Custom(color),
    })
}

fn status_label(letter: char, incoming: Option<char>) -> String {
    match incoming {
        Some(incoming) => format!("↓{incoming}, {letter}"),
        None => letter.to_string(),
    }
}

pub(super) fn commit_editor_mode() -> EditorMode {
    EditorMode::AutoHeight {
        min_lines: 1,
        max_lines: Some(MAX_INPUT_LINES),
    }
}

pub(super) fn compare_paths(left: &RepoPath, right: &RepoPath) -> std::cmp::Ordering {
    let mut left_components = left.as_unix_str().split('/').peekable();
    let mut right_components = right.as_unix_str().split('/').peekable();
    while let (Some(left_component), Some(right_component)) =
        (left_components.next(), right_components.next())
    {
        let left_is_file = left_components.peek().is_none();
        let right_is_file = right_components.peek().is_none();
        let ordering = match (left_is_file, right_is_file) {
            (true, true) => natural_sort(left_component, right_component),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            (false, false) => left_component
                .to_lowercase()
                .cmp(&right_component.to_lowercase()),
        };
        if ordering.is_ne() {
            return ordering;
        }
    }
    left.cmp(right)
}

#[derive(Clone, Copy)]
struct Palette {
    background: Hsla,
    text: Hsla,
    input_background: Hsla,
    input_border: Hsla,
    button: Hsla,
    button_hover: Hsla,
    button_text: Hsla,
    badge: Hsla,
    badge_text: Hsla,
    focus_border: Hsla,
    section_border: Hsla,
    row_hover: Hsla,
    row_selected: Hsla,
    row_selected_focused: Hsla,
    toolbar_hover: Hsla,
    modified: Hsla,
    added: Hsla,
    untracked: Hsla,
    deleted: Hsla,
    conflict: Hsla,
    local_ref: Hsla,
    remote_ref: Hsla,
}

impl Palette {
    fn new(cx: &App) -> Self {
        if cx.theme().appearance().is_light() {
            Self {
                background: rgb(0xF8F8F8).into(),
                text: rgb(0x3B3B3B).into(),
                input_background: rgb(0xFFFFFF).into(),
                input_border: rgb(0xCECECE).into(),
                button: rgb(0x005FB8).into(),
                button_hover: rgb(0x0258A8).into(),
                button_text: rgb(0xFFFFFF).into(),
                badge: rgb(0xCCCCCC).into(),
                badge_text: rgb(0x3B3B3B).into(),
                focus_border: rgb(0x005FB8).into(),
                section_border: rgb(0xE5E5E5).into(),
                row_hover: rgb(0xF2F2F2).into(),
                row_selected: rgb(0xE4E6F1).into(),
                row_selected_focused: rgb(0xE8E8E8).into(),
                toolbar_hover: gpui::rgba(0xB8B8B850).into(),
                modified: rgb(0x895503).into(),
                added: rgb(0x587C0C).into(),
                untracked: rgb(0x007100).into(),
                deleted: rgb(0xAD0707).into(),
                conflict: rgb(0xAD0707).into(),
                local_ref: rgb(0x1A85FF).into(),
                remote_ref: rgb(0x652D90).into(),
            }
        } else {
            Self {
                background: rgb(0x181818).into(),
                text: rgb(0xCCCCCC).into(),
                input_background: rgb(0x313131).into(),
                input_border: rgb(0x3C3C3C).into(),
                button: rgb(0x0078D4).into(),
                button_hover: rgb(0x026EC1).into(),
                button_text: rgb(0xFFFFFF).into(),
                badge: rgb(0x616161).into(),
                badge_text: rgb(0xF8F8F8).into(),
                focus_border: rgb(0x0078D4).into(),
                section_border: rgb(0x2B2B2B).into(),
                row_hover: rgb(0x2A2D2E).into(),
                row_selected: rgb(0x37373D).into(),
                row_selected_focused: rgb(0x04395E).into(),
                toolbar_hover: gpui::rgba(0x5A5D5E50).into(),
                modified: rgb(0xE2C08D).into(),
                added: rgb(0x81B88B).into(),
                untracked: rgb(0x73C991).into(),
                deleted: rgb(0xC74E39).into(),
                conflict: rgb(0xE4676B).into(),
                local_ref: rgb(0x59A4F9).into(),
                remote_ref: rgb(0xB180D7).into(),
            }
        }
    }

    fn lane(&self, color: LaneColor) -> Hsla {
        match color {
            LaneColor::Local => self.local_ref,
            LaneColor::Remote => self.remote_ref,
            LaneColor::Base => rgb(0xEA5C00).into(),
            LaneColor::Palette(0) => rgb(0xFFB000).into(),
            LaneColor::Palette(1) => rgb(0xDC267F).into(),
            LaneColor::Palette(2) => rgb(0x994F00).into(),
            LaneColor::Palette(3) => rgb(0x40B0A6).into(),
            LaneColor::Palette(_) => rgb(0xB66DFF).into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefKind {
    Head,
    LocalBranch,
    RemoteBranch,
    Tag,
}

impl RefKind {
    fn icon(self) -> &'static str {
        match self {
            RefKind::Head => "target",
            RefKind::LocalBranch => "git-branch",
            RefKind::RemoteBranch => "cloud",
            RefKind::Tag => "tag",
        }
    }
}

#[derive(Clone, Debug)]
struct RefBadge {
    name: SharedString,
    kind: RefKind,
    color: Option<LaneColor>,
}

#[derive(Clone, Debug)]
struct CommitRow {
    graph: GraphRow<Oid>,
    badges: Vec<RefBadge>,
    tag_names: Vec<SharedString>,
}

impl CommitRow {
    fn all_badges(&self) -> Vec<RefBadge> {
        let mut badges = self.badges.clone();
        for tag_name in &self.tag_names {
            let is_listed = badges
                .iter()
                .any(|badge| badge.kind == RefKind::Tag && badge.name == *tag_name);
            if !is_listed {
                badges.push(RefBadge {
                    name: tag_name.clone(),
                    kind: RefKind::Tag,
                    color: None,
                });
            }
        }
        badges
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GraphKey {
    repository_id: RepositoryId,
    commit_count: usize,
    newest_commit: Option<Oid>,
    is_loading: bool,
    head: Option<Oid>,
    branch_name: Option<SharedString>,
    upstream_name: Option<SharedString>,
    base_name: Option<SharedString>,
    show_all: bool,
}

struct GraphInput {
    commits: Vec<Arc<InitialGraphCommitData>>,
    head: Option<Oid>,
    branch_name: Option<SharedString>,
    upstream_name: Option<SharedString>,
    base_name: Option<SharedString>,
    remote_branch_names: HashSet<SharedString>,
    show_all: bool,
}

struct GraphOutput {
    rows: Vec<CommitRow>,
    has_incoming: bool,
    remote: Option<Oid>,
}

fn build_graph(input: GraphInput) -> GraphOutput {
    let find_ref = |name: &Option<SharedString>| {
        let name = name.as_ref()?;
        input.commits.iter().find_map(|commit| {
            commit
                .ref_names
                .iter()
                .any(|ref_name| {
                    ref_name.strip_prefix("HEAD -> ").unwrap_or(ref_name) == name.as_ref()
                })
                .then_some(commit.sha)
        })
    };
    let remote = find_ref(&input.upstream_name);
    let base = find_ref(&input.base_name)
        .filter(|_| input.base_name != input.upstream_name && input.base_name != input.branch_name);
    let refs = GraphRefs {
        head: input.head,
        remote,
        base,
    };

    let all_commits: Vec<GraphCommit<Oid>> = input
        .commits
        .iter()
        .map(|commit| GraphCommit {
            sha: commit.sha,
            parents: commit.parents.to_vec(),
        })
        .collect();
    let common_ancestor = input
        .head
        .zip(remote)
        .and_then(|(head, remote)| merge_base(&all_commits, head, remote));
    let visible_commits = if input.show_all || input.head.is_none() {
        all_commits
    } else {
        let reachable = reachable_from_refs(&all_commits, &refs);
        all_commits
            .into_iter()
            .filter(|commit| reachable.contains(&commit.sha))
            .collect()
    };

    let source_by_sha: HashMap<Oid, &Arc<InitialGraphCommitData>> = input
        .commits
        .iter()
        .map(|commit| (commit.sha, commit))
        .collect();

    let rows = build_rows(&visible_commits, &refs, common_ancestor)
        .into_iter()
        .map(|graph| {
            let source = match graph.id {
                NodeId::Commit(sha) => source_by_sha.get(&sha).copied(),
                NodeId::Incoming | NodeId::Outgoing => None,
            };
            let badges = source.map_or_else(Vec::new, |source| ref_badges(source, &input));
            let tag_names = source.map_or_else(Vec::new, |source| {
                source
                    .tag_names()
                    .into_iter()
                    .map(|name| SharedString::from(name.to_string()))
                    .collect()
            });
            CommitRow {
                graph,
                badges,
                tag_names,
            }
        })
        .collect();

    GraphOutput {
        rows,
        has_incoming: remote.is_some() && remote != input.head && common_ancestor != remote,
        remote,
    }
}

fn ref_badges(commit: &InitialGraphCommitData, input: &GraphInput) -> Vec<RefBadge> {
    let mut badges: Vec<(usize, RefBadge)> = commit
        .ref_names
        .iter()
        .filter(|name| !name.ends_with("/HEAD"))
        .filter_map(|name| {
            let (order, badge) = if let Some(tag) = name.strip_prefix("tag: ") {
                (
                    5,
                    RefBadge {
                        name: tag.to_string().into(),
                        kind: RefKind::Tag,
                        color: None,
                    },
                )
            } else {
                let is_head = name.starts_with("HEAD");
                let name: SharedString = name
                    .strip_prefix("HEAD -> ")
                    .unwrap_or(name)
                    .to_string()
                    .into();
                let is_upstream = input.upstream_name.as_ref() == Some(&name);
                let is_base = input.base_name.as_ref() == Some(&name);
                let kind = if is_head {
                    RefKind::Head
                } else if is_upstream || input.remote_branch_names.contains(&name) {
                    RefKind::RemoteBranch
                } else {
                    RefKind::LocalBranch
                };
                let (order, color) = if is_head {
                    (1, Some(LaneColor::Local))
                } else if is_upstream {
                    (2, Some(LaneColor::Remote))
                } else if is_base {
                    (3, Some(LaneColor::Base))
                } else {
                    (4, None)
                };
                (order, RefBadge { name, kind, color })
            };
            (input.show_all || badge.color.is_some()).then_some((order, badge))
        })
        .collect();
    badges.sort_by_key(|(order, _)| *order);
    badges.into_iter().map(|(_, badge)| badge).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChangedFile {
    repo_path: RepoPath,
    status: CommitFileStatus,
    stat: Option<DiffStat>,
}

enum CommitFiles {
    Loading { _task: Task<()> },
    Loaded(Rc<[ChangedFile]>),
    Unavailable(SharedString),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphItem {
    Row(usize),
    File { row: usize, file: usize },
    Notice { row: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum GraphSelection {
    Row(NodeId<Oid>),
    File(Oid, RepoPath),
}

fn load_commit_files(repository: &Entity<Repository>, sha: Oid, cx: &App) -> Task<CommitFiles> {
    let commit_diff = repository
        .read(cx)
        .load_commit_diff(sha.to_string(), false, cx);
    cx.spawn(async move |cx| {
        let commit_diff = match commit_diff.await {
            Ok(commit_diff) => commit_diff,
            Err(error) => {
                log::error!("failed to load the files changed in {sha}: {error:#}");
                return CommitFiles::Unavailable(format!("Failed to load files: {error}").into());
            }
        };
        if commit_diff.is_shallow_boundary {
            return CommitFiles::Unavailable(
                "Parent commit is missing from this shallow clone".into(),
            );
        }
        let files = cx
            .background_spawn(async move {
                let mut files: Vec<_> = commit_diff
                    .files
                    .into_iter()
                    .map(|file| ChangedFile {
                        status: file.status(),
                        stat: (!file.is_binary).then(|| file_diff_stat(&file)),
                        repo_path: file.path,
                    })
                    .collect();
                files.sort_by(|left, right| compare_paths(&left.repo_path, &right.repo_path));
                files
            })
            .await;
        CommitFiles::Loaded(files.into())
    })
}

fn graph_items(rows: &[CommitRow], expanded_commits: &HashMap<Oid, CommitFiles>) -> Vec<GraphItem> {
    let mut items = Vec::with_capacity(rows.len());
    for (row, commit_row) in rows.iter().enumerate() {
        items.push(GraphItem::Row(row));
        let NodeId::Commit(sha) = commit_row.graph.id else {
            continue;
        };
        match expanded_commits.get(&sha) {
            Some(CommitFiles::Loaded(files)) if !files.is_empty() => {
                items.extend((0..files.len()).map(|file| GraphItem::File { row, file }));
            }
            Some(_) => items.push(GraphItem::Notice { row }),
            None => {}
        }
    }
    items
}

pub(super) struct SourceControlState {
    rows: Rc<[CommitRow]>,
    graph_items: Vec<GraphItem>,
    expanded_commits: HashMap<Oid, CommitFiles>,
    graph_key: Option<GraphKey>,
    graph_error: Option<SharedString>,
    graph_task: Task<()>,
    base_branch: Option<(RepositoryId, Option<SharedString>)>,
    base_branch_task: Task<()>,
    incoming_changes: Rc<HashMap<RepoPath, char>>,
    incoming_key: Option<(RepositoryId, Option<Oid>, Oid)>,
    incoming_task: Task<()>,
    show_all: bool,
    changes_collapsed: bool,
    graph_collapsed: bool,
    graph_height: Pixels,
    graph_scroll_handle: UniformListScrollHandle,
    graph_selection: Option<GraphSelection>,
    hovered_entry: Option<usize>,
    hovered_graph_item: Option<usize>,
    selection_visible: bool,
    repository_observation: Option<(RepositoryId, Subscription)>,
}

impl Default for SourceControlState {
    fn default() -> Self {
        Self {
            rows: Rc::from([]),
            graph_items: Vec::new(),
            expanded_commits: HashMap::default(),
            graph_key: None,
            graph_error: None,
            graph_task: Task::ready(()),
            base_branch: None,
            base_branch_task: Task::ready(()),
            incoming_changes: Rc::default(),
            incoming_key: None,
            incoming_task: Task::ready(()),
            show_all: false,
            changes_collapsed: false,
            graph_collapsed: false,
            graph_height: DEFAULT_GRAPH_HEIGHT,
            graph_scroll_handle: UniformListScrollHandle::new(),
            graph_selection: None,
            hovered_entry: None,
            hovered_graph_item: None,
            selection_visible: false,
            repository_observation: None,
        }
    }
}

impl SourceControlState {
    fn set_rows(&mut self, rows: Rc<[CommitRow]>) {
        self.rows = rows;
        self.rebuild_graph_items();
    }

    fn clear_graph(&mut self) {
        self.expanded_commits.clear();
        self.graph_selection = None;
        self.set_rows(Rc::from([]));
    }

    fn rebuild_graph_items(&mut self) {
        self.graph_items = graph_items(&self.rows, &self.expanded_commits);
    }

    fn commit_file(&self, row: usize, file: usize) -> Option<(Oid, &ChangedFile)> {
        let NodeId::Commit(sha) = self.rows.get(row)?.graph.id else {
            return None;
        };
        match self.expanded_commits.get(&sha)? {
            CommitFiles::Loaded(files) => Some((sha, files.get(file)?)),
            CommitFiles::Loading { .. } | CommitFiles::Unavailable(_) => None,
        }
    }
}

struct DraggedGraphDivider;

impl Render for DraggedGraphDivider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn codicon(name: &str, icon_size: Pixels, color: Hsla) -> impl IntoElement + use<> {
    svg()
        .path(SharedString::from(format!("icons/codicons/{name}.svg")))
        .size(icon_size)
        .flex_none()
        .text_color(color)
}

fn toolbar_button(
    id: &'static str,
    icon: &'static str,
    tooltip: impl Into<Option<&'static str>>,
    palette: Palette,
) -> gpui::Stateful<Div> {
    h_flex()
        .id(id)
        .size(px(22.))
        .flex_none()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .hover(move |style| style.bg(palette.toolbar_hover))
        .child(codicon(icon, px(16.), palette.text))
        .when_some(tooltip.into(), |this, tooltip| {
            this.tooltip(Tooltip::text(tooltip))
        })
}

fn row_action(
    id: impl Into<ElementId>,
    icon: &'static str,
    tooltip: &'static str,
    palette: Palette,
) -> gpui::Stateful<Div> {
    h_flex()
        .id(id)
        .size(px(20.))
        .flex_none()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .hover(move |style| style.bg(palette.toolbar_hover))
        .child(codicon(icon, px(16.), palette.text))
        .tooltip(Tooltip::text(tooltip))
}

fn count_badge(count: usize, palette: Palette) -> impl IntoElement {
    h_flex()
        .flex_none()
        .h(px(18.))
        .min_w(px(18.))
        .px(px(6.))
        .justify_center()
        .rounded(px(9.))
        .bg(palette.badge)
        .text_color(palette.badge_text)
        .text_size(px(11.))
        .line_height(px(18.))
        .child(count.to_string())
}

fn status_letter(status: FileStatus, section: Option<Section>, palette: Palette) -> (char, Hsla) {
    if status.is_conflicted() {
        return ('!', palette.conflict);
    }
    let code = match status {
        FileStatus::Untracked => return ('U', palette.untracked),
        FileStatus::Ignored => return ('I', palette.text.opacity(0.5)),
        FileStatus::Unmerged(_) => return ('!', palette.conflict),
        FileStatus::Tracked(tracked) => match section {
            Some(Section::Staged) => tracked.index_status,
            _ if tracked.worktree_status != StatusCode::Unmodified => tracked.worktree_status,
            _ => tracked.index_status,
        },
    };
    match code {
        StatusCode::Modified | StatusCode::Unmodified => ('M', palette.modified),
        StatusCode::TypeChanged => ('T', palette.modified),
        StatusCode::Added => ('A', palette.added),
        StatusCode::Deleted => ('D', palette.deleted),
        StatusCode::Renamed => ('R', palette.untracked),
        StatusCode::Copied => ('C', palette.untracked),
    }
}

fn commit_file_status(status: CommitFileStatus, palette: Palette) -> (char, Hsla) {
    match status {
        CommitFileStatus::Added => ('A', palette.added),
        CommitFileStatus::Modified => ('M', palette.modified),
        CommitFileStatus::Deleted => ('D', palette.deleted),
    }
}

fn file_label(
    repo_path: &RepoPath,
    show_directory: bool,
    is_deleted: bool,
    path_style: PathStyle,
    palette: Palette,
    cx: &App,
) -> impl IntoElement + use<> {
    let display_name = repo_path
        .file_name()
        .map(|name| name.to_owned())
        .unwrap_or_else(|| repo_path.display(path_style).to_string());
    let parent_directory = repo_path
        .parent()
        .map(|parent| parent.display(path_style).to_string())
        .filter(|parent| show_directory && !parent.is_empty());
    let icon = file_symbols::icon_path(&display_name, cx);

    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .children(icon.map(|path| img(path).size(px(16.)))),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap(px(5.5))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .truncate()
                        .when(is_deleted, |this| this.line_through())
                        .child(display_name),
                )
                .when_some(parent_directory, |this, parent| {
                    this.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(DESCRIPTION_FONT_SIZE)
                            .text_color(palette.text.opacity(0.7))
                            .child(parent),
                    )
                }),
        )
}

fn changed_line_counts(stat: DiffStat, palette: Palette) -> impl IntoElement {
    h_flex()
        .flex_none()
        .gap(px(4.))
        .text_size(px(11.))
        .when(stat.added > 0, |this| {
            this.child(
                div()
                    .text_color(palette.added)
                    .child(format!("+{}", stat.added)),
            )
        })
        .when(stat.deleted > 0, |this| {
            this.child(
                div()
                    .text_color(palette.deleted)
                    .child(format!("-{}", stat.deleted)),
            )
        })
}

fn status_text(label: String, color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .mr(px(3.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(DESCRIPTION_FONT_SIZE)
        .text_color(color.opacity(0.75))
        .child(label)
}

fn paint_disc(center: Point<Pixels>, radius: f32, color: Hsla, window: &mut Window) {
    let bounds = Bounds {
        origin: center - point(px(radius), px(radius)),
        size: size(px(radius * 2.), px(radius * 2.)),
    };
    window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
}

fn paint_lane(
    row_bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
    configure: impl FnOnce(&mut PathBuilder),
) {
    let mut builder = PathBuilder::stroke(px(1.));
    configure(&mut builder);
    paint_stroke(row_bounds, builder, color, window);
}

fn paint_stroke(
    row_bounds: Bounds<Pixels>,
    builder: PathBuilder,
    color: Hsla,
    window: &mut Window,
) {
    if let Some(path) = builder.build().log_err() {
        window.paint_layer(row_bounds, |window| window.paint_path(path, color));
    }
}

fn dashed_circle(center: Point<Pixels>, radius: f32) -> PathBuilder {
    const DASH_LENGTH: f32 = 4.;
    const DASH_PERIOD: f32 = 6.;

    let radii = point(px(radius), px(radius));
    let on_circle = |distance: f32| {
        let angle = distance / radius;
        center + point(px(radius * angle.cos()), px(radius * angle.sin()))
    };
    let circumference = std::f32::consts::TAU * radius;
    let mut builder = PathBuilder::stroke(px(1.));
    let mut distance = 0.;
    while distance < circumference {
        let dash_end = (distance + DASH_LENGTH).min(circumference);
        builder.move_to(on_circle(distance));
        builder.arc_to(radii, px(0.), false, true, on_circle(dash_end));
        distance += DASH_PERIOD;
    }
    builder
}

fn paint_vertical_lane(top: Point<Pixels>, height: f32, color: Hsla, window: &mut Window) {
    paint_vertical_line(top, 1., height, color, window);
}

fn paint_vertical_line(
    top: Point<Pixels>,
    width: f32,
    height: f32,
    color: Hsla,
    window: &mut Window,
) {
    let centers_on_whole_pixels = window.scale_factor() % 2. == 0.;
    let mut paint = |width: f32, color: Hsla| {
        let bounds = Bounds {
            origin: top - point(px(width / 2.), px(0.)),
            size: size(px(width), px(height)),
        };
        window.paint_quad(fill(bounds, color));
    };
    if centers_on_whole_pixels {
        paint(width, color);
        return;
    }
    paint(width + 1., color.opacity(0.5));
    if width > 1. {
        paint(width - 1., color);
    }
}

fn paint_commit_file_lanes(
    lanes: &[Swimlane<Oid>],
    commit_lane: usize,
    bounds: Bounds<Pixels>,
    palette: Palette,
    window: &mut Window,
) {
    for (index, lane) in lanes.iter().enumerate() {
        let top = bounds.origin + point(px(LANE_WIDTH * (index as f32 + 1.)), px(0.));
        let width = if index == commit_lane { 3. } else { 1. };
        paint_vertical_line(
            top,
            width,
            f32::from(ROW_HEIGHT),
            palette.lane(lane.color),
            window,
        );
    }
}

fn paint_graph_row(
    row: &GraphRow<Oid>,
    bounds: Bounds<Pixels>,
    palette: Palette,
    background: Hsla,
    window: &mut Window,
) {
    let origin = bounds.origin;
    let height = f32::from(ROW_HEIGHT);
    let middle = height / 2.;
    let at = |x: f32, y: f32| origin + point(px(x), px(y));
    let lane_x = |index: usize| LANE_WIDTH * (index as f32 + 1.);
    let lane_radii = point(px(LANE_WIDTH), px(LANE_WIDTH));
    let curve_radii = point(px(LANE_CURVE_RADIUS), px(LANE_CURVE_RADIUS));
    let circle_index = row.circle_index();
    let circle_x = lane_x(circle_index);
    let circle_color = palette.lane(row.circle_color());

    let mut output_index = 0;
    for (index, lane) in row.input.iter().enumerate() {
        let color = palette.lane(lane.color);
        let x = lane_x(index);
        if lane.id == row.id {
            if index == circle_index {
                output_index += 1;
            } else {
                paint_lane(bounds, color, window, |path| {
                    path.move_to(at(x, 0.));
                    path.arc_to(lane_radii, px(0.), false, true, at(x - LANE_WIDTH, middle));
                    path.line_to(at(circle_x, middle));
                });
            }
            continue;
        }
        if row.output.get(output_index).map(|lane| lane.id) != Some(lane.id) {
            continue;
        }
        if index == output_index {
            paint_vertical_lane(at(x, 0.), height, color, window);
        } else {
            let target_x = lane_x(output_index);
            paint_lane(bounds, color, window, |path| {
                path.move_to(at(x, 0.));
                path.line_to(at(x, middle - LANE_CURVE_RADIUS));
                path.arc_to(
                    curve_radii,
                    px(0.),
                    false,
                    true,
                    at(x - LANE_CURVE_RADIUS, middle),
                );
                path.line_to(at(target_x + LANE_CURVE_RADIUS, middle));
                path.arc_to(
                    curve_radii,
                    px(0.),
                    false,
                    false,
                    at(target_x, middle + LANE_CURVE_RADIUS),
                );
                path.line_to(at(target_x, height));
            });
        }
        output_index += 1;
    }

    for parent in row.parents.iter().skip(1) {
        let Some(parent_index) = row.output.iter().rposition(|lane| lane.id == *parent) else {
            continue;
        };
        let Some(lane) = row.output.get(parent_index) else {
            continue;
        };
        let start_x = LANE_WIDTH * parent_index as f32;
        paint_lane(bounds, palette.lane(lane.color), window, |path| {
            path.move_to(at(circle_x, middle));
            path.line_to(at(start_x, middle));
            path.arc_to(
                lane_radii,
                px(0.),
                false,
                true,
                at(lane_x(parent_index), height),
            );
        });
    }

    if let Some(lane) = row.input_index().and_then(|index| row.input.get(index)) {
        paint_vertical_lane(at(circle_x, 0.), middle, palette.lane(lane.color), window);
    }
    if !row.parents.is_empty() {
        paint_vertical_lane(at(circle_x, middle), height - middle, circle_color, window);
    }

    let center = at(circle_x, middle);
    match row.kind {
        RowKind::Head => {
            paint_disc(center, 8., background, window);
            paint_disc(center, 6., circle_color, window);
            paint_disc(center, 4., background, window);
        }
        RowKind::IncomingChanges | RowKind::OutgoingChanges => {
            paint_disc(center, 8., background, window);
            paint_stroke(bounds, dashed_circle(center, 5.), circle_color, window);
        }
        RowKind::Node if row.parents.len() > 1 => {
            paint_disc(center, 7., background, window);
            paint_disc(center, 5., circle_color, window);
            paint_disc(center, 4., background, window);
            paint_disc(center, 2., circle_color, window);
        }
        RowKind::Node => {
            paint_disc(center, 6., background, window);
            paint_disc(center, 4., circle_color, window);
        }
    }
}

impl GitPanel {
    pub(super) fn apply_layout(&mut self, cx: &mut Context<Self>) {
        let enabled = is_enabled(cx);
        self.commit_editor_expanded = false;
        self.active_tab = GitPanelTab::Changes;
        self.commit_editor.update(cx, |editor, _| {
            editor.set_mode(if enabled {
                commit_editor_mode()
            } else {
                EditorMode::AutoHeight {
                    min_lines: MAX_PANEL_EDITOR_LINES,
                    max_lines: Some(MAX_PANEL_EDITOR_LINES),
                }
            });
        });
        self.source_control.graph_key = None;
        self.refresh_source_control_graph(cx);
        cx.notify();
    }

    pub(super) fn source_control_placeholder(&self, cx: &App) -> String {
        let branch_name = self
            .active_repository
            .as_ref()
            .and_then(|repository| repository.read(cx).branch.as_ref())
            .map(|branch| branch.name().to_string());
        let shortcut = if cfg!(target_os = "macos") {
            "⌘Enter"
        } else {
            "Ctrl+Enter"
        };
        match branch_name {
            Some(branch_name) => format!("Message ({shortcut} to commit on \"{branch_name}\")"),
            None => format!("Message ({shortcut} to commit)"),
        }
    }

    pub(super) fn refresh_source_control_graph(&mut self, cx: &mut Context<Self>) {
        if !is_enabled(cx) {
            return;
        }
        let Some(repository) = self.active_repository.clone() else {
            self.source_control.clear_graph();
            self.source_control.graph_key = None;
            self.set_incoming_changes(HashMap::default(), cx);
            self.source_control.incoming_key = None;
            return;
        };

        self.load_base_branch(&repository, cx);
        self.observe_graph_repository(&repository, cx);

        let (commits, is_loading, error) = repository.update(cx, |repository, cx| {
            let response =
                repository.graph_data(LogSource::All, LogOrder::TopoOrder, 0..usize::MAX, cx);
            (
                response.commits.to_vec(),
                response.is_loading,
                response.error,
            )
        });

        let snapshot = repository.read(cx);
        let head = snapshot
            .head_commit
            .as_ref()
            .and_then(|commit| commit.sha.parse::<Oid>().log_err());
        let branch_name = snapshot
            .branch
            .as_ref()
            .map(|branch| SharedString::from(branch.name().to_string()));
        let upstream_name = snapshot
            .branch
            .as_ref()
            .and_then(|branch| branch.upstream.as_ref())
            .and_then(|upstream| upstream.stripped_ref_name())
            .map(|name| SharedString::from(name.to_string()));
        let remote_branch_names = snapshot
            .branch_list
            .iter()
            .filter(|branch| branch.is_remote())
            .map(|branch| SharedString::from(branch.name().to_string()))
            .collect();
        let repository_id = snapshot.id;
        let base_name = self
            .source_control
            .base_branch
            .as_ref()
            .and_then(|(_, name)| name.clone());
        let show_all = self.source_control.show_all;

        let key = GraphKey {
            repository_id,
            commit_count: commits.len(),
            newest_commit: commits.first().map(|commit| commit.sha),
            is_loading,
            head,
            branch_name: branch_name.clone(),
            upstream_name: upstream_name.clone(),
            base_name: base_name.clone(),
            show_all,
        };
        self.source_control.graph_error = error;
        if self.source_control.graph_key.as_ref() == Some(&key) {
            return;
        }
        if self
            .source_control
            .graph_key
            .as_ref()
            .is_some_and(|previous| previous.repository_id != repository_id)
        {
            self.source_control.clear_graph();
            self.set_incoming_changes(HashMap::default(), cx);
            self.source_control.incoming_key = None;
        }
        self.source_control.graph_key = Some(key);

        if commits.is_empty() && is_loading {
            return;
        }

        let input = GraphInput {
            commits,
            head,
            branch_name,
            upstream_name: upstream_name.clone(),
            base_name,
            remote_branch_names,
            show_all,
        };
        self.source_control.graph_task = cx.spawn(async move |this, cx| {
            let output = cx.background_spawn(async move { build_graph(input) }).await;
            this.update(cx, |this, cx| {
                this.source_control.set_rows(output.rows.into());
                let incoming = output
                    .has_incoming
                    .then(|| upstream_name.zip(output.remote))
                    .flatten();
                this.refresh_incoming_changes(repository_id, head, incoming, cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn observe_graph_repository(
        &mut self,
        repository: &Entity<Repository>,
        cx: &mut Context<Self>,
    ) {
        let repository_id = repository.read(cx).id;
        let is_observed = self
            .source_control
            .repository_observation
            .as_ref()
            .is_some_and(|(id, _)| *id == repository_id);
        if !is_observed {
            let subscription = cx.observe(repository, |_, _, cx| cx.notify());
            self.source_control.repository_observation = Some((repository_id, subscription));
        }
    }

    fn menu_button_tooltip(&self, tooltip: &'static str) -> Option<&'static str> {
        self.context_menu.is_none().then_some(tooltip)
    }

    pub(super) fn show_source_control_selection(&mut self) {
        self.source_control.selection_visible = true;
    }

    pub(super) fn select_first_without_highlight(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection_visible = self.source_control.selection_visible;
        self.select_first(&menu::SelectFirst, window, cx);
        self.source_control.selection_visible = selection_visible;
    }

    pub(super) fn commit_placeholder(&self, cx: &App) -> String {
        self.suggest_commit_message(cx).unwrap_or_else(|| {
            if is_enabled(cx) {
                self.source_control_placeholder(cx)
            } else {
                "Enter commit message".into()
            }
        })
    }

    fn load_base_branch(&mut self, repository: &Entity<Repository>, cx: &mut Context<Self>) {
        let repository_id = repository.read(cx).id;
        if self
            .source_control
            .base_branch
            .as_ref()
            .is_some_and(|(id, _)| *id == repository_id)
        {
            return;
        }
        self.source_control.base_branch = Some((repository_id, None));
        let base_branch = repository.update(cx, |repository, _| repository.default_branch(true));
        self.source_control.base_branch_task = cx.spawn(async move |this, cx| {
            let Some(base_branch) = base_branch
                .await
                .map_err(anyhow::Error::from)
                .flatten()
                .log_err()
                .flatten()
            else {
                return;
            };
            this.update(cx, |this, cx| {
                this.source_control.base_branch = Some((repository_id, Some(base_branch)));
                this.refresh_source_control_graph(cx);
            })
            .ok();
        });
    }

    fn refresh_incoming_changes(
        &mut self,
        repository_id: RepositoryId,
        head: Option<Oid>,
        incoming: Option<(SharedString, Oid)>,
        cx: &mut Context<Self>,
    ) {
        let Some((upstream_name, remote)) = incoming else {
            self.set_incoming_changes(HashMap::default(), cx);
            self.source_control.incoming_key = None;
            self.source_control.incoming_task = Task::ready(());
            return;
        };
        let key = (repository_id, head, remote);
        if self.source_control.incoming_key == Some(key) {
            return;
        }
        let Some(repository) = self.active_repository.clone() else {
            return;
        };
        self.source_control.incoming_key = Some(key);
        let diff = repository.update(cx, |repository, cx| {
            repository.diff_tree(
                DiffTreeType::MergeBase {
                    base: "HEAD".into(),
                    head: upstream_name,
                },
                cx,
            )
        });
        self.source_control.incoming_task = cx.spawn(async move |this, cx| {
            let diff = diff.await.map_err(anyhow::Error::from).flatten().log_err();
            this.update(cx, |this, cx| {
                let incoming_changes = diff
                    .map(|diff| {
                        diff.entries
                            .into_iter()
                            .map(|(path, status)| {
                                let letter = match status {
                                    TreeDiffStatus::Added => 'A',
                                    TreeDiffStatus::Modified { .. } => 'M',
                                    TreeDiffStatus::Deleted { .. } => 'D',
                                };
                                (path, letter)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                this.set_incoming_changes(incoming_changes, cx);
                cx.notify();
            })
            .ok();
        });
    }

    pub(super) fn set_incoming_changes(
        &mut self,
        changes: HashMap<RepoPath, char>,
        cx: &mut Context<Self>,
    ) {
        let letters = Rc::new(changes);
        self.source_control.incoming_changes = letters.clone();
        let panel_id = cx.entity_id();
        let panels = &mut cx.default_global::<GlobalIncomingChanges>().0;
        match &self.active_repository {
            Some(repository) => {
                panels.insert(
                    panel_id,
                    IncomingChanges {
                        repository: repository.entity_id(),
                        letters,
                    },
                );
            }
            None => {
                panels.remove(&panel_id);
            }
        }
        self.refresh_tab_decorations(cx);
    }

    pub(super) fn refresh_tab_decorations(&self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        cx.defer(move |cx| {
            let Some(workspace) = workspace.upgrade() else {
                return;
            };
            for pane in workspace.read(cx).panes().to_vec() {
                pane.update(cx, |_, cx| cx.notify());
            }
        });
    }

    fn reload_source_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(repository) = self.active_repository.clone() {
            repository.update(cx, |_, cx| cx.emit(RepositoryEvent::TagsChanged));
        }
        self.source_control.graph_key = None;
        self.source_control.incoming_key = None;
        self.source_control.base_branch = None;
        self.schedule_update(window, cx);
    }

    pub(super) fn source_control_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (can_commit, _) = self.configure_commit_button(cx);
        if !can_commit {
            self.commit_editor.focus_handle(cx).focus(window, cx);
            return;
        }
        let options = self.commit_options();
        if self.has_staged_changes() || self.amend_pending {
            self.commit_changes(options, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Info,
            "There are no staged changes to commit.",
            Some("Would you like to commit all changes to tracked files directly?"),
            &["Commit All Tracked", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| {
                    let options = this.commit_options();
                    this.commit_changes(options, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn discard_source_control_entries(
        &mut self,
        entries: Vec<GitStatusEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let staged_count = entries
            .iter()
            .filter(|entry| entry.status.staging().has_staged())
            .count();
        if staged_count == 0 {
            self.revert_entries(entries, false, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard staged changes too?",
            Some(&format!(
                "{staged_count} of the selected files also have staged changes. \
                 Discarding restores them to the last commit, so the staged changes are lost as well."
            )),
            &["Discard Everything", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| {
                    this.revert_entries(entries, true, window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn set_section_staged(
        &mut self,
        section: Section,
        intent: StageIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_staged_for_entry(
            &GitListEntry::Header(GitHeaderEntry { header: section }),
            intent,
            window,
            cx,
        );
    }

    fn deploy_source_control_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus_handle = self.focus_handle.clone();
        let has_staged = self.has_staged_changes();
        let has_unstaged = self.has_unstaged_changes();
        let has_stash = !self.stash_entries.entries.is_empty();
        let has_new = self.new_count > 0;
        let has_tracked = self.has_tracked_changes();
        let tree_view = GitPanelSettings::get_global(cx).tree_view;
        let menu = ContextMenu::build(window, cx, |menu, _, _| {
            menu.context(focus_handle)
                .action("Pull", git::Pull.boxed_clone())
                .action("Push", git::Push.boxed_clone())
                .action("Checkout to…", zed_actions::git::Branch.boxed_clone())
                .action("Fetch", git::Fetch.boxed_clone())
                .separator()
                .action_disabled_when(!has_unstaged, "Stage All Changes", StageAll.boxed_clone())
                .action_disabled_when(!has_staged, "Unstage All Changes", UnstageAll.boxed_clone())
                .separator()
                .action_disabled_when(
                    !(has_new || has_tracked),
                    "Stash All",
                    StashAll.boxed_clone(),
                )
                .action_disabled_when(!has_staged, "Stash Staged", StashStaged.boxed_clone())
                .action_disabled_when(!has_stash, "Pop Latest Stash", StashPop.boxed_clone())
                .action("View Stash", zed_actions::git::ViewStash.boxed_clone())
                .separator()
                .action("Pull (Rebase)", git::PullRebase.boxed_clone())
                .action("Push (Force)", git::ForcePush.boxed_clone())
                .separator()
                .action(
                    if tree_view {
                        "View as List"
                    } else {
                        "View as Tree"
                    },
                    ToggleTreeView.boxed_clone(),
                )
        });
        self.set_context_menu(menu, position, None, window, cx);
    }

    fn deploy_commit_options_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus_handle = self.commit_editor.focus_handle(cx);
        let has_previous_commit = self.head_commit(cx).is_some();
        let amend = self.amend_pending();
        let signoff = self.signoff_enabled;
        let skip_hooks = self.skip_hooks_enabled;
        let git_panel = cx.weak_entity();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            menu.context(focus_handle)
                .entry("Commit", Some(Commit.boxed_clone()), {
                    let git_panel = git_panel.clone();
                    move |window, cx| {
                        git_panel
                            .update(cx, |this, cx| this.source_control_commit(window, cx))
                            .ok();
                    }
                })
                .when(has_previous_commit, |menu| {
                    menu.entry("Undo Last Commit", None, {
                        let git_panel = git_panel.clone();
                        move |window, cx| {
                            git_panel
                                .update(cx, |this, cx| this.uncommit(window, cx))
                                .ok();
                        }
                    })
                })
                .separator()
                .when(has_previous_commit, |menu| {
                    menu.toggleable_entry(
                        "Amend",
                        amend,
                        IconPosition::Start,
                        Some(Amend.boxed_clone()),
                        {
                            let git_panel = git_panel.clone();
                            move |_, cx| {
                                git_panel
                                    .update(cx, |this, cx| this.toggle_amend_pending(cx))
                                    .ok();
                            }
                        },
                    )
                })
                .toggleable_entry(
                    "Signed Off",
                    signoff,
                    IconPosition::Start,
                    Some(Signoff.boxed_clone()),
                    {
                        let git_panel = git_panel.clone();
                        move |_, cx| {
                            git_panel
                                .update(cx, |this, cx| this.set_signoff_enabled(!signoff, cx))
                                .ok();
                        }
                    },
                )
                .toggleable_entry("No Verify", skip_hooks, IconPosition::Start, None, {
                    let git_panel = git_panel.clone();
                    move |_, cx| {
                        git_panel
                            .update(cx, |this, cx| this.set_skip_hooks_enabled(!skip_hooks, cx))
                            .ok();
                    }
                })
        });
        self.set_context_menu(menu, position, None, window, cx);
    }

    fn deploy_graph_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus_handle = self.focus_handle.clone();
        let menu = ContextMenu::build(window, cx, |menu, _, _| {
            menu.context(focus_handle)
                .action("Open Full Graph", crate::git_graph::Open.boxed_clone())
                .separator()
                .action("Pull (Rebase)", git::PullRebase.boxed_clone())
                .action("Push (Force)", git::ForcePush.boxed_clone())
        });
        self.set_context_menu(menu, position, None, window, cx);
    }

    fn deploy_graph_refs_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let show_all = self.source_control.show_all;
        let git_panel = cx.weak_entity();
        let menu = ContextMenu::build(window, cx, move |menu, _, _| {
            let select = |value: bool| {
                let git_panel = git_panel.clone();
                move |_: &mut Window, cx: &mut App| {
                    git_panel
                        .update(cx, |this, cx| {
                            this.source_control.show_all = value;
                            this.refresh_source_control_graph(cx);
                            cx.notify();
                        })
                        .ok();
                }
            };
            menu.toggleable_entry(
                "Auto (current branch, its remote and base)",
                !show_all,
                IconPosition::Start,
                None,
                select(false),
            )
            .toggleable_entry(
                "All branches",
                show_all,
                IconPosition::Start,
                None,
                select(true),
            )
        });
        self.set_context_menu(menu, position, None, window, cx);
    }

    fn reveal_current_commit(&mut self, cx: &mut Context<Self>) {
        let state = &self.source_control;
        let Some((head_index, head_row)) = state
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.graph.kind == RowKind::Head)
        else {
            return;
        };
        let head_id = head_row.graph.id;
        let Some(index) = state
            .graph_items
            .iter()
            .position(|item| *item == GraphItem::Row(head_index))
        else {
            return;
        };
        self.source_control.graph_selection = Some(GraphSelection::Row(head_id));
        self.source_control
            .graph_scroll_handle
            .scroll_to_item(index, ScrollStrategy::Center);
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn graph_item_labels(&self) -> Vec<String> {
        let state = &self.source_control;
        state
            .graph_items
            .iter()
            .map(|item| match *item {
                GraphItem::Row(row) => match state.rows[row].graph.id {
                    NodeId::Commit(sha) => sha.display_short(),
                    id => format!("{id:?}"),
                },
                GraphItem::File { row, file } => {
                    let (_, file) = state
                        .commit_file(row, file)
                        .expect("file item should resolve to a changed file");
                    let stat = file.stat.unwrap_or_default();
                    format!(
                        "{:?} {} +{} -{}",
                        file.status,
                        file.repo_path.as_unix_str(),
                        stat.added,
                        stat.deleted
                    )
                }
                GraphItem::Notice { .. } => "notice".to_string(),
            })
            .collect()
    }

    pub(super) fn toggle_graph_commit(&mut self, id: NodeId<Oid>, cx: &mut Context<Self>) {
        self.source_control.graph_selection = Some(GraphSelection::Row(id));
        cx.notify();
        let NodeId::Commit(sha) = id else {
            return;
        };
        if self.source_control.expanded_commits.remove(&sha).is_none() {
            let Some(repository) = self.active_repository.as_ref() else {
                return;
            };
            let changed_files = load_commit_files(repository, sha, cx);
            let task = cx.spawn(async move |this, cx| {
                let files = changed_files.await;
                this.update(cx, |this, cx| {
                    this.source_control.expanded_commits.insert(sha, files);
                    this.source_control.rebuild_graph_items();
                    cx.notify();
                })
                .ok();
            });
            self.source_control
                .expanded_commits
                .insert(sha, CommitFiles::Loading { _task: task });
        }
        self.source_control.rebuild_graph_items();
    }

    pub(super) fn open_graph_file(
        &mut self,
        row: usize,
        file: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.active_repository.clone() else {
            return;
        };
        let Some((sha, changed_file)) = self.source_control.commit_file(row, file) else {
            return;
        };
        let ChangedFile {
            repo_path, status, ..
        } = changed_file.clone();
        let parent = self.source_control.rows.get(row).and_then(|row| {
            row.graph.parents.first().and_then(|parent| match parent {
                NodeId::Commit(parent) => Some(*parent),
                NodeId::Incoming | NodeId::Outgoing => None,
            })
        });
        self.source_control.graph_selection = Some(GraphSelection::File(sha, repo_path.clone()));
        cx.notify();
        SoloDiffView::open_commit_file(
            CommitFileRevision {
                sha,
                parent,
                status,
            },
            repo_path,
            repository,
            self.workspace.clone(),
            window,
            cx,
        )
        .detach_and_notify_err(self.workspace.clone(), window, cx);
    }

    fn open_graph_commit(&mut self, sha: Oid, window: &mut Window, cx: &mut Context<Self>) {
        self.source_control.graph_selection = Some(GraphSelection::Row(NodeId::Commit(sha)));
        cx.notify();
        let Some(repository) = self.active_repository.as_ref() else {
            return;
        };
        CommitView::open(
            sha.to_string(),
            repository.downgrade(),
            self.workspace.clone(),
            None,
            None,
            window,
            cx,
        );
    }

    fn deploy_graph_commit_menu(
        &mut self,
        position: Point<Pixels>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.active_repository.as_ref().map(Entity::downgrade) else {
            return;
        };
        let Some(row) = self.source_control.rows.get(index).cloned() else {
            return;
        };
        let NodeId::Commit(sha) = row.graph.id else {
            return;
        };
        let menu = commit_context_menu(
            CommitContextMenuData {
                sha,
                tag_names: row.tag_names,
            },
            CommitContextMenuSource::GitPanel,
            None,
            self.focus_handle.clone(),
            Some(repository),
            self.workspace.clone(),
            window,
            cx,
        );
        self.source_control.graph_selection = Some(GraphSelection::Row(NodeId::Commit(sha)));
        self.set_context_menu(menu, position, None, window, cx);
    }

    pub(super) fn render_source_control(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = Palette::new(cx);
        let changes_collapsed = self.source_control.changes_collapsed;
        let graph_collapsed = self.source_control.graph_collapsed;

        v_flex()
            .id("source-control")
            .size_full()
            .overflow_hidden()
            .bg(palette.background)
            .text_color(palette.text)
            .font_family(FONT_FAMILY)
            .text_size(FONT_SIZE)
            .relative()
            .line_height(ROW_HEIGHT)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedGraphDivider>, _, cx| {
                    let height = event.bounds.bottom() - event.event.position.y;
                    let maximum = (event.bounds.size.height - MIN_CHANGES_HEIGHT).max(ROW_HEIGHT);
                    this.source_control.graph_height = height.clamp(ROW_HEIGHT, maximum);
                    cx.notify();
                }),
            )
            .child(
                h_flex()
                    .h(px(35.))
                    .pt(px(2.))
                    .flex_none()
                    .pl(px(20.))
                    .pr(px(11.))
                    .justify_between()
                    .text_size(HEADER_FONT_SIZE)
                    .child("Source Control")
                    .child(
                        toolbar_button(
                            "source-control-more",
                            "ellipsis",
                            self.menu_button_tooltip("More Actions…"),
                            palette,
                        )
                        .on_click(cx.listener(
                            |this, event: &ClickEvent, window, cx| {
                                this.deploy_source_control_menu(event.position(), window, cx);
                            },
                        )),
                    ),
            )
            .child(self.render_changes_pane_header(palette, cx))
            .when(!changes_collapsed, |this| {
                this.child(self.render_changes_pane(palette, window, cx))
            })
            .child(self.render_graph_pane_header(palette, cx))
            .when(!graph_collapsed, |this| {
                this.child(self.render_graph_pane(palette, cx))
            })
            .when(self.context_menu.is_some(), |this| {
                this.child(div().absolute().inset_0().occlude())
            })
            .into_any_element()
    }

    fn render_changes_pane_header(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let collapsed = self.source_control.changes_collapsed;
        h_flex()
            .id("source-control-changes-header")
            .h(ROW_HEIGHT)
            .flex_none()
            .pl(px(2.))
            .pr(px(11.))
            .gap(px(2.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.source_control.changes_collapsed = !this.source_control.changes_collapsed;
                cx.notify();
            }))
            .child(codicon(
                if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                px(16.),
                palette.text,
            ))
            .child(
                div()
                    .flex_1()
                    .text_size(HEADER_FONT_SIZE)
                    .font_weight(FontWeight::MEDIUM)
                    .child("Changes"),
            )
            .child(
                toolbar_button("source-control-commit", "check", "Commit", palette).on_click(
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.source_control_commit(window, cx);
                    }),
                ),
            )
            .child(
                toolbar_button("source-control-refresh", "refresh", "Refresh", palette).on_click(
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.reload_source_control(window, cx);
                    }),
                ),
            )
            .child(
                toolbar_button(
                    "source-control-changes-more",
                    "ellipsis",
                    self.menu_button_tooltip("More Actions…"),
                    palette,
                )
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.deploy_source_control_menu(event.position(), window, cx);
                })),
            )
    }

    fn render_changes_pane(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let has_write_access = self.has_write_access(cx);
        let list = match self.active_repository.clone() {
            Some(repository) if !self.entries.is_empty() => self
                .render_entries(has_write_access, repository, window, cx)
                .into_any_element(),
            Some(_) => div()
                .flex_1()
                .child(self.render_source_control_section(
                    usize::MAX,
                    Section::Unstaged,
                    has_write_access,
                    cx,
                ))
                .into_any_element(),
            None => self.render_empty_state(cx).into_any_element(),
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .border_1()
            .border_color(if is_focused {
                palette.focus_border
            } else {
                gpui::transparent_black()
            })
            .when(self.active_repository.is_some(), |this| {
                this.child(self.render_commit_input(palette, window, cx))
                    .child(self.render_source_control_commit_button(palette, cx))
            })
            .when(self.amend_pending, |this| {
                this.child(self.render_pending_amend(cx))
            })
            .child(list)
    }

    fn render_commit_input(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut style = git_commit_editor_style(FONT_SIZE, cx);
        style.background = palette.input_background;
        style.text.color = palette.text;
        style.text.font_family = FONT_FAMILY.into();
        style.text.font_fallbacks = None;
        style.text.font_weight = FontWeight::NORMAL;
        style.text.line_height = px(18.).into();
        let editor_focused = self.commit_editor.focus_handle(cx).is_focused(window);

        div().flex_none().pt(px(3.)).pl(px(18.)).pr(px(11.)).child(
            h_flex()
                .id("source-control-input")
                .w_full()
                .min_h(px(26.))
                .items_start()
                .rounded(px(4.))
                .border_1()
                .border_color(if editor_focused {
                    palette.focus_border
                } else {
                    palette.input_border
                })
                .bg(palette.input_background)
                .cursor_text()
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.commit_editor.focus_handle(cx), cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(3.))
                        .pl(px(4.))
                        .mr(-EDITOR_TRAILING_SPACE)
                        .on_action(|&zed_actions::editor::MoveUp, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_action(|&zed_actions::editor::MoveDown, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(EditorElement::new(&self.commit_editor, style)),
                )
                .children(self.render_generate_button(palette, cx)),
        )
    }

    fn render_generate_button(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !AgentSettings::get_global(cx).enabled(cx) {
            return None;
        }
        let is_generating = self.generate_commit_message_task.is_some();
        let is_compact = !self.commit_editor.read(cx).is_empty(cx);
        let registry = LanguageModelRegistry::read_global(cx);
        let needs_provider = registry
            .configuration_error(registry.commit_message_model(cx), cx)
            .is_some();
        let can_commit = self.can_commit();
        let tooltip = if is_generating {
            "Cancel generation"
        } else if needs_provider {
            "Configure an LLM provider to generate commit messages"
        } else if can_commit {
            "Generate commit message"
        } else {
            "No changes to commit"
        };

        Some(
            h_flex()
                .id("source-control-generate")
                .flex_none()
                .mt(px(1.))
                .mr(px(1.))
                .h(px(22.))
                .px(px(if is_compact { 3. } else { 4. }))
                .gap(px(4.))
                .rounded(px(4.))
                .bg(palette.button)
                .text_color(palette.button_text)
                .text_size(HEADER_FONT_SIZE)
                .cursor_pointer()
                .hover(move |style| style.bg(palette.button_hover))
                .when(is_generating || !is_compact, |this| {
                    this.child(if is_generating {
                        "Generating…"
                    } else {
                        "Generate"
                    })
                })
                .child(codicon("sparkle", px(16.), palette.button_text))
                .tooltip(Tooltip::text(tooltip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if this.generate_commit_message_task.take().is_some() {
                        cx.notify();
                    } else if needs_provider {
                        window.dispatch_action(
                            zed_actions::OpenSettingsAt {
                                path: "llm_providers".to_string(),
                                target: None,
                            }
                            .boxed_clone(),
                            cx,
                        );
                    } else if this.can_commit() {
                        this.generate_commit_message(cx);
                    }
                })),
        )
    }

    fn render_source_control_commit_button(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, tooltip) = self.configure_commit_button(cx);
        let title = if self.pending_commit.is_some() {
            "Committing…"
        } else if self.amend_pending {
            "Amend"
        } else {
            "Commit"
        };
        div()
            .flex_none()
            .pt(px(8.))
            .pb(px(4.))
            .pl(px(18.))
            .pr(px(11.))
            .child(
                h_flex()
                    .w_full()
                    .h(px(28.))
                    .rounded(px(2.))
                    .overflow_hidden()
                    .bg(palette.button)
                    .text_color(palette.button_text)
                    .child(
                        h_flex()
                            .id("source-control-commit-button")
                            .flex_1()
                            .h_full()
                            .justify_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .hover(move |style| style.bg(palette.button_hover))
                            .child(codicon("check", px(16.), palette.button_text))
                            .child(title)
                            .tooltip(Tooltip::text(tooltip))
                            .on_click(cx.listener(|this, _, window, cx| {
                                telemetry::event!("Git Committed", source = "Git Panel");
                                this.source_control_commit(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(1.))
                            .h(px(18.))
                            .bg(palette.button_text.opacity(0.4)),
                    )
                    .child(
                        h_flex()
                            .id("source-control-commit-options")
                            .flex_none()
                            .w(px(25.))
                            .h_full()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |style| style.bg(palette.button_hover))
                            .child(codicon("chevron-down", px(16.), palette.button_text))
                            .when_some(
                                self.menu_button_tooltip("More Actions…"),
                                |this, tooltip| this.tooltip(Tooltip::text(tooltip)),
                            )
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                this.deploy_commit_options_menu(event.position(), window, cx);
                            })),
                    ),
            )
    }

    pub(super) fn render_source_control_section(
        &self,
        ix: usize,
        section: Section,
        has_write_access: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = Palette::new(cx);
        let is_collapsed = self.collapsed_sections.contains(&section);
        let title = match section {
            Section::Conflict => "Merge Changes",
            Section::Staged => "Staged Changes",
            Section::Tracked | Section::New | Section::Unstaged => "Changes",
        };
        let count = self
            .section_file_counts
            .get(&section)
            .copied()
            .unwrap_or_default();
        let show_actions =
            has_write_access && count > 0 && self.source_control.hovered_entry == Some(ix);

        h_flex()
            .id(("source-control-section", ix))
            .h(ROW_HEIGHT)
            .w_full()
            .pl(px(10.))
            .pr(px(11.))
            .gap(px(3.))
            .cursor_pointer()
            .hover(move |style| style.bg(palette.row_hover))
            .on_hover(self.entry_hover_listener(ix, cx))
            .child(codicon(
                if is_collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                px(16.),
                palette.text,
            ))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .when(show_actions && section == Section::Staged, |this| {
                this.child(
                    row_action(
                        ("unstage-section", ix),
                        "remove",
                        "Unstage All Changes",
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.set_section_staged(section, StageIntent::Unstage, window, cx);
                    })),
                )
            })
            .when(show_actions && section == Section::Unstaged, |this| {
                this.child(
                    row_action(
                        ("discard-section", ix),
                        "discard",
                        "Discard All Changes",
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let entries = this.section_status_entries(section);
                        this.discard_source_control_entries(entries, window, cx);
                    })),
                )
            })
            .when(show_actions && section != Section::Staged, |this| {
                this.child(
                    row_action(("stage-section", ix), "add", "Stage All Changes", palette)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.set_section_staged(section, StageIntent::Stage, window, cx);
                        })),
                )
            })
            .child(count_badge(count, palette))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_section_collapsed(section, window, cx);
            }))
            .into_any_element()
    }

    fn section_status_entries(&self, section: Section) -> Vec<GitStatusEntry> {
        self.projected_entries_by_path
            .values()
            .flatten()
            .filter(|projected| projected.section == section)
            .filter_map(|projected| self.entries.get(projected.index)?.status_entry())
            .cloned()
            .collect()
    }

    fn entry_hover_listener(
        &self,
        ix: usize,
        cx: &Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static + use<> {
        let git_panel = cx.weak_entity();
        move |hovered, _, cx| {
            git_panel
                .update(cx, |this, cx| {
                    if *hovered {
                        this.source_control.hovered_entry = Some(ix);
                    } else if this.source_control.hovered_entry == Some(ix) {
                        this.source_control.hovered_entry = None;
                    }
                    cx.notify();
                })
                .ok();
        }
    }

    pub(super) fn render_source_control_entry(
        &self,
        ix: usize,
        entry: &GitStatusEntry,
        depth: usize,
        has_write_access: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = Palette::new(cx);
        let path_style = self.project.read(cx).path_style(cx);
        let tree_view = GitPanelSettings::get_global(cx).tree_view;
        let section = self.section_for_entry_index(ix);
        let (letter, color) = status_letter(entry.status, section, palette);
        let incoming = self.source_control.incoming_changes.get(&entry.repo_path);
        let status_label = status_label(letter, incoming.copied());
        let is_selected = self.source_control.selection_visible && self.selected_entry == Some(ix);
        let is_marked = self.marked_entries.contains(&entry.repo_path);
        let is_focused = self.focus_handle.is_focused(window);
        let is_staged_row = section == Some(Section::Staged);
        let show_actions = self.source_control.hovered_entry == Some(ix);
        let tooltip = entry.repo_path.display(path_style).to_string();

        h_flex()
            .id(("source-control-entry", ix))
            .h(ROW_HEIGHT)
            .w_full()
            .pl(px(15. + depth as f32 * 8.))
            .pr(px(11.))
            .gap(px(6.))
            .cursor_pointer()
            .map(|this| {
                if (is_selected || is_marked) && is_focused {
                    this.bg(palette.row_selected_focused)
                } else if is_selected || is_marked {
                    this.bg(palette.row_selected)
                } else {
                    this.hover(move |style| style.bg(palette.row_hover))
                }
            })
            .on_hover(self.entry_hover_listener(ix, cx))
            .child(file_label(
                &entry.repo_path,
                !tree_view,
                entry.status.is_deleted(),
                path_style,
                palette,
                cx,
            ))
            .when(show_actions, |this| {
                this.child(self.render_entry_actions(
                    ix,
                    entry,
                    is_staged_row,
                    has_write_access,
                    palette,
                    cx,
                ))
            })
            .child(status_text(status_label, color))
            .when(self.context_menu.is_none(), |this| {
                this.tooltip(Tooltip::text(tooltip))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.modifiers().shift {
                    let anchor_ix = this.selected_entry.unwrap_or(ix);
                    this.apply_range_gesture(anchor_ix, ix);
                    this.selected_entry = Some(ix);
                    cx.notify();
                } else if event.modifiers().secondary() {
                    this.toggle_mark(ix, cx);
                } else {
                    this.focus_handle.focus(window, cx);
                    this.show_source_control_selection();
                    this.clear_marks_and_select(ix, cx);
                    this.open_selected_entry_on_click(event.click_count() > 1, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.deploy_entry_context_menu(event.position, ix, window, cx);
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }

    fn render_entry_actions(
        &self,
        ix: usize,
        entry: &GitStatusEntry,
        is_staged_row: bool,
        has_write_access: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let stage_entry = entry.clone();
        let discard_entry = entry.clone();
        h_flex()
            .flex_none()
            .child(
                row_action(("open-entry", ix), "go-to-file", "Open File", palette).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear_marks_and_select(ix, cx);
                        this.view_file(&ViewFile, window, cx);
                    }),
                ),
            )
            .when(has_write_access && !is_staged_row, |this| {
                this.child(
                    row_action(("discard-entry", ix), "discard", "Discard Changes", palette)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.discard_source_control_entries(
                                vec![discard_entry.clone()],
                                window,
                                cx,
                            );
                        })),
                )
            })
            .when(has_write_access, |this| {
                let (icon, tooltip, intent) = if is_staged_row {
                    ("remove", "Unstage Changes", StageIntent::Unstage)
                } else {
                    ("add", "Stage Changes", StageIntent::Stage)
                };
                this.child(
                    row_action(("stage-entry", ix), icon, tooltip, palette).on_click(cx.listener(
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.toggle_staged_for_entry(
                                &GitListEntry::Status(stage_entry.clone()),
                                intent,
                                window,
                                cx,
                            );
                        },
                    )),
                )
            })
    }

    fn render_graph_pane_header(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let collapsed = self.source_control.graph_collapsed;
        let mode = if self.source_control.show_all {
            "All"
        } else {
            "Auto"
        };
        h_flex()
            .id("source-control-graph-header")
            .relative()
            .h(ROW_HEIGHT)
            .pt(px(1.))
            .flex_none()
            .pl(px(2.))
            .pr(px(11.))
            .gap(px(2.))
            .border_t_1()
            .border_color(palette.section_border)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.source_control.graph_collapsed = !this.source_control.graph_collapsed;
                cx.notify();
            }))
            .when(
                !collapsed && !self.source_control.changes_collapsed,
                |this| {
                    this.child(
                        div()
                            .id("source-control-graph-divider")
                            .absolute()
                            .top(px(-3.))
                            .left_0()
                            .w_full()
                            .h(px(5.))
                            .cursor_row_resize()
                            .on_drag(DraggedGraphDivider, |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.new(|_| DraggedGraphDivider)
                            })
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    )
                },
            )
            .child(codicon(
                if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                px(16.),
                palette.text,
            ))
            .child(
                div()
                    .flex_1()
                    .text_size(HEADER_FONT_SIZE)
                    .font_weight(FontWeight::MEDIUM)
                    .child("Graph"),
            )
            .child(
                h_flex()
                    .id("source-control-graph-refs")
                    .h(px(22.))
                    .px(px(5.))
                    .flex_none()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(move |style| style.bg(palette.toolbar_hover))
                    .text_size(HEADER_FONT_SIZE)
                    .child(mode)
                    .when_some(
                        self.menu_button_tooltip("Select branches shown in the graph"),
                        |this, tooltip| this.tooltip(Tooltip::text(tooltip)),
                    )
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.deploy_graph_refs_menu(event.position(), window, cx);
                    })),
            )
            .child(
                toolbar_button(
                    "source-control-graph-current",
                    "target",
                    "Go to Current History Item",
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.reveal_current_commit(cx);
                })),
            )
            .child(
                toolbar_button(
                    "source-control-graph-fetch",
                    "repo-fetch",
                    "Fetch From All Remotes",
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.fetch(true, window, cx);
                })),
            )
            .child(
                toolbar_button("source-control-graph-pull", "repo-pull", "Pull", palette).on_click(
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.pull(false, window, cx);
                    }),
                ),
            )
            .child(
                toolbar_button("source-control-graph-push", "repo-push", "Push", palette).on_click(
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.push(false, false, window, cx);
                    }),
                ),
            )
            .child(
                toolbar_button(
                    "source-control-graph-refresh",
                    "refresh",
                    "Refresh",
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.reload_source_control(window, cx);
                })),
            )
            .child(
                toolbar_button(
                    "source-control-graph-more",
                    "ellipsis",
                    self.menu_button_tooltip("More Actions…"),
                    palette,
                )
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.deploy_graph_menu(event.position(), window, cx);
                })),
            )
    }

    fn render_graph_pane(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let row_count = self.source_control.graph_items.len();
        let message = if self.active_repository.is_none() {
            Some("No repository found".into())
        } else if let Some(error) = self.source_control.graph_error.clone() {
            Some(error)
        } else if row_count == 0 {
            Some(
                if self
                    .source_control
                    .graph_key
                    .as_ref()
                    .is_none_or(|key| key.is_loading)
                {
                    "Loading…".into()
                } else {
                    "No commits yet".into()
                },
            )
        } else {
            None
        };

        v_flex()
            .w_full()
            .overflow_hidden()
            .map(|this| {
                if self.source_control.changes_collapsed {
                    this.flex_1().min_h_0()
                } else {
                    this.flex_none()
                        .h((self.source_control.graph_height - px(23.)).max(px(0.)))
                }
            })
            .map(|this| match message {
                Some(message) => {
                    let message: SharedString = message;
                    this.child(
                        div()
                            .pl(px(20.))
                            .text_color(palette.text.opacity(0.7))
                            .child(message),
                    )
                }
                None => this.child(
                    uniform_list(
                        "source-control-graph",
                        row_count,
                        cx.processor(move |this, range: Range<usize>, window, cx| {
                            range
                                .filter_map(|index| {
                                    this.render_graph_item(index, palette, window, cx)
                                })
                                .collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.source_control.graph_scroll_handle),
                ),
            })
    }

    fn render_graph_item(
        &self,
        index: usize,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match *self.source_control.graph_items.get(index)? {
            GraphItem::Row(row) => self.render_graph_row(index, row, palette, window, cx),
            GraphItem::File { row, file } => {
                self.render_graph_file(index, row, file, palette, window, cx)
            }
            GraphItem::Notice { row } => self.render_graph_notice(row, palette),
        }
    }

    fn graph_item_background(
        &self,
        index: usize,
        is_selected: bool,
        palette: Palette,
        window: &Window,
    ) -> Hsla {
        if is_selected && self.focus_handle.is_focused(window) {
            palette.row_selected_focused
        } else if is_selected {
            palette.row_selected
        } else if self.source_control.hovered_graph_item == Some(index) {
            palette.row_hover
        } else {
            palette.background
        }
    }

    fn graph_hover_listener(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static + use<> {
        let git_panel = cx.weak_entity();
        move |hovered, _, cx| {
            git_panel
                .update(cx, |this, cx| {
                    if *hovered {
                        this.source_control.hovered_graph_item = Some(index);
                    } else if this.source_control.hovered_graph_item == Some(index) {
                        this.source_control.hovered_graph_item = None;
                    }
                    cx.notify();
                })
                .ok();
        }
    }

    fn render_commit_file_lanes(
        &self,
        row: usize,
        palette: Palette,
    ) -> Option<impl IntoElement + use<>> {
        let graph = &self.source_control.rows.get(row)?.graph;
        let lanes = graph.output.clone();
        let commit_lane = graph.circle_index();
        let width = LANE_WIDTH * (lanes.len().max(1) as f32 + 1.);
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_commit_file_lanes(&lanes, commit_lane, bounds, palette, window);
                },
            )
            .w(px(width))
            .h(ROW_HEIGHT)
            .flex_none(),
        )
    }

    fn commit_hover_card(
        &self,
        commit: Arc<CommitData>,
        row_index: usize,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static + use<> {
        let repository = self.active_repository.clone();
        let workspace = self.workspace.clone();
        let scroll_handle = self.source_control.graph_scroll_handle.clone();
        let badges = self
            .source_control
            .rows
            .get(row_index)
            .map(CommitRow::all_badges)
            .unwrap_or_default();
        move |window, cx| {
            let Some(repository) = repository.clone() else {
                return Tooltip::simple(commit.subject.clone(), cx);
            };
            let panel_bounds = scroll_handle.0.borrow().base_handle.bounds();
            cx.new(|cx| {
                CommitHoverCard::new(
                    commit.clone(),
                    badges.clone(),
                    repository,
                    workspace.clone(),
                    panel_bounds,
                    window,
                    cx,
                )
            })
            .into()
        }
    }

    fn render_graph_notice(&self, row: usize, palette: Palette) -> Option<AnyElement> {
        let NodeId::Commit(sha) = self.source_control.rows.get(row)?.graph.id else {
            return None;
        };
        let message = match self.source_control.expanded_commits.get(&sha)? {
            CommitFiles::Loading { .. } => "Loading…".into(),
            CommitFiles::Loaded(_) => "No files changed".into(),
            CommitFiles::Unavailable(message) => message.clone(),
        };
        Some(
            h_flex()
                .h(ROW_HEIGHT)
                .w_full()
                .pr(px(11.))
                .children(self.render_commit_file_lanes(row, palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(palette.text.opacity(0.7))
                        .child(message),
                )
                .into_any_element(),
        )
    }

    fn render_graph_file(
        &self,
        index: usize,
        row: usize,
        file: usize,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (
            sha,
            ChangedFile {
                repo_path,
                status,
                stat,
            },
        ) = self.source_control.commit_file(row, file)?;
        let is_selected = matches!(
            &self.source_control.graph_selection,
            Some(GraphSelection::File(selected_sha, selected_path))
                if *selected_sha == sha && selected_path == repo_path
        );
        let background = self.graph_item_background(index, is_selected, palette, window);
        let project = self.project.read(cx);
        let path_style = project.path_style(cx);
        let project_path = (self.source_control.hovered_graph_item == Some(index))
            .then(|| {
                let repository = self.active_repository.as_ref()?.read(cx);
                existing_project_path(repository, project, repo_path, cx)
            })
            .flatten();
        let (letter, color) = commit_file_status(*status, palette);
        let is_deleted = *status == CommitFileStatus::Deleted;
        let tooltip = repo_path.display(path_style).to_string();

        Some(
            h_flex()
                .id(("source-control-commit-file", index))
                .h(ROW_HEIGHT)
                .w_full()
                .pr(px(11.))
                .cursor_pointer()
                .bg(background)
                .on_hover(self.graph_hover_listener(index, cx))
                .children(self.render_commit_file_lanes(row, palette))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(file_label(
                            repo_path, true, is_deleted, path_style, palette, cx,
                        ))
                        .when_some(project_path, |this, project_path| {
                            this.child(
                                row_action(
                                    ("open-commit-file", index),
                                    "go-to-file",
                                    "Open File",
                                    palette,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_project_path(project_path.clone(), window, cx);
                                    },
                                )),
                            )
                        })
                        .children(stat.map(|stat| changed_line_counts(stat, palette)))
                        .child(status_text(letter.to_string(), color)),
                )
                .when(self.context_menu.is_none(), |this| {
                    this.tooltip(Tooltip::text(tooltip))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.open_graph_file(row, file, window, cx);
                }))
                .into_any_element(),
        )
    }

    fn render_graph_row(
        &self,
        index: usize,
        row_index: usize,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = self.source_control.rows.get(row_index)?.clone();
        let id = row.graph.id;
        let is_head = row.graph.kind == RowKind::Head;
        let is_hovered = self.source_control.hovered_graph_item == Some(index);
        let is_selected =
            self.source_control.graph_selection == Some(GraphSelection::Row(row.graph.id));
        let background = self.graph_item_background(index, is_selected, palette, window);
        let hovered_commit = match id {
            NodeId::Commit(sha) if is_hovered => Some(sha),
            _ => None,
        };

        let mut commit = None;
        let (subject, description, tooltip) = match row.graph.id {
            NodeId::Incoming => (
                "Incoming Changes".into(),
                self.source_control
                    .graph_key
                    .as_ref()
                    .and_then(|key| key.upstream_name.clone()),
                Some("Commits on the remote that are not in the current branch"),
            ),
            NodeId::Outgoing => (
                "Outgoing Changes".into(),
                self.source_control
                    .graph_key
                    .as_ref()
                    .and_then(|key| key.branch_name.clone()),
                Some("Commits that have not been pushed yet"),
            ),
            NodeId::Commit(sha) => {
                let data = self
                    .active_repository
                    .as_ref()?
                    .update(cx, |repository, cx| {
                        match repository.fetch_commit_data(sha, false, cx) {
                            CommitDataState::Loaded(data) => Some(data.clone()),
                            CommitDataState::Loading(_) => None,
                        }
                    });
                match data {
                    Some(data) => {
                        let subject = data.subject.clone();
                        commit = Some(data);
                        (subject, None, None)
                    }
                    None => ("Loading…".into(), None, None),
                }
            }
        };

        let graph_width = LANE_WIDTH * (row.graph.lane_count() as f32 + 1.);
        let badges = row.badges.clone();
        let graph = row.graph;

        Some(
            h_flex()
                .id(("source-control-commit-row", index))
                .h(ROW_HEIGHT)
                .w_full()
                .pr(px(12.))
                .cursor_pointer()
                .bg(background)
                .on_hover(self.graph_hover_listener(index, cx))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            paint_graph_row(&graph, bounds, palette, background, window);
                        },
                    )
                    .w(px(graph_width))
                    .h(ROW_HEIGHT)
                    .flex_none(),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(px(6.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(is_head, |this| this.font_weight(FontWeight::SEMIBOLD))
                                .child(subject),
                        )
                        .when_some(description, |this, description| {
                            this.child(
                                div()
                                    .flex_none()
                                    .text_size(DESCRIPTION_FONT_SIZE)
                                    .text_color(palette.text.opacity(0.7))
                                    .child(description),
                            )
                        }),
                )
                .when(!badges.is_empty(), |this| {
                    this.child(render_ref_badges(badges, palette))
                })
                .when_some(hovered_commit, |this, sha| {
                    this.child(
                        row_action(
                            ("open-commit-changes", index),
                            "diff-multiple",
                            "Open Changes",
                            palette,
                        )
                        .ml(px(4.))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_graph_commit(sha, window, cx);
                            },
                        )),
                    )
                })
                .when_some(
                    tooltip.filter(|_| self.context_menu.is_none()),
                    |this, tooltip| this.tooltip(Tooltip::text(tooltip)),
                )
                .when_some(
                    commit.filter(|_| self.context_menu.is_none()),
                    |this, commit| {
                        this.hoverable_tooltip(self.commit_hover_card(commit, row_index))
                    },
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.toggle_graph_commit(id, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.deploy_graph_commit_menu(event.position, row_index, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element(),
        )
    }
}

fn render_ref_badges(badges: Vec<RefBadge>, palette: Palette) -> impl IntoElement {
    h_flex().flex_none().ml(px(4.)).gap(px(4.)).children(
        badges
            .into_iter()
            .enumerate()
            .map(|(index, badge)| render_ref_badge(badge, index == 0, palette)),
    )
}

fn render_ref_badge(badge: RefBadge, show_name: bool, palette: Palette) -> impl IntoElement {
    let (background, foreground) = match badge.color {
        Some(color) => (palette.lane(color), palette.background),
        None => (palette.badge, palette.badge_text),
    };
    h_flex()
        .h(px(18.))
        .rounded(px(9.))
        .bg(background)
        .text_color(foreground)
        .child(
            div()
                .p(px(1.))
                .child(codicon(badge.kind.icon(), px(16.), foreground)),
        )
        .when(show_name, |this| {
            this.child(
                div()
                    .max_w(px(104.))
                    .pr(px(4.))
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .child(badge.name),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(value: u8) -> Oid {
        Oid::from_bytes(&[value; 20]).expect("a 20 byte array is a valid object id")
    }

    fn commit(sha: u8, parent: u8, ref_names: &[&'static str]) -> Arc<InitialGraphCommitData> {
        Arc::new(InitialGraphCommitData {
            sha: oid(sha),
            parents: SmallVec::from_iter([oid(parent)]),
            ref_names: ref_names.iter().map(|name| (*name).into()).collect(),
        })
    }

    fn input(show_all: bool) -> GraphInput {
        GraphInput {
            commits: vec![
                commit(9, 5, &["origin/other"]),
                commit(8, 7, &["origin/master", "origin/HEAD"]),
                commit(7, 6, &[]),
                commit(6, 5, &["origin/AMAC-966"]),
                commit(5, 4, &["HEAD -> AMAC-966", "tag: v1"]),
            ],
            head: Some(oid(5)),
            branch_name: Some("AMAC-966".into()),
            upstream_name: Some("origin/AMAC-966".into()),
            base_name: Some("origin/master".into()),
            remote_branch_names: HashSet::from_iter([
                "origin/master".into(),
                "origin/AMAC-966".into(),
                "origin/other".into(),
            ]),
            show_all,
        }
    }

    fn badge_summary(output: &GraphOutput) -> Vec<(String, RefKind, Option<LaneColor>)> {
        output
            .rows
            .iter()
            .flat_map(|row| &row.badges)
            .map(|badge| (badge.name.to_string(), badge.kind, badge.color))
            .collect()
    }

    #[test]
    fn auto_mode_shows_only_the_current_remote_and_base_refs() {
        let output = build_graph(input(false));
        assert!(output.has_incoming);
        assert_eq!(output.remote, Some(oid(6)));
        assert_eq!(output.rows.len(), 5);
        assert_eq!(output.rows[3].graph.kind, RowKind::IncomingChanges);
        assert_eq!(output.rows[4].graph.kind, RowKind::Head);
        assert_eq!(
            badge_summary(&output),
            vec![
                (
                    "origin/master".into(),
                    RefKind::RemoteBranch,
                    Some(LaneColor::Base)
                ),
                (
                    "origin/AMAC-966".into(),
                    RefKind::RemoteBranch,
                    Some(LaneColor::Remote)
                ),
                ("AMAC-966".into(), RefKind::Head, Some(LaneColor::Local)),
            ]
        );
    }

    #[test]
    fn all_mode_includes_other_branches_and_tags() {
        let names: Vec<_> = badge_summary(&build_graph(input(true)))
            .into_iter()
            .map(|(name, _, _)| name)
            .collect();
        assert!(names.contains(&"origin/other".to_string()));
        assert!(names.contains(&"v1".to_string()));
    }

    #[test]
    fn expanded_commits_insert_their_files_below_the_commit() {
        let rows = build_graph(input(false)).rows;
        let changed_file = |path| ChangedFile {
            repo_path: RepoPath::new(path).expect("test path should be valid"),
            status: CommitFileStatus::Modified,
            stat: None,
        };
        let expanded_commits = HashMap::from_iter([
            (
                oid(8),
                CommitFiles::Loaded(Rc::from([changed_file("a.rs"), changed_file("b.rs")])),
            ),
            (oid(7), CommitFiles::Loaded(Rc::from([]))),
            (
                oid(6),
                CommitFiles::Loading {
                    _task: Task::ready(()),
                },
            ),
            (
                oid(200),
                CommitFiles::Loaded(Rc::from([changed_file("c.rs")])),
            ),
        ]);

        assert_eq!(
            graph_items(&rows, &expanded_commits),
            vec![
                GraphItem::Row(0),
                GraphItem::File { row: 0, file: 0 },
                GraphItem::File { row: 0, file: 1 },
                GraphItem::Row(1),
                GraphItem::Notice { row: 1 },
                GraphItem::Row(2),
                GraphItem::Notice { row: 2 },
                GraphItem::Row(3),
                GraphItem::Row(4),
            ]
        );
        assert_eq!(graph_items(&rows, &HashMap::default()).len(), rows.len());
    }

    #[test]
    fn dashed_circle_surrounds_its_center() {
        let path = dashed_circle(point(px(11.), px(11.)), 5.)
            .build()
            .expect("dashed circle should tessellate");
        assert!(path.vertices.len() > 30);
        assert!((path.bounds.origin.x - px(5.5)).abs() < px(0.3));
        assert!((path.bounds.size.width - px(11.)).abs() < px(0.3));
        assert!((path.bounds.size.height - px(11.)).abs() < px(0.3));
    }

    #[test]
    fn files_are_listed_before_nested_directories() {
        let expected = [
            "nohup.out",
            "config/packages/twig.yaml",
            "docs/CHANGELOG.md",
            "docs/orders/SOP_CONFIG_PRICE.md",
            "docs/sql/20261222120720.sql",
            "public/assets_custom/js/edit-order.js",
            "public/assets_custom/js/renderhtml.js",
            "public/assets_custom/js/common/price-group.js",
            "public/assets_custom/js/order/config-price-discount.js",
            "src/Controller/OrderController.php",
            "src/Controller/Api/ConfigPriceApiController.php",
            "src/Entity/OrderGiftSet.php",
        ];
        let mut paths: Vec<RepoPath> = expected
            .iter()
            .rev()
            .map(|path| RepoPath::new(path).expect("test path should be valid"))
            .collect();
        paths.sort_by(compare_paths);
        let sorted: Vec<_> = paths.iter().map(|path| path.as_unix_str()).collect();
        assert_eq!(sorted, expected);
    }

    #[test]
    fn status_letters_follow_the_section() {
        let palette = Palette {
            background: gpui::black(),
            text: gpui::black(),
            input_background: gpui::black(),
            input_border: gpui::black(),
            button: gpui::black(),
            button_hover: gpui::black(),
            button_text: gpui::black(),
            badge: gpui::black(),
            badge_text: gpui::black(),
            focus_border: gpui::black(),
            section_border: gpui::black(),
            row_hover: gpui::black(),
            row_selected: gpui::black(),
            row_selected_focused: gpui::black(),
            toolbar_hover: gpui::black(),
            modified: gpui::black(),
            added: gpui::black(),
            untracked: gpui::black(),
            deleted: gpui::black(),
            conflict: gpui::black(),
            local_ref: gpui::black(),
            remote_ref: gpui::black(),
        };
        let status = FileStatus::Tracked(git::status::TrackedStatus {
            index_status: StatusCode::Added,
            worktree_status: StatusCode::Modified,
        });
        assert_eq!(status_letter(status, Some(Section::Staged), palette).0, 'A');
        assert_eq!(
            status_letter(status, Some(Section::Unstaged), palette).0,
            'M'
        );
        assert_eq!(
            status_letter(FileStatus::Untracked, Some(Section::Unstaged), palette).0,
            'U'
        );
    }
}
