use super::{design, tr};
use chrono::{DateTime, Local, NaiveDate};
use gpui_kit::{component::*, prelude::FluentBuilder as _, *};

pub(super) struct Stamp {
    pub date: Option<NaiveDate>,
    pub label: String,
    pub time: String,
}

pub(super) fn stamp(timestamp_ms: i64, today: NaiveDate) -> Stamp {
    let date_time = (timestamp_ms > 0)
        .then(|| DateTime::from_timestamp_millis(timestamp_ms))
        .flatten()
        .map(|date| date.with_timezone(&Local));
    match date_time {
        Some(date_time) => {
            let date = date_time.date_naive();
            let label = if date == today {
                tr("notifications.today")
            } else if Some(date) == today.pred_opt() {
                tr("notifications.yesterday")
            } else {
                date.format("%Y-%m-%d").to_string()
            };
            Stamp {
                date: Some(date),
                label,
                time: date_time.format("%H:%M").to_string(),
            }
        }
        None => Stamp {
            date: None,
            label: tr("notifications.unknownTime"),
            time: "—".into(),
        },
    }
}

/// Card margins belong to the row so the rail continues through inter-card gaps.
pub(super) fn entry(time: String, card: Div, first: bool, last: bool, cx: &App) -> Div {
    let line = cx.theme().primary.opacity(0.18);
    h_flex()
        .w_full()
        .min_w_0()
        .items_stretch()
        .gap(design::space::RELATED)
        .child(
            div()
                .w_12()
                .flex_shrink_0()
                .pt(design::space::SECTION)
                .text_xs()
                .line_height(px(24.))
                .text_color(cx.theme().muted_foreground)
                .font_family(cx.theme().mono_font_family.clone())
                .child(time),
        )
        .child(
            div()
                .w_3()
                .flex_shrink_0()
                .relative()
                .when(!first, |rail| {
                    rail.child(
                        div()
                            .absolute()
                            .left(px(5.5))
                            .top_0()
                            .w(px(1.))
                            .h(px(28.))
                            .bg(line),
                    )
                })
                .when(!last, |rail| {
                    rail.child(
                        div()
                            .absolute()
                            .left(px(5.5))
                            .top(px(28.))
                            .bottom_0()
                            .w(px(1.))
                            .bg(line),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .left(px(3.))
                        .top(px(25.))
                        .size_1p5()
                        .rounded_full()
                        .bg(cx.theme().primary.opacity(0.7)),
                ),
        )
        .child(
            card.flex_1()
                .min_w_0()
                .when(!last, |card| card.mb(design::space::GROUP)),
        )
}

#[cfg(test)]
mod tests {
    use super::{stamp, tr};
    use chrono::{Local, NaiveDate, TimeZone as _};

    #[test]
    fn notification_dates_group_by_local_day_using_milliseconds() {
        let now = Local
            .with_ymd_and_hms(2026, 12, 3, 12, 34, 0)
            .single()
            .unwrap();
        let today = now.date_naive();
        let current = stamp(now.timestamp_millis(), today);
        assert_eq!(current.date, Some(today));
        assert_eq!(current.label, tr("notifications.today"));
        assert_eq!(current.time, "12:34");
        let yesterday = Local
            .with_ymd_and_hms(2026, 12, 2, 23, 59, 0)
            .single()
            .unwrap();
        assert_eq!(
            stamp(yesterday.timestamp_millis(), today).label,
            tr("notifications.yesterday")
        );
        let older = Local
            .with_ymd_and_hms(2026, 11, 30, 12, 0, 0)
            .single()
            .unwrap();
        assert_eq!(stamp(older.timestamp_millis(), today).label, "2026-11-30");
    }

    #[test]
    fn invalid_notification_timestamps_do_not_display_epoch_times() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        for timestamp in [0, -1, i64::MAX, i64::MIN] {
            let invalid = stamp(timestamp, today);
            assert!(invalid.date.is_none());
            assert_eq!(invalid.time, "—");
        }
    }
}
