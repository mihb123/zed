use crate::{
    commit_view::{build_commit_file, worktree_id_for_repo_path},
    git_panel::{DiffTarget, GitStatusEntry},
    git_panel_settings::GitPanelSettings,
    git_status_icon,
    staged_diff::StagedDiffHunkRenderer,
    unstaged_diff::UnstagedDiffHunkRenderer,
};
use anyhow::{Context as _, Result};
use buffer_diff::{BufferDiffEvent, DiffHunkSecondaryStatus};
use editor::{
    DefaultDiffHunkRenderer, DiffHunkRenderer, DiffStyleControls, Direction, Editor, EditorEvent,
    EditorSettings, HiddenUnstagedDiffHunkRenderer, SplittableEditor, ToggleSplitDiff,
    actions::{GoToHunk, GoToPreviousHunk},
    file_status_label_color,
};
use file_icons::FileIcons;
use git::{
    Commit, Oid, Restore, StageAndNext, StageFile, ToggleStaged, UnstageAndNext, UnstageFile,
    repository::{CommitFileStatus, RepoPath},
    status::{FileStatus, StageStatus, StatusCode, TrackedStatus},
};
use gpui::{
    Action, AnyElement, App, AppContext as _, Context, Empty, Entity, EventEmitter, FocusHandle,
    Focusable, HighlightStyle, IntoElement, Render, Subscription, Task, WeakEntity, Window,
};
use language::{Anchor, Buffer, Capability, HighlightedText, OffsetRangeExt as _, Point};
use multi_buffer::{MultiBuffer, PathKey, excerpt_context_lines};
use project::{
    Project, ProjectPath,
    git_store::{Repository, RepositoryId},
};
use settings::{Settings, SettingsStore, StatusStyle};
use std::{
    any::{Any, TypeId},
    ops::Range,
    sync::Arc,
};
use ui::{ButtonLike, DiffStat, Divider, Tooltip, prelude::*};
use util::{
    ResultExt as _,
    paths::{PathExt as _, PathStyle},
};
use workspace::{
    Item, ItemHandle, ItemNavHistory, ToolbarItemEvent, ToolbarItemLocation, ToolbarItemView,
    Workspace,
    item::{ItemEvent, ItemSettings, SaveOptions},
    notifications::NotifyTaskExt,
    searchable::SearchableItemHandle,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommitFileRevision {
    pub(crate) sha: Oid,
    pub(crate) parent: Option<Oid>,
    pub(crate) status: CommitFileStatus,
}

impl CommitFileRevision {
    fn tab_title(&self, file_name: &str) -> String {
        let sha = self.sha.display_short();
        match (self.status, self.parent) {
            (CommitFileStatus::Modified, Some(parent)) => {
                let parent = parent.display_short();
                format!("{file_name} ({parent}) ↔ {file_name} ({sha})")
            }
            (CommitFileStatus::Deleted, _) => format!("{file_name} ({sha}) (Deleted)"),
            (CommitFileStatus::Added | CommitFileStatus::Modified, _) => {
                format!("{file_name} ({sha})")
            }
        }
    }

    fn file_status(&self) -> FileStatus {
        FileStatus::Tracked(TrackedStatus {
            index_status: match self.status {
                CommitFileStatus::Added => StatusCode::Added,
                CommitFileStatus::Modified => StatusCode::Modified,
                CommitFileStatus::Deleted => StatusCode::Deleted,
            },
            worktree_status: StatusCode::Unmodified,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DiffSource {
    WorkingCopy(DiffTarget),
    Commit(CommitFileRevision),
}

pub(crate) fn existing_project_path(
    repository: &Repository,
    project: &Project,
    repo_path: &RepoPath,
    cx: &App,
) -> Option<ProjectPath> {
    repository
        .repo_path_to_project_path(repo_path, cx)
        .filter(|project_path| project.entry_for_path(project_path, cx).is_some())
}

pub struct SoloDiffView {
    repository: Entity<Repository>,
    repository_id: RepositoryId,
    repo_path: RepoPath,
    source: DiffSource,
    file_buffer: Entity<Buffer>,
    buffer: Entity<Buffer>,
    diff: Entity<buffer_diff::BufferDiff>,
    editor: Entity<SplittableEditor>,
    workspace: WeakEntity<Workspace>,
    showing_full_file: bool,
    _settings_subscription: Subscription,
    _diff_subscription: Option<Subscription>,
}

fn tab_suffix(target: DiffTarget, status: Option<FileStatus>) -> Option<&'static str> {
    match target {
        DiffTarget::Uncommitted => None,
        DiffTarget::Staged => Some(match status {
            Some(FileStatus::Tracked(tracked)) if tracked.index_status == StatusCode::Deleted => {
                "(Deleted)"
            }
            _ => "(Index)",
        }),
        DiffTarget::Unstaged => Some(match status {
            Some(FileStatus::Untracked) => "(Untracked)",
            Some(FileStatus::Tracked(tracked)) => match tracked.worktree_status {
                StatusCode::Deleted => "(Deleted)",
                StatusCode::TypeChanged => "(Type changed)",
                _ => "(Working Tree)",
            },
            _ => "(Working Tree)",
        }),
    }
}

impl SoloDiffView {
    pub fn open_or_focus(
        entry: GitStatusEntry,
        target: DiffTarget,
        repository: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Entity<Self>>> {
        let Some(workspace_entity) = workspace.upgrade() else {
            return Task::ready(Err(anyhow::anyhow!("workspace was dropped")));
        };

        let source = DiffSource::WorkingCopy(target);
        let existing = workspace_entity.update(cx, |workspace, cx| {
            Self::activate_existing(
                &repository,
                &entry.repo_path,
                &source,
                workspace,
                window,
                cx,
            )
        });
        if let Some(existing) = existing {
            return Task::ready(Ok(existing));
        }

        let Some(project_path) = repository
            .read(cx)
            .repo_path_to_project_path(&entry.repo_path, cx)
        else {
            return Task::ready(Err(anyhow::anyhow!(
                "could not resolve repository path {:?}",
                entry.repo_path
            )));
        };

        let project = workspace_entity.read(cx).project().clone();
        let repo_path = entry.repo_path;
        window.spawn(cx, async move |cx| {
            let file_buffer = project
                .update(cx, |project, cx| {
                    project.open_buffer(project_path.clone(), cx)
                })
                .await?;
            let (diff, buffer) = match target {
                DiffTarget::Uncommitted => {
                    let diff = project
                        .update(cx, |project, cx| {
                            project.open_uncommitted_diff(file_buffer.clone(), cx)
                        })
                        .await?;
                    (diff, file_buffer.clone())
                }
                DiffTarget::Unstaged => {
                    let diff = project
                        .update(cx, |project, cx| {
                            project.open_unstaged_diff(file_buffer.clone(), cx)
                        })
                        .await?;
                    (diff, file_buffer.clone())
                }
                DiffTarget::Staged => {
                    project
                        .update(cx, |project, cx| {
                            project.open_staged_diff(file_buffer.clone(), cx)
                        })
                        .await?
                }
            };

            workspace_entity.update_in(cx, |workspace, window, cx| {
                let workspace_handle = cx.entity();
                let view = cx.new(|cx| {
                    Self::new(
                        project,
                        repository,
                        repo_path,
                        source,
                        file_buffer,
                        buffer,
                        diff,
                        workspace_handle,
                        window,
                        cx,
                    )
                });

                workspace.add_item_to_active_pane(Box::new(view.clone()), None, true, window, cx);
                view
            })
        })
    }

    pub(crate) fn open_commit_file(
        revision: CommitFileRevision,
        repo_path: RepoPath,
        repository: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Entity<Self>>> {
        let Some(workspace_entity) = workspace.upgrade() else {
            return Task::ready(Err(anyhow::anyhow!("workspace was dropped")));
        };

        let commit_sha = revision.sha.to_string();
        let source = DiffSource::Commit(revision);
        let existing = workspace_entity.update(cx, |workspace, cx| {
            Self::activate_existing(&repository, &repo_path, &source, workspace, window, cx)
        });
        if let Some(existing) = existing {
            return Task::ready(Ok(existing));
        }

        let project = workspace_entity.read(cx).project().clone();
        let language_registry = project.read(cx).languages().clone();
        let commit_diff = repository
            .read(cx)
            .load_commit_diff(commit_sha.clone(), false, cx);
        window.spawn(cx, async move |cx| {
            let file = commit_diff
                .await?
                .files
                .into_iter()
                .find(|file| file.path == repo_path)
                .with_context(|| format!("commit {commit_sha} does not change {repo_path:?}"))?;
            let worktree_id = cx
                .update(|_, cx| {
                    worktree_id_for_repo_path(repository.read(cx), project.read(cx), &repo_path, cx)
                })?
                .context("project has no worktrees")?;
            let (buffer, diff) =
                build_commit_file(file, &commit_sha, worktree_id, &language_registry, cx).await?;
            buffer.update(cx, |buffer, cx| {
                buffer.set_capability(Capability::ReadOnly, cx)
            });

            workspace_entity.update_in(cx, |workspace, window, cx| {
                let existing = Self::activate_existing(
                    &repository,
                    &repo_path,
                    &source,
                    workspace,
                    window,
                    cx,
                );
                if let Some(existing) = existing {
                    return existing;
                }

                let workspace_handle = cx.entity();
                let view = cx.new(|cx| {
                    Self::new(
                        project,
                        repository,
                        repo_path,
                        source,
                        buffer.clone(),
                        buffer,
                        diff,
                        workspace_handle,
                        window,
                        cx,
                    )
                });
                workspace.add_item_to_active_pane(Box::new(view.clone()), None, true, window, cx);
                view
            })
        })
    }

    fn activate_existing(
        repository: &Entity<Repository>,
        repo_path: &RepoPath,
        source: &DiffSource,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Option<Entity<Self>> {
        let existing = workspace
            .items_of_type::<SoloDiffView>(cx)
            .find(|item| item.read(cx).matches(repository, repo_path, source, cx))?;
        workspace.activate_item(&existing, true, true, window, cx);
        existing.focus_handle(cx).focus(window, cx);
        Some(existing)
    }

    fn new(
        project: Entity<Project>,
        repository: Entity<Repository>,
        repo_path: RepoPath,
        source: DiffSource,
        file_buffer: Entity<Buffer>,
        buffer: Entity<Buffer>,
        diff: Entity<buffer_diff::BufferDiff>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let repository_id = repository.read(cx).id;
        let is_commit = matches!(source, DiffSource::Commit(_));
        let showing_full_file = EditorSettings::get_global(cx).file_diff.show_full_file
            || (is_commit && Self::hunk_ranges(&buffer, &diff, cx).is_empty());
        let is_staged = source == DiffSource::WorkingCopy(DiffTarget::Staged);
        let multibuffer = cx
            .new(|cx| Self::build_multibuffer(buffer.clone(), diff.clone(), showing_full_file, cx));
        let editor = cx.new(|cx| {
            let editor = SplittableEditor::new(
                EditorSettings::get_global(cx).diff_view_style,
                multibuffer,
                project.clone(),
                workspace.clone(),
                window,
                cx,
            );
            let hunk_renderer: Arc<dyn DiffHunkRenderer> = match &source {
                DiffSource::WorkingCopy(DiffTarget::Uncommitted) => {
                    Arc::new(DefaultDiffHunkRenderer)
                }
                DiffSource::WorkingCopy(DiffTarget::Staged) => Arc::new(StagedDiffHunkRenderer),
                DiffSource::WorkingCopy(DiffTarget::Unstaged) => Arc::new(UnstagedDiffHunkRenderer),
                DiffSource::Commit(_) => Arc::new(HiddenUnstagedDiffHunkRenderer),
            };
            editor.set_diff_hunk_renderer(Some(hunk_renderer), cx);
            editor.rhs_editor().update(cx, |editor, cx| {
                editor.set_read_only(is_staged || is_commit);
                editor.set_should_serialize(false, cx);
                editor.set_show_diff_line_numbers(true, cx);
                editor.set_allow_git_diff_scrollbar_markers(showing_full_file, cx);
                let snapshot = editor.snapshot(window, cx);
                editor.go_to_hunk_before_or_after_position(
                    &snapshot,
                    language::Point::new(0, 0),
                    Direction::Next,
                    true,
                    window,
                    cx,
                );
            });
            editor
        });

        let mut previous_diff_view_style = EditorSettings::get_global(cx).diff_view_style;
        let settings_subscription =
            cx.observe_global_in::<SettingsStore>(window, move |this, window, cx| {
                let diff_view_style = EditorSettings::get_global(cx).diff_view_style;
                if diff_view_style != previous_diff_view_style {
                    this.editor.update(cx, |editor, cx| {
                        if editor.diff_view_style() != diff_view_style {
                            editor.toggle_split(&ToggleSplitDiff, window, cx);
                        }
                    });
                    previous_diff_view_style = diff_view_style;
                    cx.notify();
                }
            });

        let diff_subscription = is_staged.then(|| {
            cx.subscribe(&diff, |this, _, event, cx| match event {
                BufferDiffEvent::DiffChanged(_) => this.refresh_excerpts(cx),
                BufferDiffEvent::BaseTextChanged => {}
            })
        });

        Self {
            repository,
            repository_id,
            repo_path,
            source,
            file_buffer,
            buffer,
            diff,
            editor,
            workspace: workspace.downgrade(),
            showing_full_file,
            _settings_subscription: settings_subscription,
            _diff_subscription: diff_subscription,
        }
    }

    fn build_multibuffer(
        buffer: Entity<Buffer>,
        diff: Entity<buffer_diff::BufferDiff>,
        showing_full_file: bool,
        cx: &mut Context<MultiBuffer>,
    ) -> MultiBuffer {
        let (ranges, context_line_count) =
            Self::excerpt_ranges(&buffer, &diff, showing_full_file, cx);

        let mut multibuffer = MultiBuffer::without_headers(buffer.read(cx).capability());
        multibuffer.set_excerpts_for_buffer(buffer, ranges, context_line_count, cx);
        multibuffer.add_diff(diff, cx);
        multibuffer
    }

    fn excerpt_ranges(
        buffer: &Entity<Buffer>,
        diff: &Entity<buffer_diff::BufferDiff>,
        showing_full_file: bool,
        cx: &App,
    ) -> (Vec<Range<Point>>, u32) {
        if showing_full_file {
            (vec![Point::zero()..buffer.read(cx).max_point()], 0)
        } else {
            (
                Self::hunk_ranges(buffer, diff, cx),
                excerpt_context_lines(cx),
            )
        }
    }

    fn hunk_ranges(
        buffer: &Entity<Buffer>,
        diff: &Entity<buffer_diff::BufferDiff>,
        cx: &App,
    ) -> Vec<Range<Point>> {
        let buffer = buffer.read(cx);
        diff.read(cx)
            .snapshot(cx)
            .hunks_intersecting_range(
                Anchor::min_for_buffer(buffer.remote_id())
                    ..Anchor::max_for_buffer(buffer.remote_id()),
                buffer,
            )
            .map(|diff_hunk| diff_hunk.buffer_range.to_point(buffer))
            .collect()
    }

    fn set_showing_full_file(&mut self, showing_full_file: bool, cx: &mut Context<Self>) {
        if self.showing_full_file == showing_full_file {
            return;
        }

        self.showing_full_file = showing_full_file;
        self.editor.update(cx, |editor, cx| {
            editor.remove_excerpts_for_path(PathKey::for_buffer(&self.buffer, cx), cx);
            editor.rhs_editor().update(cx, |editor, cx| {
                editor.set_allow_git_diff_scrollbar_markers(showing_full_file, cx);
            });
        });
        self.refresh_excerpts(cx);
    }

    fn refresh_excerpts(&mut self, cx: &mut Context<Self>) {
        let (ranges, context_line_count) =
            Self::excerpt_ranges(&self.buffer, &self.diff, self.showing_full_file, cx);

        self.editor.update(cx, |editor, cx| {
            editor.update_excerpts_for_path(
                PathKey::for_buffer(&self.buffer, cx),
                self.buffer.clone(),
                ranges,
                context_line_count,
                self.diff.clone(),
                cx,
            );
        });
        cx.notify();
    }

    fn matches(
        &self,
        repository: &Entity<Repository>,
        repo_path: &RepoPath,
        source: &DiffSource,
        cx: &App,
    ) -> bool {
        self.repository_id == repository.read(cx).id
            && &self.repo_path == repo_path
            && &self.source == source
    }

    fn file_name(&self, cx: &App) -> String {
        self.file_buffer
            .read(cx)
            .file()
            .and_then(|file| {
                Some(
                    file.full_path(cx)
                        .file_name()?
                        .to_string_lossy()
                        .into_owned(),
                )
            })
            .unwrap_or_else(|| {
                self.repo_path
                    .as_ref()
                    .display(PathStyle::local())
                    .into_owned()
            })
    }

    fn file_status(&self, cx: &App) -> Option<FileStatus> {
        match &self.source {
            DiffSource::Commit(revision) => Some(revision.file_status()),
            DiffSource::WorkingCopy(_) => self
                .repository
                .read(cx)
                .status_for_path(&self.repo_path)
                .map(|entry| entry.status),
        }
    }

    fn is_read_only(&self) -> bool {
        match self.source {
            DiffSource::WorkingCopy(DiffTarget::Staged) | DiffSource::Commit(_) => true,
            DiffSource::WorkingCopy(DiffTarget::Uncommitted | DiffTarget::Unstaged) => false,
        }
    }

    fn original_project_path(&self, cx: &App) -> Option<ProjectPath> {
        let workspace = self.workspace.upgrade()?;
        let project = workspace.read(cx).project().read(cx);
        existing_project_path(self.repository.read(cx), project, &self.repo_path, cx)
    }

    pub(crate) fn open_original_file(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_path) = self.original_project_path(cx) else {
            return;
        };
        self.workspace
            .update(cx, |workspace, cx| {
                workspace
                    .open_path(project_path, None, true, window, cx)
                    .detach_and_notify_err(self.workspace.clone(), window, cx);
            })
            .log_err();
    }

    fn button_states(&self, target: DiffTarget, cx: &App) -> SoloDiffButtonStates {
        let editor = self.editor.read(cx).rhs_editor().read(cx);
        let multibuffer = editor.buffer().read(cx);
        let snapshot = multibuffer.snapshot(cx);
        let prev_next = snapshot.diff_hunks().next().is_some();
        let mut selection = true;

        let mut ranges = editor
            .selections
            .disjoint_anchor_ranges()
            .collect::<Vec<_>>();
        if !ranges.iter().any(|range| range.start != range.end) {
            selection = false;
            let anchor = editor.selections.newest_anchor().head();
            if let Some((_, excerpt_range)) = snapshot.excerpt_containing(anchor..anchor)
                && let Some(range) = snapshot
                    .anchor_in_buffer(excerpt_range.context.start)
                    .zip(snapshot.anchor_in_buffer(excerpt_range.context.end))
                    .map(|(start, end)| start..end)
            {
                ranges = vec![range];
            } else {
                ranges = Vec::new();
            }
        }

        let mut stage = false;
        let mut unstage = false;
        for hunk in editor.diff_hunks_in_ranges(&ranges, &snapshot) {
            match target {
                DiffTarget::Uncommitted => {}
                DiffTarget::Staged => {
                    unstage = true;
                    continue;
                }
                DiffTarget::Unstaged => {
                    stage = true;
                    continue;
                }
            }
            match hunk.status.secondary {
                DiffHunkSecondaryStatus::HasSecondaryHunk
                | DiffHunkSecondaryStatus::SecondaryHunkAdditionPending => {
                    stage = true;
                }
                DiffHunkSecondaryStatus::OverlapsWithSecondaryHunk => {
                    stage = true;
                    unstage = true;
                }
                DiffHunkSecondaryStatus::NoSecondaryHunk
                | DiffHunkSecondaryStatus::SecondaryHunkRemovalPending => {
                    unstage = true;
                }
            }
        }

        let stage_status = self
            .repository
            .read(cx)
            .status_for_path(&self.repo_path)
            .map(|entry| entry.status.staging())
            .unwrap_or(StageStatus::Unstaged);

        SoloDiffButtonStates {
            stage,
            unstage,
            restore: (stage || unstage) && target != DiffTarget::Staged,
            prev_next,
            selection,
            stage_file: stage_status.has_unstaged(),
            unstage_file: stage_status.has_staged(),
        }
    }

    fn dispatch_action(&self, action: &dyn Action, window: &mut Window, cx: &mut App) {
        self.focus_handle(cx).focus(window, cx);
        let action = action.boxed_clone();
        cx.defer(move |cx| {
            cx.dispatch_action(action.as_ref());
        });
    }

    fn change_file_stage(&self, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        let repository = self.repository.clone();
        let repo_path = self.repo_path.clone();
        let workspace = self.workspace.clone();
        let task = cx.spawn(async move |_, cx| {
            repository
                .update(cx, |repository, cx| {
                    if stage {
                        repository.stage_entries(vec![repo_path], cx)
                    } else {
                        repository.unstage_entries(vec![repo_path], cx)
                    }
                })
                .await
                .with_context(|| {
                    if stage {
                        "failed to stage file"
                    } else {
                        "failed to unstage file"
                    }
                })
        });
        task.detach_and_notify_err(workspace, window, cx);
    }
}

impl EventEmitter<EditorEvent> for SoloDiffView {}

impl Focusable for SoloDiffView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Item for SoloDiffView {
    type Event = EditorEvent;

    fn tab_icon(&self, _window: &Window, cx: &App) -> Option<Icon> {
        ItemSettings::get_global(cx)
            .file_icons
            .then(|| FileIcons::get_icon(self.repo_path.as_std_path(), cx))
            .flatten()
            .map(Icon::from_path)
            .or_else(|| Some(Icon::new(IconName::Diff).color(Color::Muted)))
    }

    fn tab_content_text(&self, _detail: usize, cx: &App) -> SharedString {
        let file_name = self.file_name(cx);
        match &self.source {
            DiffSource::Commit(revision) => revision.tab_title(&file_name).into(),
            DiffSource::WorkingCopy(target) => match tab_suffix(*target, self.file_status(cx)) {
                Some(suffix) => format!("{file_name} {suffix}").into(),
                None => file_name.into(),
            },
        }
    }

    fn suggested_filename(&self, cx: &App) -> SharedString {
        self.file_name(cx).into()
    }

    fn capability(&self, _: &App) -> Capability {
        if self.is_read_only() {
            Capability::ReadOnly
        } else {
            Capability::ReadWrite
        }
    }

    fn tab_tooltip_text(&self, cx: &App) -> Option<SharedString> {
        let path = self
            .file_buffer
            .read(cx)
            .file()
            .map(|file| file.full_path(cx).compact().to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                self.repo_path
                    .as_ref()
                    .display(PathStyle::local())
                    .into_owned()
            });
        Some(match &self.source {
            DiffSource::Commit(revision) => {
                format!("{path} ({})", revision.sha.display_short()).into()
            }
            DiffSource::WorkingCopy(target) => match tab_suffix(*target, self.file_status(cx)) {
                Some(suffix) => format!("{path} {suffix}").into(),
                None => path.into(),
            },
        })
    }

    fn to_item_events(event: &EditorEvent, f: &mut dyn FnMut(ItemEvent)) {
        Editor::to_item_events(event, f)
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        Some("Solo Diff View Opened")
    }

    fn deactivated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.deactivated(window, cx);
    }

    fn act_as_type<'a>(
        &'a self,
        type_id: TypeId,
        self_handle: &'a Entity<Self>,
        cx: &'a App,
    ) -> Option<gpui::AnyEntity> {
        if type_id == TypeId::of::<Self>() {
            Some(self_handle.clone().into())
        } else if type_id == TypeId::of::<SplittableEditor>() {
            None
        } else {
            self.editor.act_as_type(type_id, cx)
        }
    }

    fn as_searchable(&self, _: &Entity<Self>, _: &App) -> Option<Box<dyn SearchableItemHandle>> {
        Some(Box::new(self.editor.clone()))
    }

    fn for_each_project_item(
        &self,
        cx: &App,
        f: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem),
    ) {
        self.editor.for_each_project_item(cx, f)
    }

    fn active_project_path(&self, cx: &App) -> Option<ProjectPath> {
        self.editor.read(cx).active_project_path(cx)
    }

    fn set_nav_history(
        &mut self,
        nav_history: ItemNavHistory,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.rhs_editor().update(cx, |editor, _| {
                editor.set_nav_history(Some(nav_history));
            })
        });
    }

    fn navigate(
        &mut self,
        data: Arc<dyn Any + Send>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.editor.update(cx, |editor, cx| {
            editor
                .rhs_editor()
                .update(cx, |editor, cx| editor.navigate(data, window, cx))
        })
    }

    fn breadcrumb_location(&self, _: &App) -> ToolbarItemLocation {
        ToolbarItemLocation::PrimaryLeft
    }

    fn breadcrumbs(&self, cx: &App) -> Option<(Vec<HighlightedText>, Option<gpui::Font>)> {
        let text: SharedString = self
            .repo_path
            .as_ref()
            .display(PathStyle::local())
            .into_owned()
            .into();

        // When the git panel is set to convey status via label color rather
        // than an icon, tint the whole path like multibuffer headers do.
        let mut highlights = Vec::new();
        if GitPanelSettings::get_global(cx).status_style == StatusStyle::LabelColor
            && let Some(status) = self.file_status(cx)
        {
            highlights.push((
                0..text.len(),
                HighlightStyle::color(file_status_label_color(Some(status)).color(cx)),
            ));
        }

        Some((
            vec![HighlightedText { text, highlights }],
            Some(
                theme_settings::ThemeSettings::get_global(cx)
                    .buffer_font
                    .clone(),
            ),
        ))
    }

    fn added_to_workspace(
        &mut self,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.rhs_editor().update(cx, |editor, cx| {
                editor.added_to_workspace(workspace, window, cx)
            })
        });
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.is_read_only() && self.editor.read(cx).rhs_editor().read(cx).can_save(cx)
    }

    fn save(
        &mut self,
        options: SaveOptions,
        project: Entity<Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.editor.save(options, project, window, cx)
    }
}

