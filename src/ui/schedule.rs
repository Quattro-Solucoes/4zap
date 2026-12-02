//! The active account's scheduled messages and the form for a new one.

use std::borrow::Cow;
use std::num::NonZeroU32;

use egui::{Align, Frame, Layout, Margin, Rect, Ui, pos2, vec2};
use jiff::civil::{Date, Time};
use shadcn_egui::components::{
    badge::{Badge, BadgeVariant},
    button::{Button, ButtonSize, ButtonVariant},
    card::{Card, CardSize},
};

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, ChatKind, Page, RepeatUnit, ScheduleRepeat, ScheduleStatus};
use crate::theme::{self, Icon, Palette};
use crate::util::{self, now, schedule_stamp, schedule_time, search_key, search_matches};

use super::{calendar, widgets};

fn portuguese(locale: Locale) -> bool {
    matches!(
        locale,
        Locale::PortugueseBrazil | Locale::PortuguesePortugal
    )
}

fn text(locale: Locale, english: &'static str, portuguese_text: &'static str) -> Cow<'static, str> {
    if portuguese(locale) {
        portuguese_text.into()
    } else {
        gettext(locale, english)
    }
}

pub(super) fn title(locale: Locale) -> Cow<'static, str> {
    text(locale, "Schedule messages", "Agendar mensagens")
}

pub(super) fn show(app: &mut App, ui: &mut Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let panel = ui.max_rect();
    let width = (panel.width() - 36.0).clamp(0.0, 820.0);
    let column = Rect::from_min_size(
        pos2(panel.center().x - width / 2.0, panel.top() + 16.0),
        vec2(width, (panel.height() - 16.0).max(0.0)),
    );
    let room = super::caption_room(ui.ctx(), column, 250.0);
    egui::ScrollArea::vertical()
        .id_salt(("scheduled-page", &app.account().id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let column = column.translate(vec2(0.0, ui.cursor().top() - panel.top()));
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(column)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_width(width);
                    ui.add_space(room.top);
                    ui.horizontal(|ui| {
                        ui.add_space(room.left);
                        if theme::icon_button(
                            ui,
                            Icon::ArrowLeft,
                            20.0,
                            palette.secondary,
                            palette.text,
                            &gettext(locale, "Back"),
                        )
                        .clicked()
                        {
                            app.actions.push(Action::Open(Page::Chats));
                        }
                        theme::text(ui, title(locale), theme::bold(24.0), palette.text);
                    });
                    ui.add_space(18.0);
                    form(app, ui, &palette);
                    ui.add_space(22.0);
                    records(app, ui);
                    ui.add_space(16.0);
                },
            );
        });
}

fn form(app: &mut App, ui: &mut Ui, palette: &Palette) {
    let locale = app.locale;
    Frame::new()
        .fill(palette.surface)
        .corner_radius(12.0)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(text(locale, "Recipients", "Destinatários"));
            recipients(app, ui, palette);
            ui.add_space(10.0);
            ui.columns(2, |columns| {
                columns[0].label(text(locale, "Date", "Data"));
                date_picker(&mut columns[0], palette, locale, &mut app.schedule_draft.date);
                columns[1].label(text(locale, "Time", "Horário"));
                time_picker(&mut columns[1], palette, locale, &mut app.schedule_draft.time);
            });
            ui.add_space(10.0);
            recurrence(ui, palette, locale, &mut app.schedule_draft.repeat);
            ui.add_space(10.0);
            ui.label(text(locale, "Message", "Mensagem"));
            ui.add(
                egui::TextEdit::multiline(&mut app.schedule_draft.text)
                    .background_color(palette.panel)
                    .desired_width(ui.available_width())
                    .desired_rows(3),
            );

            let draft = &app.schedule_draft;
            let saving = draft.saving;
            let valid_time = schedule_time(draft.date, draft.time).is_some_and(|at| at > now());
            let can_save = !app.backend.is_offline()
                && !draft.recipients.is_empty()
                && !draft.text.trim().is_empty()
                && valid_time;
            let note = if draft.date.is_some() && draft.time.is_some() && !valid_time {
                text(locale, "Choose a valid future date and time.", "Selecione uma data e um horário futuros válidos.")
            } else {
                text(locale, "Uses this computer’s time zone. If 4zap is offline at that time, the message waits for the next connection.", "Usa o fuso horário deste computador. Se o 4zap estiver desconectado no horário, a mensagem aguarda a próxima conexão.")
            };
            theme::paragraph(ui, note, theme::regular(12.5), palette.secondary);
            ui.add_space(6.0);
            ui.add_enabled_ui(can_save && !saving, |ui| {
                let label = if saving {
                    text(locale, "Saving…", "Salvando…")
                } else {
                    text(locale, "Schedule", "Agendar")
                };
                if theme::soft_button(ui, palette, Some(Icon::Calendar), &label, true).clicked() {
                    app.actions.push(Action::ScheduleText);
                }
            });
        });
}

