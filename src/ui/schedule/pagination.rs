//! Page controls for the scheduled-message history.

use std::ops::Range;

use egui::{Align, Frame, Layout, Margin, RichText, Stroke, Ui, vec2};

use crate::i18n::Locale;
use crate::model::ScheduleHistoryPagination;
use crate::theme::{self, Palette};

use super::text;

const CONTROL_WIDTH: f32 = 25.0;
const CONTROL_GAP: f32 = 2.0;

pub(super) fn show(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    total: usize,
    range: Range<usize>,
    pagination: &mut ScheduleHistoryPagination,
) -> bool {
    let current = *pagination;
    let pages = current.pages(total);
    let mut size = current.rows_per_page;
    let mut page = current.page;
    let count = text(
        locale,
        "Records {first}–{last} of {total}",
        "Registros {first}–{last} de {total}",
    )
    .replace("{first}", &(range.start + 1).to_string())
    .replace("{last}", &range.end.to_string())
    .replace("{total}", &total.to_string());
    let count_label = |ui: &mut Ui| {
        ui.label(RichText::new(&count).small().color(palette.secondary));
    };

    if ui.available_width() >= 780.0 {
        ui.columns(3, |columns| {
            let left_width = columns[0].available_width();
            columns[0].allocate_ui_with_layout(
                vec2(left_width, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    page_size(ui, locale, &mut size);
                },
            );
            navigation(
                &mut columns[1],
                palette,
                locale,
                pages,
                current.page,
                &mut page,
            );
            let right_width = columns[2].available_width();
            columns[2].allocate_ui_with_layout(
                vec2(right_width, 32.0),
                Layout::right_to_left(Align::Center),
                count_label,
            );
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            page_size(ui, locale, &mut size);
            count_label(ui);
        });
        ui.add_space(4.0);
        navigation(ui, palette, locale, pages, current.page, &mut page);
    }

    *pagination = ScheduleHistoryPagination {
        rows_per_page: size,
        page: if size == current.rows_per_page {
            page
        } else {
            0
        },
    };
    *pagination != current
}

fn page_size(ui: &mut Ui, locale: Locale, size: &mut usize) {
    ui.horizontal_wrapped(|ui| {
        let heading = ui.label(text(locale, "Rows per page", "Linhas por página"));
        egui::ComboBox::from_id_salt("schedule-history-page-size")
            .width(58.0)
            .selected_text(size.to_string())
            .show_ui(ui, |ui| {
                for option in [10, 25, 50, 100] {
                    ui.selectable_value(size, option, option.to_string());
                }
            })
            .response
            .labelled_by(heading.id);
    });
}

fn navigation(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    pages: usize,
    current: usize,
    page: &mut usize,
) {
    let width = ui.available_width();
    let visible = pages.min(if width >= 248.0 {
        5
    } else if width >= 195.0 {
        3
    } else {
        1
    });
    let start = current.saturating_sub(visible / 2).min(pages - visible);
    let last = pages - 1;
    let page_label = text(locale, "Page {page}", "Página {page}");
    let controls = (visible + 4) as f32;
    let group_width = controls * CONTROL_WIDTH + (controls - 1.0) * CONTROL_GAP + 10.0;

    ui.horizontal(|ui| {
        ui.add_space(((width - group_width) / 2.0).max(0.0));
        Frame::new()
            .stroke(Stroke::new(1.0, palette.outline))
            .corner_radius(18.0)
            .inner_margin(Margin::symmetric(4, 2))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = CONTROL_GAP;
                ui.spacing_mut().button_padding.x = 3.0;
                ui.horizontal(|ui| {
                    for (caption, label, target) in [
                        ("«", text(locale, "First page", "Primeira página"), 0),
                        (
                            "‹",
                            text(locale, "Previous page", "Página anterior"),
                            current.saturating_sub(1),
                        ),
                    ] {
                        if control(ui, palette, caption, &label, false, current > 0) {
                            *page = target;
                        }
                    }
                    for target in start..start + visible {
                        let number = (target + 1).to_string();
                        let label = page_label.replace("{page}", &number);
                        if control(ui, palette, &number, &label, target == current, true) {
                            *page = target;
                        }
                    }
                    for (caption, label, target) in [
                        (
                            "›",
                            text(locale, "Next page", "Próxima página"),
                            current + 1,
                        ),
                        ("»", text(locale, "Last page", "Última página"), last),
                    ] {
                        if control(ui, palette, caption, &label, false, current < last) {
                            *page = target;
                        }
                    }
                });
            });
    });
}

fn control(
    ui: &mut Ui,
    palette: &Palette,
    caption: &str,
    label: &str,
    active: bool,
    enabled: bool,
) -> bool {
    ui.push_id(caption, |ui| {
        let color = if active {
            palette.on_accent
        } else {
            palette.text
        };
        let mut button = egui::Button::new(RichText::new(caption).color(color))
            .min_size(vec2(CONTROL_WIDTH, 26.0))
            .corner_radius(14.0)
            .frame_when_inactive(active);
        if active {
            button = button.fill(palette.accent);
        }
        let response = ui.add_enabled(enabled, button);
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, active, label));
        theme::reveal_focus(&response);
        theme::focus_outline(ui, response.id, response.rect, 14.0);
        response.on_hover_text(label)
    })
    .inner
    .clicked()
}