impl Render for SoloDiffView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.editor.clone()
    }
}

pub struct SoloDiffStyleToolbar {
    solo_diff: Option<WeakEntity<SoloDiffView>>,
}

pub struct SoloDiffGitToolbar {
    solo_diff: Option<WeakEntity<SoloDiffView>>,
}

impl SoloDiffStyleToolbar {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self { solo_diff: None }
    }

    fn solo_diff(&self) -> Option<Entity<SoloDiffView>> {
        self.solo_diff.as_ref()?.upgrade()
    }

    fn toggle_showing_full_file(&mut self, cx: &mut Context<Self>) {
        if let Some(solo_diff) = self.solo_diff() {
            solo_diff.update(cx, |solo_diff, cx| {
                solo_diff.set_showing_full_file(!solo_diff.showing_full_file, cx);
            });
        }
    }
}

impl EventEmitter<ToolbarItemEvent> for SoloDiffStyleToolbar {}

impl ToolbarItemView for SoloDiffStyleToolbar {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        self.solo_diff = active_pane_item
            .and_then(|item| item.act_as::<SoloDiffView>(cx))
            .map(|entity| entity.downgrade());
        if self.solo_diff.is_some() {
            ToolbarItemLocation::PrimaryLeft
        } else {
            ToolbarItemLocation::Hidden
        }
    }
}

