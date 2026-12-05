use super::{bytes, design, tr, tr_with};
use crate::kdeconnect::{
    daemon::KdeConnectDaemon,
    sftp::{SftpBrowseResponse, SftpFileEntry, SftpRootEntry},
};
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        button::*,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
        spinner::Spinner,
        *,
    },
    *,
};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

#[derive(Default)]
struct DirectoryState {
    data: Option<SftpBrowseResponse>,
    path: Option<String>,
    requested_path: Option<String>,
    generation: u64,
    loading: bool,
    error: Option<String>,
}

impl DirectoryState {
    fn begin(&mut self, path: Option<String>) -> u64 {
        self.generation += 1;
        self.requested_path = path;
        self.loading = true;
        self.error = None;
        self.generation
    }

    fn complete(&mut self, generation: u64, result: Result<SftpBrowseResponse, String>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.loading = false;
        match result {
            Ok(data) => {
                self.path = Some(data.current_path.clone());
                self.data = Some(data);
            }
            Err(error) => self.error = Some(error),
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryOperation {
    Download,
    Delete,
}

pub struct FileBrowser {
    window: AnyWindowHandle,
    daemon: Arc<KdeConnectDaemon>,
    device_id: String,
    name: String,
    directory: DirectoryState,
    pending: HashMap<String, EntryOperation>,
    downloaded: HashMap<String, String>,
    scroll: ScrollHandle,
}

impl FileBrowser {
    pub fn new(
        daemon: Arc<KdeConnectDaemon>,
        device_id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        design::sync_window(window, cx);
        let mut this = Self {
            window: window.window_handle(),
            daemon,
            device_id,
            name,
            directory: DirectoryState::default(),
            pending: HashMap::new(),
            downloaded: HashMap::new(),
            scroll: ScrollHandle::new(),
        };
        this.load(None, cx);
        this
    }

    fn load(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let generation = self.directory.begin(path.clone());
        let daemon = self.daemon.clone();
        let id = self.device_id.clone();
        let task = crate::runtime::Task::new(async move { daemon.sftp_browse(&id, path).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                // A late response must never take navigation back to a previous folder.
                let previous_path = this.directory.path.clone();
                if !this
                    .directory
                    .complete(generation, result.map_err(|error| format!("{error:#}")))
                {
                    return;
                }
                if this.directory.path != previous_path {
                    this.scroll.set_offset(point(px(0.), px(0.)));
                }
                if let Some(message) = &this.directory.error {
                    design::report_error(message.clone(), this.window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn download(&mut self, entry: SftpFileEntry, cx: &mut Context<Self>) {
        if self.directory.loading || self.pending.contains_key(&entry.path) {
            return;
        }
        self.pending
            .insert(entry.path.clone(), EntryOperation::Download);
        let daemon = self.daemon.clone();
        let id = self.device_id.clone();
        let path = entry.path.clone();
        let task = crate::runtime::Task::new(async move {
            daemon
                .sftp_download_file(&id, &entry.path, &entry.name)
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                this.pending.remove(&path);
                match result {
                    Ok(saved) => {
                        this.downloaded.insert(path, saved);
                    }
                    Err(error) => design::report_error(format!("{error:#}"), this.window, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, entry: SftpFileEntry, window: &mut Window, cx: &mut Context<Self>) {
        if self.directory.loading || self.pending.contains_key(&entry.path) {
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!(
                "{}: {}?",
                tr(if entry.is_dir {
                    "files.deleteFolder"
                } else {
                    "files.deleteFile"
                }),
                entry.name
            ),
            None,
            &[
                PromptButton::cancel(tr("common.cancel")),
                PromptButton::ok(tr(if entry.is_dir {
                    "files.deleteFolder"
                } else {
                    "files.deleteFile"
                })),
            ],
            cx,
        );
        let daemon = self.daemon.clone();
        let id = self.device_id.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let path = entry.path.clone();
            if !this
                .update(cx, |this, cx| {
                    if this.pending.contains_key(&path) {
                        return false;
                    }
                    this.pending.insert(path.clone(), EntryOperation::Delete);
                    cx.notify();
                    true
                })
                .unwrap_or(false)
            {
                return;
            }
            let task = crate::runtime::Task::new(async move {
                daemon
                    .sftp_delete_entry(&id, &entry.path, entry.is_dir)
                    .await
            });
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                this.pending.remove(&path);
                match result {
                    Ok(()) => {
                        this.downloaded.remove(&path);
                        // Update only a matching visible entry, never navigate after a deletion.
                        if let Some(data) = &mut this.directory.data {
                            data.entries.retain(|entry| entry.path != path);
                        }
                    }
                    Err(error) => design::report_error(format!("{error:#}"), this.window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Match exposed storage roots rather than navigating above a single root.
fn breadcrumbs(path: &str, roots: &[SftpRootEntry]) -> Vec<(String, String)> {
    if path == "/" && roots.len() > 1 {
        return vec![(tr("files.storageLocations"), "/".into())];
    }
    let matched = roots
        .iter()
        .filter(|root| {
            path == root.path
                || root.path == "/"
                || path.starts_with(&format!("{}/", root.path.trim_end_matches('/')))
        })
        .max_by_key(|root| root.path.len());
    let mut result = Vec::new();
    if roots.len() > 1 {
        result.push((tr("files.storage"), "/".into()));
    }
    let (name, root_path) = matched
        .map(|root| (root.name.clone(), root.path.clone()))
        .unwrap_or_else(|| {
            (
                roots
                    .first()
                    .map(|root| root.name.clone())
                    .unwrap_or_else(|| tr("files.internalStorage")),
                "/".into(),
            )
        });
    result.push((name, root_path.clone()));
    let mut current = root_path.trim_end_matches('/').to_string();
    let relative = path.strip_prefix(&root_path).unwrap_or(path);
    for part in relative.split('/').filter(|s| !s.is_empty()) {
        current.push('/');
        current.push_str(part);
        result.push((part.into(), current.clone()));
    }
    result
}

fn toolbar_button(id: impl Into<ElementId>, icon: AppIcon, label: String) -> Button {
    Button::new(id)
        .with_size(design::CONTROL_SIZE)
        .ghost()
        .icon(icon)
        .accessibility_label(label.clone())
        .tooltip(label)
}

fn modified_date(seconds: Option<u64>) -> String {
    seconds
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

impl FileBrowser {
    fn path_bar(&self, cx: &Context<Self>) -> AnyElement {
        let Some(data) = &self.directory.data else {
            return div().h_8().into_any_element();
        };
        let crumbs = breadcrumbs(&data.current_path, &data.roots);
        let last = crumbs.len().saturating_sub(1);
        let mut bar = h_flex().w_full().min_w_0().h_8().gap(design::space::TIGHT);
        for (index, (label, path)) in crumbs.iter().enumerate() {
            // Keep root, parent and current folder. Intermediate ancestors live in a menu.
            if crumbs.len() > 3 && index > 0 && index < last - 1 {
                if index == 1 {
                    let ancestors: Vec<_> = crumbs[1..last - 1].to_vec();
                    let view = cx.weak_entity();
                    bar = bar
                        .child(Icon::new(AppIcon::ChevronRight).xsmall().flex_shrink_0())
                        .child(
                            toolbar_button(
                                "path-ancestors",
                                AppIcon::Ellipsis,
                                tr("files.ancestors"),
                            )
                            .disabled(self.directory.loading)
                            .dropdown_menu(move |mut menu, _, _| {
                                for (label, path) in &ancestors {
                                    let path = path.clone();
                                    let view = view.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label.clone())
                                            .icon(AppIcon::Folder)
                                            .on_click(move |_, _, cx| {
                                                let _ = view.update(cx, |this, cx| {
                                                    this.load(Some(path.clone()), cx)
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                        );
                }
                continue;
            }
            if index > 0 {
                bar = bar.child(
                    Icon::new(AppIcon::ChevronRight)
                        .xsmall()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground),
                );
            }
            if index == last {
                bar = bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(label.clone()),
                );
            } else {
                let path = path.clone();
                bar = bar.child(
                    Button::new(("crumb", index))
                        .with_size(design::CONTROL_SIZE)
                        .ghost()
                        .label(label.clone())
                        .max_w(px(112.))
                        .min_w_0()
                        .tooltip(path.clone())
                        .disabled(self.directory.loading)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.load(Some(path.clone()), cx)),
                        ),
                );
            }
        }
        bar.into_any_element()
    }

    fn file_row(
        &self,
        entry: SftpFileEntry,
        show_modified: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let operation = self.pending.get(&entry.path).copied();
        let disabled = self.directory.loading || operation.is_some();
        let view = cx.weak_entity();
        let delete = entry.clone();
        let menu = toolbar_button(
            SharedString::from(format!("more-{}", entry.path)),
            AppIcon::Ellipsis,
            tr("files.moreActions"),
        )
        .disabled(disabled)
        .dropdown_menu(move |menu, _, _| {
            let view = view.clone();
            let delete = delete.clone();
            menu.item(
                PopupMenuItem::new(tr(if delete.is_dir {
                    "files.deleteFolder"
                } else {
                    "files.deleteFile"
                }))
                .icon(AppIcon::Trash)
                .danger()
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.delete(delete.clone(), window, cx));
                }),
            )
        });
        let mut actions = h_flex()
            .id(SharedString::from(format!("actions-{}", entry.path)))
            .w(px(72.))
            .flex_shrink_0()
            .gap(design::space::TIGHT)
            .justify_end()
            .on_click(|_, _, cx| cx.stop_propagation());
        if operation == Some(EntryOperation::Delete) {
            actions = actions.child(Spinner::new().small());
        } else if !entry.is_dir {
            if let Some(path) = self.downloaded.get(&entry.path) {
                let path = PathBuf::from(path);
                actions = actions.child(
                    toolbar_button(
                        SharedString::from(format!("reveal-{}", entry.path)),
                        AppIcon::FolderOpen,
                        tr("files.savedReveal"),
                    )
                    .disabled(disabled)
                    .on_click(move |_, _, cx| cx.reveal_path(&path)),
                );
            } else {
                let download = entry.clone();
                actions = actions.child(
                    toolbar_button(
                        SharedString::from(format!("download-{}", entry.path)),
                        AppIcon::Download,
                        tr("files.downloadFile"),
                    )
                    .loading(operation == Some(EntryOperation::Download))
                    .disabled(disabled)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.download(download.clone(), cx)),
                    ),
                );
            }
        }
        actions = actions.child(menu);
        let details = h_flex()
            .flex_1()
            .min_w_0()
            .gap(design::space::GROUP)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(design::space::RELATED)
                    .child(
                        Icon::new(if entry.is_dir {
                            AppIcon::Folder
                        } else {
                            AppIcon::File
                        })
                        .with_size(design::CONTROL_SIZE)
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(entry.name.clone()),
                    ),
            )
            .child(
                div()
                    .w_20()
                    .flex_shrink_0()
                    .text_right()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if entry.is_dir {
                        "—".into()
                    } else {
                        bytes(entry.size)
                    }),
            )
            .when(show_modified, |row| {
                row.child(
                    div()
                        .w_32()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(modified_date(entry.modified_secs)),
                )
            });
        let details = if entry.is_dir {
            let path = entry.path.clone();
            Button::new(SharedString::from(format!("open-{}", entry.path)))
                .with_size(design::CONTROL_SIZE)
                .ghost()
                .flex_1()
                .min_w_0()
                .h_10()
                .px_0()
                .bg(cx.theme().transparent)
                .accessibility_label(tr_with("files.openEntry", &[("name", &entry.name)]))
                .disabled(disabled)
                .child(details)
                .on_click(cx.listener(move |this, _, _, cx| this.load(Some(path.clone()), cx)))
                .into_any_element()
        } else {
            details.into_any_element()
        };
        h_flex()
            .id(SharedString::from(format!("entry-{}", entry.path)))
            .w_full()
            .min_w_0()
            .h_10()
            .flex_shrink_0()
            .px_4()
            .gap(design::space::GROUP)
            .when(!disabled, |row| {
                row.hover(|row| row.bg(cx.theme().muted.opacity(0.5)))
            })
            .child(details)
            .child(actions)
            .into_any_element()
    }
}

impl Render for FileBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_modified = window.bounds().size.width >= px(640.);
        let parent = self.directory.data.as_ref().and_then(|data| {
            breadcrumbs(&data.current_path, &data.roots)
                .into_iter()
                .rev()
                .nth(1)
                .map(|(_, path)| path)
        });
        let toolbar = h_flex()
            .w_full()
            .min_w_0()
            .h_12()
            .flex_shrink_0()
            .px_3()
            .gap(design::space::RELATED)
            .child(
                toolbar_button("up", AppIcon::ArrowUp, tr("files.up"))
                    .disabled(self.directory.loading || parent.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| this.load(parent.clone(), cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(tr_with("files.deviceFiles", &[("device", &self.name)])),
            )
            .child(
                toolbar_button("refresh", AppIcon::RefreshCw, tr("files.refreshFolder"))
                    .loading(self.directory.loading)
                    .disabled(self.directory.loading)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.load(this.directory.path.clone(), cx)),
                    ),
            );
        let mut list = v_flex()
            .id("file-entries")
            .w_full()
            .flex_1()
            .min_h_0()
            .min_w_0();
        if let Some(data) = &self.directory.data {
            if data.unconfigured_message.is_some() {
                list = list.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .gap(design::space::GROUP)
                        .child(design::empty_with_icon(
                            AppIcon::Folder,
                            tr("files.notConfigured"),
                            tr_with("files.notConfiguredHint", &[("device", &self.name)])
                                .replace("<b>", "")
                                .replace("</b>", ""),
                        ))
                        .child(
                            design::button("retry-config", tr("common.retry"), AppIcon::RefreshCw)
                                .disabled(self.directory.loading)
                                .on_click(cx.listener(|this, _, _, cx| this.load(None, cx))),
                        ),
                );
            } else if data.entries.is_empty() {
                list = list.child(v_flex().flex_1().justify_center().child(
                    design::empty_with_icon(AppIcon::Folder, tr("files.empty"), ""),
                ));
            } else {
                let mut entries = data.entries.clone();
                entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
                list = list.children(
                    entries
                        .into_iter()
                        .map(|entry| self.file_row(entry, show_modified, cx)),
                );
            }
        } else if self.directory.loading {
            list = list.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(design::space::GROUP)
                    .child(Spinner::new())
                    .child(design::muted(
                        tr_with("files.connecting", &[("device", &self.name)]),
                        cx,
                    )),
            );
        } else if self.directory.error.is_some() {
            list = list.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(design::space::GROUP)
                    .child(design::empty_with_icon(
                        AppIcon::Folder,
                        tr("files.loadFailed"),
                        "",
                    ))
                    .child(
                        design::button("retry", tr("common.retry"), AppIcon::RefreshCw).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.load(this.directory.requested_path.clone(), cx)
                            }),
                        ),
                    ),
            );
        }
        let columns = h_flex()
            .h_8()
            .flex_shrink_0()
            .px_4()
            .gap(design::space::GROUP)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().min_w_0().child(tr("files.columnName")))
            .child(
                div()
                    .w_20()
                    .flex_shrink_0()
                    .text_right()
                    .child(tr("files.columnSize")),
            )
            .when(show_modified, |row| {
                row.child(
                    div()
                        .w_32()
                        .flex_shrink_0()
                        .child(tr("files.columnModified")),
                )
            })
            .child(div().w(px(72.)).flex_shrink_0());
        let count = self
            .directory
            .data
            .as_ref()
            .filter(|data| data.unconfigured_message.is_none())
            .map(|data| {
                crate::i18n::tr_current_plural_with(
                    "files.itemCount",
                    data.entries.len(),
                    &[("count", &data.entries.len().to_string())],
                )
            })
            .unwrap_or_else(|| tr("files.remoteSftp"));
        let mut footer = h_flex()
            .h_10()
            .flex_shrink_0()
            .px_4()
            .gap(design::space::GROUP)
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_shrink_0().child(count));
        if self.directory.loading {
            footer = footer.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .truncate()
                    .child(tr_with("files.connecting", &[("device", &self.name)])),
            );
        } else if self.directory.error.is_some() && self.directory.data.is_some() {
            // The reason already arrived as a toast; the footer only keeps the
            // retry affordance instead of repeating the error in place.
            footer = footer.child(div().flex_1()).child(
                toolbar_button("retry-status", AppIcon::RefreshCw, tr("common.retry")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.load(this.directory.requested_path.clone(), cx)
                    }),
                ),
            );
        } else if !self.pending.is_empty() {
            let downloading = self
                .pending
                .values()
                .filter(|op| **op == EntryOperation::Download)
                .count();
            let deleting = self.pending.len() - downloading;
            let status = match (downloading > 0, deleting > 0) {
                (true, true) => {
                    format!("{} · {}", tr("files.downloading"), tr("files.deleting"))
                }
                (true, false) => tr("files.downloading"),
                _ => tr("files.deleting"),
            };
            footer = footer.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .truncate()
                    .child(status),
            );
        }
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            // The whole window shares one flat surface: the transparent title
            // band only removes the stock titlebar, it never shows a material.
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    // Transparent macOS titlebars overlay the content's top edge.
                    .pt(px(32.))
                    .child(toolbar)
                    .child(div().px_3().pb_2().flex_shrink_0().child(self.path_bar(cx))),
            )
            .child(
                v_flex()
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(columns)
                    .child(
                        list.overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .vertical_scrollbar(&self.scroll),
                    )
                    .child(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    fn listing(path: &str) -> super::SftpBrowseResponse {
        super::SftpBrowseResponse {
            current_path: path.into(),
            roots: vec![],
            entries: vec![super::SftpFileEntry {
                name: "example.txt".into(),
                path: format!("{path}/example.txt"),
                is_dir: false,
                size: 42,
                modified_secs: None,
            }],
            unconfigured_message: None,
        }
    }

    #[test]
    fn failed_navigation_keeps_path_and_visible_files_together() {
        let mut state = super::DirectoryState::default();
        let initial = state.begin(None);
        state.complete(initial, Ok(listing("/phone")));
        let next = state.begin(Some("/phone/private".into()));
        assert_eq!(state.path.as_deref(), Some("/phone"));
        assert!(state.loading);
        state.complete(next, Err("Permission denied".into()));
        assert_eq!(state.path.as_deref(), Some("/phone"));
        assert_eq!(state.data.as_ref().unwrap().current_path, "/phone");
        assert_eq!(state.requested_path.as_deref(), Some("/phone/private"));
        assert!(!state.loading);
    }

    #[test]
    fn late_directory_responses_do_not_replace_current_navigation() {
        let mut state = super::DirectoryState::default();
        let old = state.begin(Some("/old".into()));
        let current = state.begin(Some("/new".into()));
        assert!(!state.complete(old, Ok(listing("/old"))));
        assert!(state.loading);
        assert!(state.complete(current, Ok(listing("/new"))));
        assert!(!state.complete(old, Err("Late error".into())));
        assert_eq!(state.path.as_deref(), Some("/new"));
        assert!(state.error.is_none());
    }

    #[test]
    fn absent_and_invalid_modified_dates_show_placeholder() {
        for seconds in [None, Some(0), Some(u64::MAX)] {
            assert_eq!(super::modified_date(seconds), "—");
        }
    }

    #[test]
    fn remote_navigation_respects_storage_roots() {
        let root = super::SftpRootEntry {
            name: "Phone".into(),
            path: "/storage/emulated/0".into(),
        };
        assert_eq!(
            super::breadcrumbs(&root.path, std::slice::from_ref(&root)),
            vec![("Phone".into(), root.path.clone())]
        );
        assert_eq!(
            super::breadcrumbs(
                "/storage/emulated/0/DCIM/Camera",
                std::slice::from_ref(&root)
            )
            .iter()
            .map(|(_, path)| path.as_str())
            .collect::<Vec<_>>(),
            [
                "/storage/emulated/0",
                "/storage/emulated/0/DCIM",
                "/storage/emulated/0/DCIM/Camera"
            ]
        );
        let roots = [
            root,
            super::SftpRootEntry {
                name: "SD".into(),
                path: "/sdcard".into(),
            },
        ];
        assert_eq!(
            super::breadcrumbs("/sdcard/Pictures", &roots)
                .iter()
                .map(|(_, path)| path.as_str())
                .collect::<Vec<_>>(),
            ["/", "/sdcard", "/sdcard/Pictures"]
        );
    }
}