fn picker_button(ui: &mut Ui, palette: &Palette, icon: Icon, label: &str) -> egui::Response {
    let response = ui.add(
        egui::Button::image_and_text(icon.image(palette.secondary, 16.0), label)
            .min_size(vec2(ui.available_width(), 32.0))
            .fill(palette.panel)
            .corner_radius(6)
            .truncate(),
    );
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, response.rect, 6.0);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn date_picker(ui: &mut Ui, palette: &Palette, locale: Locale, chosen: &mut Option<Date>) {
    let label = chosen.map_or_else(
        || text(locale, "Select date", "Selecionar data").into_owned(),
        |date| {
            if portuguese(locale) {
                format!("{:02}/{:02}/{}", date.day(), date.month(), date.year())
            } else {
                date.to_string()
            }
        },
    );
    let button = picker_button(ui, palette, Icon::Calendar, &label);
    let today = util::today();
    let id = button.id.with("month");
    if button.clicked() {
        let month = chosen.unwrap_or(today).max(today).first_of_month();
        ui.ctx().data_mut(|data| data.insert_temp(id, month));
    }
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(widgets::menu_frame(palette))
        .width(calendar::CELL * 7.0)
        .show(|ui| {
            let month = ui
                .ctx()
                .data(|data| data.get_temp::<Date>(id))
                .unwrap_or_else(|| today.first_of_month());
            let mut next = month;
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(month > today.first_of_month(), |ui| {
                        theme::icon_button(
                            ui,
                            Icon::ChevronLeft,
                            16.0,
                            palette.secondary,
                            palette.text,
                            &gettext(locale, "Previous month"),
                        )
                    })
                    .inner
                    .clicked()
                {
                    next = calendar::month_step(month, -1);
                }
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
                        next = calendar::month_step(month, 1);
                    }
                    theme::text(
                        ui,
                        util::month_heading(locale, month),
                        theme::medium(14.0),
                        palette.text,
                    );
                });
            });
            if next != month {
                ui.ctx().data_mut(|data| data.insert_temp(id, next));
            }
            ui.add_space(5.0);
            if let Some(day) =
                calendar::month_grid(ui, palette, locale, "schedule-day", month, *chosen, |day| {
                    day >= today
                })
            {
                *chosen = Some(day);
                ui.close();
            }
        });
}

fn time_picker(ui: &mut Ui, palette: &Palette, locale: Locale, chosen: &mut Option<Time>) {
    let label = chosen.map_or_else(
        || text(locale, "Select time", "Selecionar horário").into_owned(),
        |time| format!("{:02}:{:02}", time.hour(), time.minute()),
    );
    let button = picker_button(ui, palette, Icon::Clock, &label);
    let opened = button.clicked();
    let id = button.id.with("time");
    if opened {
        let initial = chosen.unwrap_or_else(|| jiff::ZonedDateTime::now().time());
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, (initial.hour(), initial.minute())));
    }
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(widgets::menu_frame(palette))
        .width(190.0)
        .show(|ui| {
            let (mut hour, mut minute) = ui
                .ctx()
                .data(|data| data.get_temp::<(i8, i8)>(id))
                .unwrap_or_default();
            ui.columns(2, |columns| {
                columns[0].strong(text(locale, "Hour", "Hora"));
                time_options(&mut columns[0], "hours", &mut hour, 24, opened);
                columns[1].strong(text(locale, "Minute", "Minuto"));
                time_options(&mut columns[1], "minutes", &mut minute, 60, opened);
            });
            ui.ctx()
                .data_mut(|data| data.insert_temp(id, (hour, minute)));
            ui.add_space(6.0);
            if theme::soft_button(
                ui,
                palette,
                Some(Icon::Check),
                &text(locale, "Confirm", "Confirmar"),
                true,
            )
            .clicked()
            {
                *chosen = Time::new(hour, minute, 0, 0).ok();
                ui.close();
            }
        });
}