impl Render for SoloDiffStyleToolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(solo_diff) = self.solo_diff() else {
            return Empty.into_any_element();
        };

        let (editor_entity, showing_full_file, status) = {
            let solo_diff = solo_diff.read(cx);
            (
                solo_diff.editor.clone(),
                solo_diff.showing_full_file,
                solo_diff.file_status(cx),
            )
        };

        let show_status_icon =
            GitPanelSettings::get_global(cx).status_style != StatusStyle::LabelColor;

        let (expand_icon, expand_tooltip) = if showing_full_file {
            (IconName::ChevronDownUp, "Show Changes Only")
        } else {
            (IconName::ChevronUpDown, "Show Full File")
        };

        h_flex()
            .pl_0p5()
            .gap_1()
            .child(
                IconButton::new("solo-diff-toggle-excerpts", expand_icon)
                    .icon_size(IconSize::Small)
                    .tooltip(Tooltip::text(expand_tooltip))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_showing_full_file(cx);
                    })),
            )
            .child(DiffStyleControls::new(editor_entity))
            .child(Divider::vertical().mr_1())
            .when_some(
                show_status_icon.then_some(status).flatten(),
                |this, status| this.child(git_status_icon(status)),
            )
            .into_any_element()
    }
}

impl SoloDiffGitToolbar {
    pub fn new(_: &mut Context<Self>) -> Self {
        Self { solo_diff: None }
    }

