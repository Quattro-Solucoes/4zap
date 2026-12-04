//! Shared native calendar grid for chat search and scheduled messages.

use std::ops::RangeInclusive;

use egui::{Align2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use jiff::civil::Date;

use crate::i18n::Locale;
use crate::theme::{self, Palette};
use crate::util;

pub(super) const CELL: f32 = 30.0;

pub(super) fn month_grid(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    id: &'static str,
    month: Date,
    chosen: Option<RangeInclusive<Date>>,
    enabled: impl Fn(Date) -> bool,
) -> Option<Date> {
    let mut pick = None;
    let today = util::today();
    let cell_size = (ui.available_width() / 7.0).clamp(1.0, CELL);
    let block = cell_size * 7.0;
    let head = 18.0;
    let height = head + 4.0 + cell_size * 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(block, height), Sense::hover());
    let left = rect.left();
    let top = rect.top() + head + 4.0;
    for (offset, name) in util::weekday_headings(locale).iter().enumerate() {
        ui.painter().text(
            pos2(
                left + cell_size * offset as f32 + cell_size / 2.0,
                rect.top() + head / 2.0,
            ),
            Align2::CENTER_CENTER,
            name,
            theme::regular(11.0),
            palette.dim,
        );
    }
    let first = month.first_of_month();
    let lead = usize::try_from(first.weekday().to_monday_zero_offset()).unwrap_or(0);
    for day in 1..=first.days_in_month() {
        let Ok(date) = Date::new(month.year(), month.month(), day) else {
            continue;
        };
        let index = lead + usize::try_from(day - 1).unwrap_or(0);
        let cell = Rect::from_center_size(
            pos2(
                left + cell_size * (index % 7) as f32 + cell_size / 2.0,
                top + cell_size * (index / 7) as f32 + cell_size / 2.0,
            ),
            Vec2::splat(cell_size),
        );
        let disabled = !enabled(date);
        let response = ui.interact(
            cell,
            egui::Id::unique((id, month.year(), month.month(), day)),
            if disabled {
                Sense::hover()
            } else {
                Sense::click()
            },
        );
        let selected = chosen.as_ref().is_some_and(|range| range.contains(&date));
        let endpoint = chosen
            .as_ref()
            .is_some_and(|range| date == *range.start() || date == *range.end());
        // Reachable and announced like every other button: the keyboard walks
        // to each day and a screen reader reads the date it picks.
        theme::reveal_focus(&response);
        theme::focus_outline(ui, response.id, cell.shrink(1.0), cell_size / 2.0);
        let label = util::long_date(locale, date);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, !disabled, selected, &label)
        });
        let radius = (cell_size / 2.0 - 1.0).max(0.0);
        if let Some(range) = chosen
            .as_ref()
            .filter(|range| range.start() != range.end() && selected)
        {
            let mut band = cell.shrink2(vec2(0.0, 3.0));
            if date == *range.start() {
                band.min.x = cell.center().x;
            }
            if date == *range.end() {
                band.max.x = cell.center().x;
            }
            ui.painter().rect_filled(band, 0.0, palette.surface_active);
        }
        if endpoint {
            ui.painter()
                .circle_filled(cell.center(), radius, palette.accent);
        } else if response.hovered() && !disabled {
            ui.painter()
                .circle_filled(cell.center(), radius, palette.surface_hover);
        } else if date == today {
            ui.painter().circle_stroke(
                cell.center(),
                radius,
                Stroke::new(1.0, palette.surface_active),
            );
        }
        let colour = if endpoint {
            palette.on_accent
        } else if disabled {
            palette.dim
        } else {
            palette.text
        };
        ui.painter().text(
            cell.center(),
            Align2::CENTER_CENTER,
            day.to_string(),
            theme::regular(13.0),
            colour,
        );
        if response.clicked() {
            pick = Some(date);
        }
        if !disabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
    }
    pick
}

pub(super) fn month_step(month: Date, direction: i32) -> Date {
    let (year, number) = if direction < 0 {
        if month.month() == 1 {
            (month.year() - 1, 12)
        } else {
            (month.year(), month.month() - 1)
        }
    } else if month.month() == 12 {
        (month.year() + 1, 1)
    } else {
        (month.year(), month.month() + 1)
    };
    Date::new(year, number, 1).unwrap_or(month)
}
