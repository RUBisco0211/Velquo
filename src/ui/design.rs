//! Application compositions, built on GPUI Kit's semantic theme and controls.
//! Keep page, form and list geometry here so new screens share the same rhythm.
use gpui_kit::component::Size as ControlSize;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        button::Button,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        notification::{Notification, NotificationType},
        *,
    },
    *,
};

/// Shared 4-unit rhythm. Kit's gap_1/2/3/4/6 utilities map to these same values.
/// Containers own inter-section spacing; children must not add outer padding
/// to manufacture the same gap again. Insets and titlebar clearance are separate.
pub mod space {
    use gpui_kit::{rems, Rems};
    pub const TIGHT: Rems = rems(0.25);
    pub const RELATED: Rems = rems(0.5);
    pub const GROUP: Rems = rems(0.75);
    pub const SECTION: Rems = rems(1.);
    pub const PAGE: Rems = rems(1.5);
}

pub fn page() -> Div {
    v_flex().w_full().min_w_0().flex_shrink_0().gap(space::PAGE)
}

pub fn settings_page() -> Div {
    page().gap(space::SECTION)
}

pub fn status_section(content: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .w_full()
        .pb(space::SECTION)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(content)
}

/// Text buttons, inputs and Select triggers share the Kit's medium control size.
pub const CONTROL_SIZE: ControlSize = ControlSize::Medium;

/// The embedded application mark, at the size of a Kit icon tile.
/// Only the About section shows it; the sidebar heading is text only.
pub fn brand_tile(cx: &App) -> Div {
    static MARK: std::sync::LazyLock<std::sync::Arc<Image>> = std::sync::LazyLock::new(|| {
        std::sync::Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../assets/icons/64x64.png").to_vec(),
        ))
    });
    h_flex()
        .size_10()
        .justify_center()
        .flex_shrink_0()
        .rounded(cx.theme().radius_tokens().lg)
        .overflow_hidden()
        .child(img(MARK.clone()).size_10().object_fit(ObjectFit::Contain))
}

pub(crate) fn apply_accent(cx: &mut App) {
    Theme::update(cx, |theme| {
        let (base, hover, active) = if theme.is_dark() {
            (0x0a84ff, 0x3298ff, 0x0070df)
        } else {
            (0x006be6, 0x005fcc, 0x0053b3)
        };
        let colors = &mut theme.colors;
        colors.primary = rgb(base).into();
        colors.primary_hover = rgb(hover).into();
        colors.primary_active = rgb(active).into();
        colors.primary_foreground = rgb(0xffffff).into();
        colors.button_primary = colors.primary;
        colors.button_primary_hover = colors.primary_hover;
        colors.button_primary_active = colors.primary_active;
        colors.button_primary_foreground = colors.primary_foreground;
        colors.slider_bar = colors.primary;
        colors.ring = colors.primary;
    });
}

pub(crate) fn apply_shape(cx: &mut App) {
    // Every radius token is derived from these two values, so one bump here
    // rounds panels, buttons, inputs, cards and notifications together.
    Theme::update(cx, |theme| {
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
    });
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: impl Into<Icon>,
) -> Button {
    Button::new(id)
        .with_size(CONTROL_SIZE)
        .label(label)
        .icon(icon)
}

/// Navigation shares command-button geometry, with the sidebar's flat treatment.
pub fn navigation_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: impl Into<Icon>,
    active: bool,
    cx: &App,
) -> Button {
    use gpui_kit::component::button::ButtonVariants as _;
    let label = label.into();
    // Button centers its built-in icon/label in a full-width inner container.
    // Supply one full-width row so alignment is controlled inside that container.
    Button::new(id)
        .with_size(CONTROL_SIZE)
        .accessibility_label(label.clone())
        .ghost()
        .selected(active)
        .when(active, |button| {
            button
                .bg(cx.theme().primary.opacity(0.22))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().foreground)
        })
        .w_full()
        .justify_start()
        .text_left()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .justify_start()
                .gap(space::RELATED)
                .child(
                    icon.into()
                        .with_size(CONTROL_SIZE)
                        .flex_shrink_0()
                        .when(active, |icon| icon.text_color(cx.theme().primary)),
                )
                .child(div().flex_1().min_w_0().truncate().child(label)),
        )
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn heading(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub fn header(text: impl Into<SharedString>, trailing: impl IntoElement, _cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .gap(space::SECTION)
        .child(div().flex_1().min_w_0().child(title(text)))
        .child(div().flex_shrink_0().child(trailing))
}

/// Tint the surface only; foreground opacity and interaction states stay intact.
pub fn surface_background(cx: &App) -> Hsla {
    cx.theme().background.opacity(0.5)
}

pub fn surface_border(cx: &App) -> Hsla {
    cx.theme().border.opacity(0.6)
}

pub fn panel(cx: &App) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .gap(space::SECTION)
        .p(space::SECTION)
        .rounded(cx.theme().radius_tokens().lg)
        .bg(surface_background(cx))
        .border_1()
        .border_color(surface_border(cx))
}

pub fn section(label: impl Into<SharedString>, content: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap(space::GROUP)
        .child(heading(label, cx))
        .child(content)
}

pub fn setting_row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .gap(space::SECTION)
        .py(space::GROUP)
        .min_h_12()
        .child(div().flex_1().min_w_0().child(label.into()))
        .child(div().flex_shrink_0().child(control))
}

pub fn settings_group(rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let border = cx.theme().border;
    v_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(border))
                .child(row)
        }))
}

pub fn icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    name: impl Into<SharedString>,
) -> Button {
    let name = name.into();
    use gpui_kit::component::button::ButtonVariants as _;
    Button::new(id)
        .icon(icon)
        .small()
        .ghost()
        .accessibility_label(name.clone())
        .tooltip(name)
}

pub fn icon_tile(icon: impl Into<Icon>, cx: &App) -> Div {
    h_flex()
        .size_10()
        .justify_center()
        .flex_shrink_0()
        .rounded(cx.theme().radius_tokens().lg)
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground)
        .child(icon.into())
}

pub fn empty(title: impl Into<SharedString>, description: impl Into<SharedString>) -> Empty {
    Empty::new().header(empty_header(title.into(), description.into()))
}

pub fn empty_with_icon(
    icon: impl Into<Icon>,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
) -> Empty {
    Empty::new().header(
        empty_header(title.into(), description.into()).media(
            EmptyMedia::new()
                .with_variant(EmptyMediaVariant::Icon)
                .child(icon.into()),
        ),
    )
}

fn empty_header(title: SharedString, description: SharedString) -> EmptyHeader {
    let header = EmptyHeader::new().title(EmptyTitle::new().child(title));
    if description.is_empty() {
        header
    } else {
        header.description(EmptyDescription::new().child(description))
    }
}

pub fn sync_window(window: &mut Window, cx: &mut App) {
    crate::appearance::observe_window(window, cx);
}

struct OperationError;

/// Errors live in the root's overlay, never in the document's flex layout.
pub fn report_error(message: impl Into<String>, window: AnyWindowHandle, cx: &mut App) {
    let message = message.into();
    log::warn!("[ui] {message}");
    let summary: String = message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect();
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.push_notification(
                Notification::new()
                    .id::<OperationError>()
                    .with_type(NotificationType::Error)
                    .placement(Anchor::BottomRight)
                    .max_w(rems(20.))
                    .autohide(true)
                    .content(move |_, _, _| {
                        div()
                            .w_full()
                            .min_w_0()
                            .text_sm()
                            .line_clamp(3)
                            .child(summary.clone())
                            .into_any_element()
                    }),
                cx,
            );
        });
    });
}