    fn solo_diff(&self) -> Option<Entity<SoloDiffView>> {
        self.solo_diff.as_ref()?.upgrade()
    }

    fn dispatch_action(&self, action: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(solo_diff) = self.solo_diff() {
            solo_diff.update(cx, |solo_diff, cx| {
                solo_diff.dispatch_action(action, window, cx);
            });
        }
    }

    fn stage_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(solo_diff) = self.solo_diff() {
            solo_diff.update(cx, |solo_diff, cx| {
                solo_diff.change_file_stage(true, window, cx);
            });
        }
    }

    fn unstage_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(solo_diff) = self.solo_diff() {
            solo_diff.update(cx, |solo_diff, cx| {
                solo_diff.change_file_stage(false, window, cx);
            });
        }
    }
}

impl SoloDiffGitToolbar {
    fn render_hunk_navigation(
        &self,
        has_hunks: bool,
        focus_handle: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        h_group_sm()
            .child(
                IconButton::new("up", IconName::ArrowUp)
                    .icon_size(IconSize::Small)
                    .disabled(!has_hunks)
                    .tooltip(Tooltip::for_action_title_in(
                        "Go to Previous Hunk",
                        &GoToPreviousHunk,
                        focus_handle,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dispatch_action(&GoToPreviousHunk, window, cx)
                    })),
            )
            .child(
                IconButton::new("down", IconName::ArrowDown)
                    .icon_size(IconSize::Small)
                    .disabled(!has_hunks)
                    .tooltip(Tooltip::for_action_title_in(
                        "Go to Next Hunk",
                        &GoToHunk,
                        focus_handle,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dispatch_action(&GoToHunk, window, cx)
                    })),
            )
    }

    fn render_commit_controls(
        &self,
        solo_diff: &Entity<SoloDiffView>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus_handle = solo_diff.focus_handle(cx);
        let (has_original, has_hunks, (added, removed)) = {
            let solo_diff = solo_diff.read(cx);
            let editor = solo_diff.editor.read(cx).rhs_editor().read(cx);
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            (
                solo_diff.original_project_path(cx).is_some(),
                snapshot.diff_hunks().next().is_some(),
                snapshot.total_changed_lines(),
            )
        };
        let (icon_color, tooltip) = if has_original {
            (Color::Default, "Open File")
        } else {
            (Color::Disabled, "File No Longer Exists in the Project")
        };

        h_flex()
            .my_neg_1()
            .py_1()
            .gap_1p5()
            .child(DiffStat::new(
                "solo-diff-stat",
                added as usize,
                removed as usize,
            ))
            .child(Divider::vertical().ml_1())
            .child(
                ButtonLike::new("open-original-file")
                    .disabled(!has_original)
                    .tooltip(Tooltip::text(tooltip))
                    .child(
                        Icon::from_path("icons/codicons/go-to-file.svg")
                            .size(IconSize::Small)
                            .color(icon_color),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(solo_diff) = this.solo_diff() {
                            solo_diff.update(cx, |solo_diff, cx| {
                                solo_diff.open_original_file(window, cx);
                            });
                        }
                    })),
            )
            .child(self.render_hunk_navigation(has_hunks, &focus_handle, cx))
            .into_any_element()
    }
}