fn time_options(ui: &mut Ui, id: &'static str, chosen: &mut i8, count: i8, opened: bool) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(162.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for value in 0..count {
                let selected = value == *chosen;
                let response = ui.add_sized(
                    vec2(ui.available_width(), 24.0),
                    egui::Button::selectable(selected, format!("{value:02}")),
                );
                theme::reveal_focus(&response);
                if opened && selected {
                    response.scroll_to_me(Some(Align::Center));
                }
                if response.clicked() {
                    *chosen = value;
                }
            }
        });
}

fn repeat_unit(locale: Locale, unit: RepeatUnit, singular: bool) -> Cow<'static, str> {
    match (unit, singular) {
        (RepeatUnit::Minutes, false) => text(locale, "Minutes", "Minutos"),
        (RepeatUnit::Hours, false) => text(locale, "Hours", "Horas"),
        (RepeatUnit::Days, false) => text(locale, "Days", "Dias"),
        (RepeatUnit::Weeks, false) => text(locale, "Weeks", "Semanas"),
        (RepeatUnit::Months, false) => text(locale, "Months", "Meses"),
        (RepeatUnit::Minutes, true) => text(locale, "minute", "minuto"),
        (RepeatUnit::Hours, true) => text(locale, "hour", "hora"),
        (RepeatUnit::Days, true) => text(locale, "day", "dia"),
        (RepeatUnit::Weeks, true) => text(locale, "week", "semana"),
        (RepeatUnit::Months, true) => text(locale, "month", "mês"),
    }
}

fn recurrence(ui: &mut Ui, palette: &Palette, locale: Locale, repeat: &mut Option<ScheduleRepeat>) {
    let mut enabled = repeat.is_some();
    if ui
        .checkbox(
            &mut enabled,
            text(locale, "Repeat message", "Repetir mensagem"),
        )
        .changed()
    {
        *repeat = enabled.then_some(ScheduleRepeat {
            every: NonZeroU32::MIN,
            unit: RepeatUnit::Days,
        });
    }
    if let Some(repeat) = repeat {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(locale, "Every", "A cada"));
            let mut value = repeat.every.get();
            Frame::new()
                .fill(palette.panel)
                .corner_radius(6.0)
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.add(egui::DragValue::new(&mut value).range(1..=u32::MAX));
                });
            if let Some(value) = NonZeroU32::new(value) {
                repeat.every = value;
            }
            Frame::new()
                .fill(palette.panel)
                .corner_radius(6.0)
                .inner_margin(Margin::symmetric(2, 3))
                .show(ui, |ui| {
                    egui::ComboBox::from_id_salt("repeat-unit")
                        .selected_text(repeat_unit(locale, repeat.unit, false))
                        .show_ui(ui, |ui| {
                            for unit in RepeatUnit::ALL {
                                ui.selectable_value(
                                    &mut repeat.unit,
                                    unit,
                                    repeat_unit(locale, unit, false),
                                );
                            }
                        });
                });
        });
    }
}

