//! Material 3 docked date picker: a month grid with previous / next month buttons.
//!
//! ```ignore
//! let picker = cx.new(|cx| DatePicker::new(cx));
//! cx.subscribe(&picker, |_, _, ev: &DatePickerEvent, _| { ... }).detach();
//! ```
//!
//! Dates are plain calendar dates (no time zone). "Today" is taken from the system clock in UTC.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    Context, ElementId, EventEmitter, IntoElement, Render, SharedString, Window, div, prelude::*,
    px,
};

use super::icon::IconName;
use super::icon_button::IconButton;
use crate::interaction::focusable;
use crate::ripple::ripple;
use crate::theme::{ActiveTheme, TypographyExt, elevation, shape, type_scale};

/// A calendar date (`month` is 1–12, `day` is 1–31).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Self {
        Self { year, month, day }
    }

    /// Today's date according to the system clock (UTC).
    pub fn today() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
        Self { year, month, day }
    }

    /// 0 = Sunday … 6 = Saturday.
    pub fn weekday(self) -> u32 {
        weekday(self.year, self.month, self.day)
    }
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        _ => 28,
    }
}

/// Day of the week via Sakamoto's method: 0 = Sunday … 6 = Saturday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    (y + y / 4 - y / 100 + y / 400 + T[(month - 1) as usize] + day as i32).rem_euclid(7) as u32
}

/// Converts days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((year + i64::from(month <= 2)) as i32, month, day)
}

/// Number of empty cells before the 1st of the month in a week-aligned grid.
pub fn leading_blanks(year: i32, month: u32, week_starts_monday: bool) -> u32 {
    let first = weekday(year, month, 1);
    if week_starts_monday {
        (first + 6) % 7
    } else {
        first
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Clone, Copy, Debug)]
pub enum DatePickerEvent {
    Change(Date),
}

pub struct DatePicker {
    year: i32,
    month: u32,
    selected: Option<Date>,
    today: Date,
    week_starts_monday: bool,
}

impl EventEmitter<DatePickerEvent> for DatePicker {}

impl DatePicker {
    /// Starts on the current month with nothing selected.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        let today = Date::today();
        Self {
            year: today.year,
            month: today.month,
            selected: None,
            today,
            week_starts_monday: false,
        }
    }

    /// Selects `date` and shows its month.
    pub fn selected(mut self, date: Date) -> Self {
        self.year = date.year;
        self.month = date.month;
        self.selected = Some(date);
        self
    }
    pub fn week_starts_monday(mut self, monday: bool) -> Self {
        self.week_starts_monday = monday;
        self
    }

    pub fn selected_date(&self) -> Option<Date> {
        self.selected
    }

    fn step_month(&mut self, delta: i32, cx: &mut Context<Self>) {
        let index = self.year * 12 + (self.month as i32 - 1) + delta;
        self.year = index.div_euclid(12);
        self.month = index.rem_euclid(12) as u32 + 1;
        cx.notify();
    }
}