impl EventEmitter<ToolbarItemEvent> for SoloDiffGitToolbar {}

impl ToolbarItemView for SoloDiffGitToolbar {
    fn set_active_pane_item(
        &mut self,
        active_pane_item: Option<&dyn ItemHandle>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        self.solo_diff = active_pane_item
            .and_then(|item| item.act_as::<SoloDiffView>(cx))
            .map(|entity| entity.downgrade());
        if self.solo_diff.is_some() {
            ToolbarItemLocation::PrimaryRight
        } else {
            ToolbarItemLocation::Hidden
        }
    }
}

struct SoloDiffButtonStates {
    stage: bool,
    unstage: bool,
    restore: bool,
    prev_next: bool,
    selection: bool,
    stage_file: bool,
    unstage_file: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use git::status::TrackedStatus;
    use gpui::TestAppContext;
    use multi_buffer::MultiBufferRow;

    #[test]
    fn test_tab_suffix_names_the_compared_side() {
        let tracked = |index_status, worktree_status| {
            Some(FileStatus::Tracked(TrackedStatus {
                index_status,
                worktree_status,
            }))
        };
        let partially_staged = tracked(StatusCode::Modified, StatusCode::Modified);
        let deleted_after_staging = tracked(StatusCode::Added, StatusCode::Deleted);
        let staged_deletion = tracked(StatusCode::Deleted, StatusCode::Unmodified);

        for (target, status, expected) in [
            (DiffTarget::Uncommitted, partially_staged, None),
            (DiffTarget::Staged, partially_staged, Some("(Index)")),
            (
                DiffTarget::Unstaged,
                partially_staged,
                Some("(Working Tree)"),
            ),
            (DiffTarget::Staged, deleted_after_staging, Some("(Index)")),
            (
                DiffTarget::Unstaged,
                deleted_after_staging,
                Some("(Deleted)"),
            ),
            (DiffTarget::Staged, staged_deletion, Some("(Deleted)")),
            (
                DiffTarget::Unstaged,
                Some(FileStatus::Untracked),
                Some("(Untracked)"),
            ),
        ] {
            assert_eq!(tab_suffix(target, status), expected);
        }
    }

