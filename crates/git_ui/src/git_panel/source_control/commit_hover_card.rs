use super::*;
use editor::hover_markdown_style;
use markdown::{Markdown, MarkdownElement};
use ui::CopyButton;

const CARD_WIDTH: Pixels = px(520.);
const CARD_GAP: Pixels = px(4.);
const SECTION_PADDING: Pixels = px(8.);
const LINE_HEIGHT: Pixels = px(20.);
const MAX_MESSAGE_HEIGHT: Pixels = px(220.);
const MAX_FILES_HEIGHT: Pixels = px(200.);
const MAX_LISTED_FILES: usize = 100;
const STAT_BAR_WIDTH: usize = 16;

pub(super) struct CommitHoverCard {
    commit: Arc<CommitData>,
    description: Option<Entity<Markdown>>,
    badges: Vec<RefBadge>,
    files: CommitFiles,
    repository: WeakEntity<Repository>,
    workspace: WeakEntity<Workspace>,
    left_offset: Option<Pixels>,
}

impl CommitHoverCard {
    pub(super) fn new(
        commit: Arc<CommitData>,
        badges: Vec<RefBadge>,
        repository: Entity<Repository>,
        workspace: WeakEntity<Workspace>,
        panel_bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let languages = workspace
            .read_with(cx, |workspace, cx| {
                workspace.project().read(cx).languages().clone()
            })
            .ok();
        let description = description(&commit)
            .map(|text| cx.new(|cx| Markdown::new(text.into(), languages, None, cx)));

        let changed_files = load_commit_files(&repository, commit.sha, cx);
        let task = cx.spawn(async move |this, cx| {
            let files = changed_files.await;
            this.update(cx, |this, cx| {
                this.files = files;
                cx.notify();
            })
            .ok();
        });

        Self {
            commit,
            description,
            badges,
            files: CommitFiles::Loading { _task: task },
            repository: repository.downgrade(),
            workspace,
            left_offset: offset_beside_panel(
                panel_bounds.right(),
                window.mouse_position().x,
                window.viewport_size().width,
            ),
        }
    }