fn recipients(app: &mut App, ui: &mut Ui, palette: &Palette) {
    let locale = app.locale;
    let popup_id = ui.make_persistent_id("scheduled-recipients-menu");
    let chosen = &app.schedule_draft.recipients;
    let mut remove = None;
    let button = Frame::new()
        .fill(palette.panel)
        .corner_radius(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !chosen.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(6.0);
                    for (index, id) in chosen.iter().enumerate() {
                        let name = if app.chat(id).is_some_and(|chat| chat.locked) {
                            text(locale, "Locked chat", "Conversa trancada").into_owned()
                        } else {
                            app.chat_title_of(id)
                        };
                        if theme::soft_button(ui, palette, Some(Icon::X), &name, true)
                            .on_hover_text(text(locale, "Remove recipient", "Remover destinatário"))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    }
                });
            }
            ui.push_id("scheduled-recipients-trigger", |ui| {
                picker_button(
                    ui,
                    palette,
                    Icon::ChevronDown,
                    &text(
                        locale,
                        "Add contacts or groups",
                        "Adicionar contatos ou grupos",
                    ),
                )
            })
            .inner
        })
        .inner;
    if let Some(index) = remove {
        app.schedule_draft.recipients.remove(index);
    }
    let width = button.rect.width();
    egui::Popup::menu(&button)
        .id(popup_id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(widgets::menu_frame(palette))
        .width(width)
        .show(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut app.schedule_draft.search)
                    .desired_width(f32::INFINITY)
                    .background_color(palette.panel)
                    .hint_text(text(
                        locale,
                        "Search contacts and groups",
                        "Buscar contatos e grupos",
                    )),
            );
            if button.clicked() {
                search.request_focus();
            }
            ui.add_space(5.0);
            let needle = search_key(app.schedule_draft.search.trim());
            let mut choices: Vec<_> = app
                .chats
                .iter()
                .filter(|chat| matches!(chat.kind, ChatKind::Direct | ChatKind::Group))
                .filter(|chat| !chat.locked && chat.can_send() && !app.blocklist.contains(&chat.id))
                .map(|chat| (chat.id.clone(), app.chat_title(chat)))
                .collect();
            choices.extend(
                super::dialogs::contact_choices(app, &needle)
                    .into_iter()
                    .filter(|contact| {
                        app.chat(&contact.id).is_none() && !app.blocklist.contains(&contact.id)
                    })
                    .map(|contact| {
                        let name = app.display_name(&contact.id);
                        (contact.id, name)
                    }),
            );
            choices.retain(|(id, name)| {
                needle.is_empty()
                    || search_matches(&search_key(name), &needle)
                    || id.contains(&needle)
            });
            choices.sort_by_cached_key(|(_, name)| search_key(name));
            if choices.is_empty() {
                ui.label(text(locale, "No results", "Nenhum resultado"));
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for (id, name) in choices {
                        let index = app
                            .schedule_draft
                            .recipients
                            .iter()
                            .position(|chosen| chosen == &id);
                        let row = egui::Button::selectable(index.is_some(), name)
                            .min_size(vec2(ui.available_width(), 28.0));
                        if ui.add(row).clicked() {
                            match index {
                                Some(index) => {
                                    app.schedule_draft.recipients.remove(index);
                                }
                                None => app.schedule_draft.recipients.push(id),
                            }
                        }
                    }
                });
        });
}