impl Render for DatePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        let key = cx.entity_id().as_u64();
        let monday = self.week_starts_monday;

        let blanks = leading_blanks(self.year, self.month, monday);
        let days = days_in_month(self.year, self.month);

        let letters = ["S", "M", "T", "W", "T", "F", "S"];
        let weekday_row = (0..7).map(|i| {
            let letter = letters[((i + if monday { 1 } else { 0 }) % 7) as usize];
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(40.0))
                .text_color(c.on_surface)
                .type_style(type_scale::BODY_LARGE)
                .child(letter)
        });

        // blank cells, then one cell per day
        let mut cells = Vec::new();
        for _ in 0..blanks {
            cells.push(div().size(px(40.0)).into_any_element());
        }
        for day in 1..=days {
            let date = Date::new(self.year, self.month, day);
            let is_selected = self.selected == Some(date);
            let is_today = date == self.today;
            let id =
                ElementId::Name(format!("dp-day-{key}-{}-{}-{day}", self.year, self.month).into());

            let (fg, bg) = if is_selected {
                (c.on_primary, c.primary)
            } else if is_today {
                (c.primary, gpui::transparent_black())
            } else {
                (c.on_surface, gpui::transparent_black())
            };
            let ripple_color = if is_selected {
                c.on_primary
            } else {
                c.on_surface
            }
            .opacity(0.12);

            let cell = ripple(
                div().id(id.clone()),
                &id,
                ripple_color,
                shape::FULL,
                window,
                cx,
            )
            .flex()
            .items_center()
            .justify_center()
            .size(px(40.0))
            .rounded(shape::FULL)
            .bg(bg)
            .text_color(fg)
            .type_style(type_scale::BODY_LARGE)
            .when(is_today && !is_selected, |d| {
                d.border_1().border_color(c.outline)
            })
            .cursor_pointer()
            .child(SharedString::from(day.to_string()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(date);
                cx.emit(DatePickerEvent::Change(date));
                cx.notify();
            }));
            cells.push(focusable(cell, vec![], cx).into_any_element());
        }

        let rows = cells.chunks_mut(7).map(|chunk| {
            div().flex().children(
                chunk
                    .iter_mut()
                    .map(|el| std::mem::replace(el, div().into_any_element())),
            )
        });
        let rows: Vec<_> = rows.collect();

        div()
            .flex()
            .flex_col()
            .w(px(7.0 * 40.0 + 24.0))
            .p(px(12.0))
            .rounded(shape::EXTRA_LARGE)
            .bg(c.surface_container_high)
            .shadow(elevation(3, c.shadow))
            .text_color(c.on_surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(4.0))
                    .pb(px(8.0))
                    .child(div().type_style(type_scale::TITLE_SMALL).child(format!(
                        "{} {}",
                        MONTHS[(self.month - 1) as usize],
                        self.year
                    )))
                    .child(
                        div()
                            .flex()
                            .child(
                                IconButton::new(
                                    ElementId::Name(format!("dp-prev-{key}").into()),
                                    IconName::ChevronLeft,
                                )
                                .tooltip("Previous month")
                                .on_click(cx.listener(|this, _, _, cx| this.step_month(-1, cx))),
                            )
                            .child(
                                IconButton::new(
                                    ElementId::Name(format!("dp-next-{key}").into()),
                                    IconName::ChevronRight,
                                )
                                .tooltip("Next month")
                                .on_click(cx.listener(|this, _, _, cx| this.step_month(1, cx))),
                            ),
                    ),
            )
            .child(div().flex().children(weekday_row))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_years() {
        assert!(is_leap_year(2024));
        assert!(is_leap_year(2000));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2023));
    }

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2024, 4), 30);
        assert_eq!(days_in_month(2024, 12), 31);
    }

    #[test]
    fn known_weekdays() {
        assert_eq!(weekday(1970, 1, 1), 4); // Thursday
        assert_eq!(weekday(2000, 1, 1), 6); // Saturday
        assert_eq!(weekday(2024, 2, 29), 4); // Thursday
        assert_eq!(weekday(2026, 11, 22), 0); // Sunday
        // second half of the year (the month offset table matters here)
        assert_eq!(weekday(2024, 11, 28), 4); // Thanksgiving 2024, Thursday
        assert_eq!(weekday(2024, 7, 4), 4); // Thursday
        assert_eq!(weekday(2023, 9, 1), 5); // Friday
        assert_eq!(weekday(2025, 8, 15), 5); // Friday
        assert_eq!(weekday(2024, 10, 31), 4); // Thursday
        assert_eq!(weekday(2024, 12, 25), 3); // Wednesday
    }

    #[test]
    fn weekday_agrees_with_epoch_days_for_every_day_in_a_range() {
        // independent cross-check: walk day by day from the epoch (a Thursday)
        for z in -800..30_000i64 {
            let (y, m, d) = civil_from_days(z);
            let expected = (4 + z).rem_euclid(7) as u32;
            assert_eq!(weekday(y, m, d), expected, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn civil_dates_from_epoch_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn grid_leading_blanks() {
        // January 2000 starts on Saturday
        assert_eq!(leading_blanks(2000, 1, false), 6);
        assert_eq!(leading_blanks(2000, 1, true), 5);
        // November 2026 starts on Sunday
        assert_eq!(leading_blanks(2026, 11, false), 0);
        assert_eq!(leading_blanks(2026, 11, true), 6);
    }
}