    fn render_header(&self, palette: Palette, cx: &App) -> impl IntoElement {
        let accent = cx.theme().colors().text_accent;
        h_flex()
            .px(SECTION_PADDING)
            .pt(px(6.))
            .gap(px(4.))
            .flex_wrap()
            .child(codicon("account", px(16.), palette.text))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accent)
                    .child(self.commit.author_name.clone()),
            )
            .children(commit_date(self.commit.commit_timestamp).map(|date| {
                h_flex()
                    .gap(px(4.))
                    .child(codicon("history", px(16.), palette.text.opacity(0.8)))
                    .child(div().text_color(palette.text.opacity(0.8)).child(date))
            }))
    }

    fn render_message(&self, window: &Window, cx: &App) -> impl IntoElement {
        let mut style = hover_markdown_style(window, cx);
        style.base_text_style.font_family = FONT_FAMILY.into();
        v_flex()
            .id("commit-hover-message")
            .px(SECTION_PADDING)
            .py(px(6.))
            .gap(px(4.))
            .max_h(MAX_MESSAGE_HEIGHT)
            .overflow_y_scroll()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.commit.subject.clone()),
            )
            .children(
                self.description
                    .clone()
                    .map(|description| MarkdownElement::new(description, style)),
            )
    }

    fn render_changes(&self, palette: Palette, cx: &App) -> AnyElement {
        let section = v_flex()
            .px(SECTION_PADDING)
            .py(px(5.))
            .gap(px(3.))
            .border_t_1()
            .border_color(cx.theme().colors().border_variant);
        let muted = palette.text.opacity(0.7);
        let files = match &self.files {
            CommitFiles::Loaded(files) => files,
            CommitFiles::Loading { .. } => {
                return section
                    .text_color(muted)
                    .child("Loading changes…")
                    .into_any_element();
            }
            CommitFiles::Unavailable(message) => {
                return section
                    .text_color(muted)
                    .child(message.clone())
                    .into_any_element();
            }
        };

        let (added, deleted) = total_changed_lines(files);
        let file_count = match files.len() {
            1 => "1 file changed".to_string(),
            count => format!("{count} files changed"),
        };
        let hidden_files = files.len().saturating_sub(MAX_LISTED_FILES);

        section
            .child(
                h_flex()
                    .gap(px(5.))
                    .child(file_count)
                    .when(added > 0, |this| {
                        let noun = if added == 1 {
                            "insertion"
                        } else {
                            "insertions"
                        };
                        this.child(
                            div()
                                .text_color(palette.added)
                                .child(format!("{added} {noun}(+)")),
                        )
                    })
                    .when(deleted > 0, |this| {
                        let noun = if deleted == 1 {
                            "deletion"
                        } else {
                            "deletions"
                        };
                        this.child(
                            div()
                                .text_color(palette.deleted)
                                .child(format!("{deleted} {noun}(-)")),
                        )
                    }),
            )
            .when(!files.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id("commit-hover-files")
                        .max_h(MAX_FILES_HEIGHT)
                        .overflow_y_scroll()
                        .children(self.render_file_stats(files, palette, cx))
                        .when(hidden_files > 0, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .text_color(muted)
                                    .child(format!("… and {hidden_files} more files")),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn render_file_stats(
        &self,
        files: &[ChangedFile],
        palette: Palette,
        cx: &App,
    ) -> Vec<AnyElement> {
        let code_font = gpui::Font {
            features: gpui::FontFeatures::disable_ligatures(),
            ..theme_settings::ThemeSettings::get_global(cx)
                .buffer_font
                .clone()
        };
        let path_style = self
            .workspace
            .read_with(cx, |workspace, cx| {
                workspace.project().read(cx).path_style(cx)
            })
            .unwrap_or(PathStyle::local());
        let files = files.get(..MAX_LISTED_FILES).unwrap_or(files);
        stat_columns(files)
            .into_iter()
            .zip(files)
            .map(|(columns, file)| {
                h_flex()
                    .flex_none()
                    .h(LINE_HEIGHT)
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_x_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_color(palette.text.opacity(0.85))
                            .when(file.status == CommitFileStatus::Deleted, |this| {
                                this.line_through()
                            })
                            .child(file.repo_path.display(path_style).to_string()),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .font(code_font.clone())
                            .text_size(px(12.))
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .text_color(palette.text.opacity(0.7))
                                    .child(columns.count),
                            )
                            .child(div().text_color(palette.added).child(columns.added))
                            .child(div().text_color(palette.deleted).child(columns.deleted))
                            .child(columns.padding),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn render_footer(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let accent = colors.text_accent;
        let sha = self.commit.sha;
        h_flex()
            .px(SECTION_PADDING)
            .py(px(4.))
            .gap(px(6.))
            .flex_wrap()
            .border_t_1()
            .border_color(colors.border_variant)
            .child(
                h_flex()
                    .id("commit-hover-sha")
                    .gap(px(2.))
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .text_color(accent)
                    .child(codicon("git-commit", px(16.), accent))
                    .child(sha.display_short())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        CommitView::open(
                            sha.to_string(),
                            this.repository.clone(),
                            this.workspace.clone(),
                            None,
                            None,
                            window,
                            cx,
                        );
                    })),
            )
            .child(
                CopyButton::new("commit-hover-copy-sha", sha.to_string()).tooltip_label("Copy SHA"),
            )
            .children(
                self.badges
                    .iter()
                    .cloned()
                    .map(|badge| render_ref_badge(badge, true, palette)),
            )
    }
}

impl Render for CommitHoverCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::new(cx);
        let card = v_flex()
            .w(CARD_WIDTH)
            .elevation_2(cx)
            .overflow_hidden()
            .occlude()
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .font_family(FONT_FAMILY)
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .text_color(palette.text)
            .child(self.render_header(palette, cx))
            .child(self.render_message(window, cx))
            .child(self.render_changes(palette, cx))
            .child(self.render_footer(palette, cx));
        div()
            .map(|this| match self.left_offset {
                Some(offset) => this.pl(offset),
                None => this.pl_2().pt_2p5(),
            })
            .child(card)
    }
}

fn offset_beside_panel(
    panel_right: Pixels,
    mouse_x: Pixels,
    viewport_width: Pixels,
) -> Option<Pixels> {
    let card_left = panel_right + CARD_GAP;
    (mouse_x <= panel_right && card_left + CARD_WIDTH < viewport_width).then(|| card_left - mouse_x)
}

fn description(commit: &CommitData) -> Option<String> {
    let (_, description) = commit.message.trim_start().split_once('\n')?;
    let description = description.trim();
    (!description.is_empty()).then(|| description.to_string())
}

fn commit_date(timestamp: i64) -> Option<String> {
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let date = OffsetDateTime::from_unix_timestamp(timestamp)
        .ok()?
        .to_offset(offset);
    let now = OffsetDateTime::now_utc().to_offset(offset);
    let relative =
        time_format::format_local_timestamp(date, now, time_format::TimestampFormat::Relative);
    let day = time_format::format_date_medium(date, now, false);
    let time = time_format::format_time(date);
    Some(format!("{relative} ({day}, {time})"))
}

fn total_changed_lines(files: &[ChangedFile]) -> (usize, usize) {
    files
        .iter()
        .filter_map(|file| file.stat)
        .fold((0, 0), |(added, deleted), stat| {
            (added + stat.added as usize, deleted + stat.deleted as usize)
        })
}