fn records(app: &mut App, ui: &mut Ui) {
    let locale = app.locale;
    let palette = app.palette;
    theme::text(
        ui,
        text(locale, "Scheduled messages", "Mensagens agendadas"),
        theme::bold(18.0),
        palette.text,
    );
    ui.add_space(8.0);
    let rows: Vec<_> = app
        .scheduled_texts
        .iter()
        .filter(|row| !app.chat(&row.chat).is_some_and(|chat| chat.locked))
        .collect();
    if rows.is_empty() {
        theme::paragraph(
            ui,
            text(
                locale,
                "No scheduled messages.",
                "Nenhuma mensagem agendada.",
            ),
            theme::regular(13.0),
            palette.secondary,
        );
        return;
    }
    let mut cancel = None;
    Card::new().size(CardSize::Sm).show(ui, |ui| {
        let message_width = (ui.available_width() - 547.0).clamp(135.0, 235.0);
        egui::ScrollArea::horizontal()
            .id_salt("scheduled-records-scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                use egui_extras::{Column, TableBuilder};
                ui.visuals_mut().faint_bg_color = palette.surface;
                ui.spacing_mut().item_spacing = vec2(12.0, 3.0);
                TableBuilder::new(ui)
                    .id_salt("schedule-records")
                    .vscroll(false)
                    .striped(true)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .column(Column::exact(130.0).clip(true))
                    .column(Column::exact(message_width).clip(true))
                    .column(Column::exact(137.0).clip(true))
                    .column(Column::exact(122.0).clip(true))
                    .column(Column::exact(110.0).clip(true))
                    .header(32.0, |mut header| {
                        for label in [
                            text(locale, "Recipient", "Destinatário"),
                            text(locale, "Message", "Mensagem"),
                            text(locale, "Date and time", "Data e horário"),
                            text(locale, "Status", "Status"),
                        ] {
                            header.col(|ui| {
                                theme::text(ui, label, theme::semibold(12.5), palette.secondary);
                            });
                        }
                        header.col(|_| {});
                    })
                    .body(|body| {
                        body.rows(47.0, rows.len(), |mut table_row| {
                            let row = rows[table_row.index()];
                            table_row
                                .col(|ui| bounded_text(ui, &app.chat_title_of(&row.chat), 130.0));
                            table_row.col(|ui| bounded_text(ui, &row.text, message_width));
                            table_row.col(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(schedule_stamp(row.at, portuguese(locale)));
                                    if let Some(repeat) = row.repeat {
                                        let count = repeat.every.get();
                                        let unit = repeat_unit(locale, repeat.unit, count == 1)
                                            .to_lowercase();
                                        let each = text(locale, "Every", "A cada");
                                        theme::text(
                                            ui,
                                            format!("{each} {count} {unit}"),
                                            theme::regular(11.5),
                                            palette.secondary,
                                        );
                                    }
                                });
                            });
                            table_row.col(|ui| status_badge(ui, locale, row.status));
                            table_row.col(|ui| {
                                if row.status == ScheduleStatus::Pending {
                                    let label = if row.repeat.is_some() {
                                        text(locale, "Cancel series", "Cancelar série")
                                    } else {
                                        text(locale, "Cancel", "Cancelar")
                                    };
                                    if ui
                                        .add(
                                            Button::new(label)
                                                .variant(ButtonVariant::Outline)
                                                .size(ButtonSize::Sm),
                                        )
                                        .clicked()
                                    {
                                        cancel = Some(row.id);
                                    }
                                }
                            });
                        });
                    });
            });
    });
    if let Some(id) = cancel {
        app.actions.push(Action::CancelSchedule(id));
    }
}

fn status_badge(ui: &mut Ui, locale: Locale, status: ScheduleStatus) {
    let (label, variant) = match status {
        ScheduleStatus::Pending => (text(locale, "Pending", "Pendente"), BadgeVariant::Outline),
        ScheduleStatus::Sending => (text(locale, "Sending", "Enviando"), BadgeVariant::Secondary),
        ScheduleStatus::Sent => (text(locale, "Sent", "Enviada"), BadgeVariant::Default),
        ScheduleStatus::Failed => (text(locale, "Failed", "Falhou"), BadgeVariant::Destructive),
        ScheduleStatus::Cancelled => (
            text(locale, "Cancelled", "Cancelada"),
            BadgeVariant::Secondary,
        ),
        ScheduleStatus::Unconfirmed => (
            text(locale, "Unconfirmed", "Sem confirmação"),
            BadgeVariant::Outline,
        ),
    };
    ui.add(Badge::new(label).variant(variant));
}

