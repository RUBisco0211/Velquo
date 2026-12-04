use super::{design, tr, tr_with};
use crate::{
    kdeconnect::daemon::KdeConnectDaemon,
    services::{self, UpdateInfo},
};
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::{
    component::{scroll::ScrollableElement, spinner::Spinner, *},
    *,
};
use std::sync::Arc;

pub struct UpdateView {
    window: AnyWindowHandle,
    daemon: Arc<KdeConnectDaemon>,
    loading: bool,
    update: Option<UpdateInfo>,
    error: Option<String>,
}

impl UpdateView {
    pub fn new(
        daemon: Arc<KdeConnectDaemon>,
        update: Option<UpdateInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        design::sync_window(window, cx);
        let mut this = Self {
            window: window.window_handle(),
            daemon,
            loading: false,
            update,
            error: None,
        };
        if this.update.is_none() {
            this.check(cx);
        } else {
            cx.notify();
        }
        this
    }

    pub(crate) fn apply(&mut self, update: UpdateInfo, cx: &mut Context<Self>) {
        self.loading = false;
        self.error = None;
        self.update = Some(update);
        cx.notify();
    }

    pub(crate) fn check(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let task = crate::runtime::Task::new(services::check_update());
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(update) => this.update = update,
                    Err(error) => {
                        let message = format!("{error:#}");
                        design::report_error(message.clone(), this.window, cx);
                        this.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for UpdateView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut view = v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .p_6()
            .gap(design::space::SECTION)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(design::header(tr("update.title"), div(), cx));
        if self.loading {
            view = view.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(design::space::GROUP)
                    .child(Spinner::new())
                    .child(design::muted(tr("update.checking"), cx)),
            );
        } else if self.error.is_some() {
            view = view
                .child(
                    v_flex()
                        .gap(design::space::SECTION)
                        .py_4()
                        .child(
                            h_flex()
                                .gap(design::space::RELATED)
                                .child(
                                    Icon::new(AppIcon::CircleAlert)
                                        .small()
                                        .text_color(cx.theme().danger),
                                )
                                .child(tr("update.checkFailed")),
                        )
                        .child(
                            h_flex().child(
                                design::button("retry", tr("update.tryAgain"), AppIcon::RefreshCw)
                                    .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                            ),
                        ),
                )
                .child(div().flex_1());
        } else if let Some(update) = &self.update {
            view = view
                .child(
                    tr_with("update.availableTitle", &[("version", &update.version)])
                        .replace("<mono>", "")
                        .replace("</mono>", ""),
                )
                .child(
                    div()
                        .id("release-notes")
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .p_4()
                        .rounded(cx.theme().radius_tokens().lg)
                        .bg(cx.theme().group_box)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(if update.notes.is_empty() {
                            tr("update.noNotes")
                        } else {
                            update.notes.clone()
                        })
                        .overflow_y_scrollbar(),
                );
            // Releases are installed explicitly from this fork's download page.
            view = view.child(
                h_flex()
                    .gap(design::space::RELATED)
                    .justify_end()
                    .child(
                        design::button("skip", tr("update.skipVersion"), AppIcon::SkipForward)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(update) = &this.update {
                                    match services::skip_update(
                                        &this.daemon.config_dir,
                                        &update.version,
                                    ) {
                                        Ok(()) => window.remove_window(),
                                        Err(error) => {
                                            design::report_error(
                                                error.to_string(),
                                                this.window,
                                                cx,
                                            );
                                            this.error = Some(error.to_string());
                                            cx.notify();
                                        }
                                    }
                                }
                            })),
                    )
                    .child(
                        design::button(
                            "release-page",
                            tr("update.viewReleaseDownloads"),
                            AppIcon::ExternalLink,
                        )
                        .on_click(|_, _, cx| cx.open_url(services::RELEASES_URL)),
                    ),
            );
        } else {
            view = view.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(design::space::GROUP)
                    .child(design::icon_tile(AppIcon::CircleCheck, cx))
                    .child(tr("update.latest"))
                    .child(design::muted(
                        tr_with(
                            "settings.version",
                            &[("version", env!("CARGO_PKG_VERSION"))],
                        ),
                        cx,
                    )),
            );
        }
        view.child(
            h_flex()
                .justify_end()
                .pt_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    design::button("close", tr("common.close"), AppIcon::X)
                        .on_click(|_, window, _| window.remove_window()),
                ),
        )
    }
}