#[derive(Debug, PartialEq, Eq)]
struct StatColumns {
    count: String,
    added: String,
    deleted: String,
    padding: String,
}

fn stat_columns(files: &[ChangedFile]) -> Vec<StatColumns> {
    let changes = |file: &ChangedFile| {
        file.stat
            .map_or(0, |stat| stat.added as usize + stat.deleted as usize)
    };
    let most_changes = files.iter().map(changes).max().unwrap_or(0);
    let bars: Vec<(usize, usize)> = files
        .iter()
        .map(|file| {
            file.stat
                .map_or((0, 0), |stat| stat_bar(stat, most_changes))
        })
        .collect();
    let bar_width = bars
        .iter()
        .map(|(added, deleted)| added + deleted)
        .max()
        .unwrap_or(0);
    let counts: Vec<String> = files
        .iter()
        .map(|file| match file.stat {
            Some(_) => changes(file).to_string(),
            None => "Bin".to_string(),
        })
        .collect();
    let count_width = counts.iter().map(String::len).max().unwrap_or(0);

    counts
        .into_iter()
        .zip(bars)
        .map(|(count, (added, deleted))| StatColumns {
            count: format!("{count:>count_width$} "),
            added: "+".repeat(added),
            deleted: "-".repeat(deleted),
            padding: " ".repeat(bar_width - added - deleted),
        })
        .collect()
}

fn stat_bar(stat: DiffStat, most_changes: usize) -> (usize, usize) {
    let (added, deleted) = (stat.added as usize, stat.deleted as usize);
    if most_changes <= STAT_BAR_WIDTH {
        return (added, deleted);
    }
    let scale = |lines: usize| match lines {
        0 => 0,
        lines => 1 + lines * (STAT_BAR_WIDTH - 1) / most_changes,
    };
    let minimum = usize::from(added > 0) + usize::from(deleted > 0);
    let total = scale(added + deleted).max(minimum);
    if added < deleted {
        let added = scale(added);
        (added, total.saturating_sub(added))
    } else {
        let deleted = scale(deleted);
        (total.saturating_sub(deleted), deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed_file(path: &str, stat: Option<(u32, u32)>) -> ChangedFile {
        ChangedFile {
            repo_path: RepoPath::new(path).expect("test path should be valid"),
            status: CommitFileStatus::Modified,
            stat: stat.map(|(added, deleted)| DiffStat { added, deleted }),
        }
    }

    fn lines(files: &[ChangedFile]) -> Vec<String> {
        stat_columns(files)
            .into_iter()
            .map(|columns| {
                format!(
                    "{}{}{}{}|",
                    columns.count, columns.added, columns.deleted, columns.padding
                )
            })
            .collect()
    }

    #[test]
    fn file_stats_match_git_show_stat() {
        let files = [
            changed_file("docs/frontend/architecture.md", Some((7, 1))),
            changed_file("web/src/WebhookForm.tsx", Some((1, 1))),
            changed_file("logo.png", None),
        ];
        assert_eq!(
            lines(&files),
            ["  8 +++++++-|", "  2 +-      |", "Bin         |"]
        );
        assert_eq!(total_changed_lines(&files), (8, 2));
    }

    #[test]
    fn long_bars_are_scaled_and_keep_both_signs() {
        let files = [
            changed_file("large.rs", Some((900, 100))),
            changed_file("small.rs", Some((1, 1))),
            changed_file("mode.sh", Some((0, 0))),
        ];
        assert_eq!(
            lines(&files),
            [
                "1000 ++++++++++++++--|",
                "   2 +-              |",
                "   0                 |"
            ]
        );
    }

    #[test]
    fn card_sits_beside_the_panel_only_when_it_fits() {
        assert_eq!(
            offset_beside_panel(px(450.), px(200.), px(1900.)),
            Some(px(254.))
        );
        assert_eq!(offset_beside_panel(px(1900.), px(1600.), px(1900.)), None);
        assert_eq!(offset_beside_panel(px(450.), px(200.), px(900.)), None);
    }

    #[test]
    fn description_excludes_the_subject() {
        let commit = |message: &'static str| CommitData {
            sha: Oid::from_bytes(&[1; 20]).expect("valid object id"),
            parents: SmallVec::new(),
            author_name: "Author".into(),
            author_email: "author@example.com".into(),
            commit_timestamp: 0,
            subject: "Subject".into(),
            message: message.into(),
        };
        assert_eq!(description(&commit("Subject\n")), None);
        assert_eq!(
            description(&commit("Subject\n\n- one\n- two\n")).as_deref(),
            Some("- one\n- two")
        );
    }
}