    #[test]
    fn test_commit_tab_title_names_both_revisions() {
        let sha = Oid::from_bytes(&[0x6f; 20]).expect("valid object id");
        let parent = Oid::from_bytes(&[0x2b; 20]).expect("valid object id");
        for (status, parent, expected) in [
            (
                CommitFileStatus::Modified,
                Some(parent),
                "a.jsx (2b2b2b2) ↔ a.jsx (6f6f6f6)",
            ),
            (CommitFileStatus::Added, Some(parent), "a.jsx (6f6f6f6)"),
            (CommitFileStatus::Added, None, "a.jsx (6f6f6f6)"),
            (
                CommitFileStatus::Deleted,
                Some(parent),
                "a.jsx (6f6f6f6) (Deleted)",
            ),
        ] {
            let revision = CommitFileRevision {
                sha,
                parent,
                status,
            };
            assert_eq!(revision.tab_title("a.jsx"), expected);
        }
    }

    #[gpui::test]
    fn test_changes_only_multibuffer_has_one_buffer_and_expand_controls(cx: &mut TestAppContext) {
        let base_text = (0..20)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let current_text = base_text.replace("line 10", "changed line 10");
        let buffer = cx.new(|cx| Buffer::local(current_text, cx));
        let diff = cx.new(|cx| {
            buffer_diff::BufferDiff::new_with_base_text(
                &base_text,
                &buffer.read(cx).text_snapshot(),
                cx,
            )
        });
        let multibuffer = cx.new(|cx| SoloDiffView::build_multibuffer(buffer, diff, false, cx));

        let (is_singleton, buffer_count, has_expand_controls) =
            multibuffer.update(cx, |multibuffer, cx| {
                (
                    multibuffer.is_singleton(),
                    multibuffer.snapshot(cx).all_buffer_ids().count(),
                    multibuffer
                        .snapshot(cx)
                        .row_infos(MultiBufferRow(0))
                        .any(|row| row.expand_info.is_some()),
                )
            });

        assert!(!is_singleton);
        assert_eq!(buffer_count, 1);
        assert!(has_expand_controls);
    }
}

