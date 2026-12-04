//! Filters for the scheduled-message history.

use egui::{Align, Layout, Ui};
use jiff::civil::{Date, Time};

use crate::i18n::{Locale, gettext};
use crate::model::{ScheduleHistoryFilters, ScheduleStatus};
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::{calendar, date_label, picker_button, portuguese, status_label, text, widgets};

pub(super) fn show(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    filters: &mut ScheduleHistoryFilters,
) {
    if ui.available_width() >= 420.0 {
        ui.columns(2, |columns| {
            period_picker(&mut columns[0], palette, locale, &mut filters.period);
            status_picker(&mut columns[1], locale, &mut filters.status);
        });
    } else {
        period_picker(ui, palette, locale, &mut filters.period);
        status_picker(ui, locale, &mut filters.status);
    }
}

fn status_picker(ui: &mut Ui, locale: Locale, status: &mut Option<ScheduleStatus>) {
    let heading = ui.strong(text(locale, "Status", "Status"));
    let all = text(locale, "All statuses", "Todos os status");
    let selected = status.map_or_else(|| all.clone(), |status| status_label(locale, status));
    egui::ComboBox::from_id_salt("schedule-history-status")
        .width(ui.available_width())
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(status, None, all);
            for option in ScheduleStatus::ALL {
                ui.selectable_value(status, Some(option), status_label(locale, option));
            }
        })
        .response
        .labelled_by(heading.id);
}

#[derive(Clone)]
struct PeriodDraft {
    month: Date,
    start: Option<Date>,
    end: Option<Date>,
    start_time: (i8, i8),
    end_time: (i8, i8),
}

impl PeriodDraft {
    fn new(period: Option<(i64, i64)>) -> Self {
        let (start, end) = period.unzip();
        let start = start.and_then(util::schedule_local_datetime);
        let end = end.and_then(util::schedule_local_datetime);
        Self {
            month: start
                .map_or_else(util::today, |start| start.date())
                .first_of_month(),
            start: start.map(|start| start.date()),
            end: end.map(|end| end.date()),
            start_time: start.map_or((0, 0), |start| (start.hour(), start.minute())),
            end_time: end.map_or((23, 59), |end| (end.hour(), end.minute())),
        }
    }

    fn select(&mut self, date: Date) {
        if let (Some(start), None) = (self.start, self.end) {
            self.start = Some(start.min(date));
            self.end = Some(start.max(date));
        } else {
            self.start = Some(date);
            self.end = None;
        }
    }

    fn bounds(&self) -> Option<(i64, i64)> {
        let start = self.start?;
        let end = self.end.unwrap_or(start);
        util::schedule_filter_bounds(
            start.to_datetime(Time::new(self.start_time.0, self.start_time.1, 0, 0).ok()?),
            end.to_datetime(Time::new(self.end_time.0, self.end_time.1, 0, 0).ok()?),
        )
    }
}

fn period_picker(ui: &mut Ui, palette: &Palette, locale: Locale, period: &mut Option<(i64, i64)>) {
    let heading = ui.strong(text(
        locale,
        "Date and time period",
        "Período de data e horário",
    ));
    let label = period.map_or_else(
        || text(locale, "Select period", "Selecionar período").into_owned(),
        |(start, end)| {
            let day_first = portuguese(locale);
            format!(
                "{} – {}",
                util::schedule_stamp(start, day_first),
                util::schedule_stamp(end, day_first)
            )
        },
    );
    let button = picker_button(ui, palette, Icon::Calendar, &label).labelled_by(heading.id);
    let draft_id = button.id.with("period-draft");
    if button.clicked() {
        ui.ctx()
            .data_mut(|data| data.insert_temp(draft_id, PeriodDraft::new(*period)));
    }
    let screen = ui.ctx().content_rect();
    let two_months = screen.width() >= 480.0;
    let width = if two_months {
        446.0
    } else {
        (screen.width() - 28.0).clamp(140.0, 228.0)
    };
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(widgets::menu_frame(palette))
        .width(width)
        .show(|ui| {
            ui.set_width(width);
            let mut draft = ui
                .ctx()
                .data(|data| data.get_temp::<PeriodDraft>(draft_id))
                .unwrap_or_else(|| PeriodDraft::new(*period));
            egui::ScrollArea::vertical()
                .max_height((screen.height() - 82.0).max(32.0))
                .show(ui, |ui| {
                    period_fields(ui, palette, locale, &mut draft, two_months)
                });
            ui.separator();
            let bounds = draft.bounds();
            ui.horizontal_wrapped(|ui| {
                if theme::pill_button(ui, palette, &text(locale, "Clear", "Limpar"), false)
                    .clicked()
                {
                    *period = None;
                    ui.close();
                }
                if ui
                    .add_enabled_ui(bounds.is_some(), |ui| {
                        theme::pill_button(ui, palette, &text(locale, "Apply", "Aplicar"), true)
                    })
                    .inner
                    .clicked()
                {
                    *period = bounds;
                    ui.close();
                }
            });
            ui.ctx().data_mut(|data| data.insert_temp(draft_id, draft));
        });
}