fn bounded_text(ui: &mut Ui, text: &str, width: f32) {
    let color = ui.visuals().text_color();
    let line = super::widgets::line(ui, text, theme::regular(13.0), color, width, 1);
    let (rect, response) = ui.allocate_exact_size(vec2(width, line.size().y), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        line.paint(ui, rect.min, color);
    }
    if line.galley.elided || text.contains('\n') {
        response.on_hover_text(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Modifiers, PointerButton, Pos2, Shape};

    fn frame(
        ctx: &Context,
        events: Vec<Event>,
        draw: &mut impl FnMut(&mut Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(460.0, 450.0))),
                events,
                ..Default::default()
            },
            draw,
        );
        output.textures_delta.clear();
        output.shapes
    }

    fn click(ctx: &Context, pos: Pos2, draw: &mut impl FnMut(&mut Ui)) {
        frame(ctx, vec![Event::PointerMoved(pos)], draw);
        for pressed in [true, false] {
            frame(
                ctx,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
                draw,
            );
        }
        frame(ctx, Vec::new(), draw);
        frame(ctx, Vec::new(), draw);
    }

    fn labels(shapes: &[egui::epaint::ClippedShape], label: &str) -> Vec<Pos2> {
        shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    let center = text.pos + text.galley.size() / 2.0;
                    shape.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn recipient_search_stays_open_and_selection_can_be_changed() {
        let dir = tempfile::tempdir().unwrap();
        let app = std::cell::RefCell::new(
            App::headless(
                crate::paths::AppDirs::under(dir.path()),
                crate::settings::Settings::default(),
            )
            .0,
        );
        let first = "15550002222@s.whatsapp.net";
        let second = "120363000000001@g.us";
        app.borrow_mut().locale = Locale::English;
        app.borrow_mut().chats = vec![
            crate::model::Chat::new(first.into(), "Ada Lovelace".into()),
            crate::model::Chat::new(second.into(), "Rust Berlin".into()),
        ];
        let ctx = Context::default();
        let mut draw = |ui: &mut Ui| recipients(&mut app.borrow_mut(), ui, &Palette::dark());
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(
            &ctx,
            labels(&shapes, "Add contacts or groups")[0],
            &mut draw,
        );
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(
            &ctx,
            labels(&shapes, "Search contacts and groups")[0],
            &mut draw,
        );
        assert!(egui::Popup::is_any_open(&ctx));
        let shapes = frame(&ctx, vec![Event::Text("Ada".into())], &mut draw);
        assert!(labels(&shapes, "Rust Berlin").is_empty());
        click(&ctx, labels(&shapes, "Ada Lovelace")[0], &mut draw);
        assert!(egui::Popup::is_any_open(&ctx));
        app.borrow_mut().schedule_draft.search.clear();
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Rust Berlin")[0], &mut draw);
        assert_eq!(app.borrow().schedule_draft.recipients, [first, second]);
        click(&ctx, pos2(10.0, 430.0), &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Ada Lovelace")[0], &mut draw);
        assert_eq!(app.borrow().schedule_draft.recipients, [second]);
    }

    #[test]
    fn the_schedule_calendar_skips_past_days_and_can_pick_next_month() {
        let clock = "2026-11-04T14:30:00Z".parse::<jiff::Timestamp>().unwrap();
        let _clock = util::fixed_clock::set(util::fixed_clock::Clock {
            now: clock.as_second(),
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        });
        let ctx = Context::default();
        let chosen = std::cell::Cell::new(None);
        let mut draw = |ui: &mut Ui| {
            let mut value = chosen.get();
            date_picker(ui, &Palette::dark(), Locale::English, &mut value);
            chosen.set(value);
        };
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Select date")[0], &mut draw);
        let day = |year: i16, month: i8, day: i8| {
            ctx.read_response(egui::Id::unique(("schedule-day", year, month, day)))
                .unwrap()
        };
        assert!(!day(2026, 11, 3).sense.senses_click());
        let next = super::super::focus::named_button(&ctx, "Next month").unwrap();
        click(
            &ctx,
            ctx.read_response(next).unwrap().rect.center(),
            &mut draw,
        );
        click(&ctx, day(2026, 12, 2).rect.center(), &mut draw);
        assert_eq!(chosen.get(), Date::new(2026, 12, 2).ok());
        assert!(!egui::Popup::is_any_open(&ctx));
    }

    #[test]
    fn the_schedule_clock_selects_hours_and_minutes_before_confirming() {
        let ctx = Context::default();
        let chosen = std::cell::Cell::new(Some(Time::MIN));
        let mut draw = |ui: &mut Ui| {
            let mut value = chosen.get();
            time_picker(ui, &Palette::dark(), Locale::English, &mut value);
            chosen.set(value);
        };
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "00:00")[0], &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        let hours = labels(&shapes, "01")
            .into_iter()
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        let minutes = labels(&shapes, "02")
            .into_iter()
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        click(&ctx, hours, &mut draw);
        click(&ctx, minutes, &mut draw);
        assert_eq!(chosen.get(), Some(Time::MIN));
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Confirm")[0], &mut draw);
        assert_eq!(chosen.get(), Time::new(1, 2, 0, 0).ok());
        assert!(!egui::Popup::is_any_open(&ctx));
    }
}