impl Render for SoloDiffGitToolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(solo_diff) = self.solo_diff() else {
            return gpui::Empty.into_any_element();
        };

        let DiffSource::WorkingCopy(target) = solo_diff.read(cx).source else {
            return self.render_commit_controls(&solo_diff, cx);
        };

        let focus_handle = solo_diff.focus_handle(cx);
        let solo_diff = solo_diff.read(cx);
        let button_states = solo_diff.button_states(target, cx);
        let status_entry = solo_diff
            .repository
            .read(cx)
            .status_for_path(&solo_diff.repo_path);
        let diff_stat = status_entry.and_then(|entry| entry.diff_stat);

        h_flex()
            .my_neg_1()
            .py_1()
            .gap_1p5()
            .flex_wrap()
            .justify_between()
            .children(diff_stat.map(|stat| {
                DiffStat::new("solo-diff-stat", stat.added as usize, stat.deleted as usize)
            }))
            .child(Divider::vertical().ml_1())
            .child(self.render_hunk_navigation(button_states.prev_next, &focus_handle, cx))
            .child(Divider::vertical())
            .child(
                h_group_sm()
                    .when(button_states.selection, |el| {
                        el.child(
                            Button::new("stage", "Toggle Staged")
                                .disabled(!button_states.stage && !button_states.unstage)
                                .tooltip(Tooltip::for_action_title_in(
                                    "Toggle Staged",
                                    &ToggleStaged,
                                    &focus_handle,
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dispatch_action(&ToggleStaged, window, cx)
                                })),
                        )
                    })
                    .when(!button_states.selection, |el| {
                        el.child(
                            Button::new("stage", "Stage")
                                .disabled(!button_states.stage)
                                .tooltip(Tooltip::for_action_title_in(
                                    "Stage and Go to Next Hunk",
                                    &StageAndNext,
                                    &focus_handle,
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dispatch_action(&StageAndNext, window, cx)
                                })),
                        )
                        .child(
                            Button::new("unstage", "Unstage")
                                .disabled(!button_states.unstage)
                                .tooltip(Tooltip::for_action_title_in(
                                    "Unstage and Go to Next Hunk",
                                    &UnstageAndNext,
                                    &focus_handle,
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dispatch_action(&UnstageAndNext, window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("restore", "Restore")
                            .tooltip(Tooltip::for_action_title_in(
                                "Restore selected hunk",
                                &Restore,
                                &focus_handle,
                            ))
                            .disabled(!button_states.restore)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dispatch_action(&Restore, window, cx)
                            })),
                    ),
            )
            .child(Divider::vertical())
            .child(h_group_sm().child(if button_states.stage_file {
                Button::new("stage-file", "Stage All")
                    .width(rems_from_px(80_f32))
                    .disabled(!button_states.stage_file)
                    .tooltip(Tooltip::for_action_title_in(
                        "Stage All",
                        &StageFile,
                        &focus_handle,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.stage_file(window, cx)))
            } else {
                Button::new("unstage-file", "Unstage All")
                    .width(rems_from_px(80_f32))
                    .disabled(!button_states.unstage_file)
                    .tooltip(Tooltip::for_action_title_in(
                        "Unstage All",
                        &UnstageFile,
                        &focus_handle,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| this.unstage_file(window, cx)))
            }))
            .child(Divider::vertical())
            .child(
                Button::new("commit", "Commit")
                    .tooltip(Tooltip::for_action_title_in(
                        "Commit",
                        &Commit,
                        &focus_handle,
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dispatch_action(&Commit, window, cx);
                    })),
            )
            .into_any_element()
    }
}