fn period_fields(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    draft: &mut PeriodDraft,
    two_months: bool,
) {
    let month = draft.month;
    let next = calendar::month_step(month, 1);
    let selected = draft.start.map(|start| start..=draft.end.unwrap_or(start));
    let (shift, date) = if two_months && month != next {
        let (mut left, mut right) = ((0, None), (0, None));
        ui.columns(2, |columns| {
            left = calendar_month(
                &mut columns[0],
                palette,
                locale,
                month,
                (true, false),
                selected.clone(),
            );
            right = calendar_month(
                &mut columns[1],
                palette,
                locale,
                next,
                (false, true),
                selected,
            );
        });
        (left.0 + right.0, left.1.or(right.1))
    } else {
        calendar_month(ui, palette, locale, month, (true, true), selected)
    };
    if shift != 0 {
        draft.month = calendar::month_step(month, shift);
    }
    if let Some(date) = date {
        draft.select(date);
    }
    ui.separator();
    let start = text(locale, "Start", "Início");
    let end = text(locale, "End", "Fim");
    let end_day = draft.end.or(draft.start);
    if two_months {
        ui.columns(2, |columns| {
            endpoint(
                &mut columns[0],
                palette,
                locale,
                &start,
                draft.start,
                &mut draft.start_time,
            );
            endpoint(
                &mut columns[1],
                palette,
                locale,
                &end,
                end_day,
                &mut draft.end_time,
            );
        });
    } else {
        endpoint(
            ui,
            palette,
            locale,
            &start,
            draft.start,
            &mut draft.start_time,
        );
        endpoint(ui, palette, locale, &end, end_day, &mut draft.end_time);
    }
    if draft.start.is_some() && draft.bounds().is_none() {
        ui.colored_label(
            ui.visuals().error_fg_color,
            text(
                locale,
                "Check the order and times of the period.",
                "Confira a ordem e os horários do período.",
            ),
        );
    }
}

fn calendar_month(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    month: Date,
    (previous, next): (bool, bool),
    selected: Option<std::ops::RangeInclusive<Date>>,
) -> (i32, Option<Date>) {
    let mut shift = 0;
    ui.push_id((month.year(), month.month()), |ui| {
        ui.horizontal(|ui| {
            if previous
                && theme::icon_button(
                    ui,
                    Icon::ChevronLeft,
                    16.0,
                    palette.secondary,
                    palette.text,
                    &gettext(locale, "Previous month"),
                )
                .clicked()
            {
                shift = -1;
            }
            ui.strong(util::month_heading(locale, month));
            if next {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(
                        ui,
                        Icon::ChevronRight,
                        16.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Next month"),
                    )
                    .clicked()
                    {
                        shift = 1;
                    }
                });
            }
        });
    });
    let date = calendar::month_grid(
        ui,
        palette,
        locale,
        "schedule-history-day",
        month,
        selected,
        |_| true,
    );
    (shift, date)
}

fn endpoint(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    heading: &str,
    date: Option<Date>,
    (hour, minute): &mut (i8, i8),
) {
    let heading = ui
        .horizontal_wrapped(|ui| {
            let label = ui.strong(heading);
            if let Some(date) = date {
                ui.label(date_label(locale, date));
            }
            label.id
        })
        .inner;
    ui.horizontal_wrapped(|ui| {
        let hour_label = ui.label(text(locale, "Hour", "Hora"));
        clock_field(ui, palette, hour, 23)
            .labelled_by(heading)
            .labelled_by(hour_label.id);
        let minute_label = ui.label(text(locale, "Minute", "Minuto"));
        clock_field(ui, palette, minute, 59)
            .labelled_by(heading)
            .labelled_by(minute_label.id);
    });
}

fn clock_field(ui: &mut Ui, palette: &Palette, value: &mut i8, max: i8) -> egui::Response {
    let response = egui::Frame::new()
        .fill(palette.panel)
        .stroke(egui::Stroke::new(1.0, palette.outline))
        .corner_radius(6.0)
        .show(ui, |ui| {
            ui.add(
                egui::DragValue::new(value)
                    .range(0..=max)
                    .min_size(egui::vec2(34.0, 26.0))
                    .custom_formatter(|value, _| format!("{:02}", value as i8)),
            )
        })
        .inner;
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, response.rect, 6.0);
    response
}
