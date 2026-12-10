//! The active account's scheduled messages and the form for a new one.

use std::borrow::Cow;
use std::num::NonZeroU32;

use egui::{Align, Frame, Layout, Margin, Rect, RichText, Stroke, TextStyle, Ui, pos2, vec2};
use egui_extras::{Column, TableBuilder};
use jiff::civil::{Date, Time};

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{
    AccountId, Action, ChatId, ChatKind, ComposerFormat, Dialog, Page, PickerTab, RepeatUnit,
    ScheduleAttachment, ScheduleRepeat, ScheduleStatus, ScheduledText,
};
use crate::theme::{self, Icon, Palette};
use crate::util::{self, now, schedule_stamp, schedule_time, search_key, search_matches};

use super::{calendar, widgets};

pub(super) mod api_template;
mod filters;
mod pagination;

const STATUS_COLUMN_WIDTH: f32 = 122.0;
const RECORDS_TABLE_MIN_WIDTH: f32 = 720.0;

fn portuguese(locale: Locale) -> bool {
    matches!(
        locale,
        Locale::PortugueseBrazil | Locale::PortuguesePortugal
    )
}

pub(crate) fn text(
    locale: Locale,
    english: &'static str,
    portuguese_text: &'static str,
) -> Cow<'static, str> {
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
    let inset = if panel.width() < 440.0 { 12.0 } else { 18.0 };
    let width = (panel.width() - 2.0 * inset).clamp(0.0, 820.0);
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
                        ui.vertical(|ui| {
                            ui.set_max_width((ui.available_width() - room.right).max(1.0));
                            ui.add(
                                egui::Label::new(RichText::new(title(locale)).heading().strong())
                                    .wrap(),
                            );
                        });
                    });
                    ui.add_space(12.0);
                    form(app, ui, &palette);
                    ui.add_space(16.0);
                    records(app, ui);
                    ui.add_space(16.0);
                },
            );
        });
}

fn form(app: &mut App, ui: &mut Ui, palette: &Palette) {
    let locale = app.locale;
    let id = editor_id(&app.account().id);
    let picker_open = app.picker.is_some();
    Frame::new()
        .fill(palette.surface)
        .corner_radius(12.0)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let heading = required_label(ui, palette, &text(locale, "Recipients", "Destinatários"));
            recipients(app, ui, palette, heading.id);
            ui.add_space(12.0);
            let offline = app.backend.is_offline();
            let draft = &mut app.schedule_draft;
            let previous_date_time = (draft.date, draft.time);
            let earliest = Some(util::today());
            if ui.available_width() >= 320.0 {
                ui.columns(2, |columns| {
                    date_picker(&mut columns[0], palette, locale, &mut draft.date, earliest);
                    time_picker(&mut columns[1], palette, locale, &mut draft.time, true);
                });
            } else {
                date_picker(ui, palette, locale, &mut draft.date, earliest);
                time_picker(ui, palette, locale, &mut draft.time, true);
            }
            draft.date_time_edited |= previous_date_time != (draft.date, draft.time);
            let valid_time = schedule_time(draft.date, draft.time).is_some_and(|at| at > now());
            let invalid_time = draft.date.is_some() && draft.time.is_some() && !valid_time;
            if invalid_time {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    text(locale, "Choose a valid future date and time.", "Selecione uma data e um horário futuros válidos."),
                );
            }
            ui.add_space(10.0);
            recurrence(ui, palette, locale, &mut draft.repeat);
            ui.add_space(12.0);
            let saving = draft.saving;
            let picking_files = draft.picking_files;
            let mut actions = Vec::new();
            let mut picker_anchor = None;
            ui.add_enabled_ui(!saving && !picking_files, |ui| {
                let heading = ui.horizontal(|ui| {
                    let heading = required_label(ui, palette, &text(locale, "Message", "Mensagem"));
                    if draft.can_use_picker() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::soft_button(ui, palette, Some(Icon::Code), "API", false).clicked() {
                                actions.push(Action::ShowDialog(Dialog::ScheduleTemplate));
                            }
                        });
                    }
                    heading
                }).inner;
                picker_anchor = attachment_controls(ui, palette, locale, draft.attachment.as_ref(),
                    draft.can_use_picker().then_some(picker_open), &mut actions);
                match &draft.attachment {
                    None => {
                        required_field(message_editor(ui, palette, locale, id, &mut draft.text, 6), heading.id);
                    }
                    Some(ScheduleAttachment::Files(_)) => {
                        let label = ui.label(text(locale, "Caption (optional)", "Legenda (opcional)"));
                        message_editor(ui, palette, locale, id, &mut draft.text, 6).labelled_by(label.id);
                    }
                    Some(_) => {}
                }
            });
            let has_recipients = !draft.recipients.is_empty();
            let has_message = draft.has_message();
            let can_save = !offline && !picking_files && has_recipients && has_message && valid_time;
            app.picker_anchor = picker_anchor;
            app.actions.extend(actions);
            ui.add_space(8.0);
            let note = text(
                locale,
                "Uses this computer’s time zone. If 4zap is offline at that time, the message waits for the next connection.",
                "Usa o fuso horário deste computador. Se o 4zap estiver desconectado no horário, a mensagem aguarda a próxima conexão.",
            );
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width().min(520.0));
                ui.label(RichText::new(note).small().color(palette.secondary));
            });
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            let footer = |ui: &mut Ui| {
                let label = text(locale, "Schedule", "Agendar");
                if ui
                    .add_enabled_ui(can_save && !saving, |ui| {
                        theme::pill_button(ui, palette, &label, can_save)
                    })
                    .inner
                    .clicked()
                {
                    app.actions.push(Action::ScheduleText);
                }
                let hint = if saving {
                    ui.spinner();
                    Some(text(locale, "Saving…", "Salvando…"))
                } else if offline {
                    Some(text(locale, "Connect to WhatsApp to schedule a message.", "Conecte-se ao WhatsApp para agendar uma mensagem."))
                } else if !has_recipients {
                    Some(text(locale, "Choose at least one recipient.", "Escolha pelo menos um destinatário."))
                } else if !valid_time && !invalid_time {
                    Some(text(locale, "Choose a date and time.", "Escolha a data e o horário."))
                } else if !has_message && !invalid_time {
                    Some(text(locale, "Write a message or add content.", "Escreva uma mensagem ou adicione conteúdo."))
                } else {
                    None
                };
                if let Some(hint) = hint {
                    ui.add(egui::Label::new(RichText::new(hint).small().color(palette.secondary)).wrap());
                }
            };
            if ui.available_width() >= 440.0 {
                ui.horizontal(footer);
            } else {
                ui.vertical(footer);
            }
        });
}

fn attachment_controls(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    attachment: Option<&ScheduleAttachment>,
    picker_open: Option<bool>,
    actions: &mut Vec<Action>,
) -> Option<Rect> {
    let mut anchor = None;
    ui.horizontal_wrapped(|ui| {
        if let Some(open) = picker_open {
            let button = theme::icon_button(
                ui,
                Icon::Smile,
                22.0,
                if open {
                    palette.accent
                } else {
                    palette.secondary
                },
                palette.text,
                &text(
                    locale,
                    "Emoji, GIFs, and stickers",
                    "Emojis, GIFs e figurinhas",
                ),
            );
            theme::focus_outline(ui, button.id, button.rect, 5.0);
            anchor = ui.is_rect_visible(button.rect).then_some(button.rect);
            if button.clicked() {
                actions.push(if open {
                    Action::ClosePicker
                } else {
                    Action::TogglePicker(PickerTab::Emoji)
                });
            }
        }
        if matches!(attachment, None | Some(ScheduleAttachment::Files(_))) {
            for (documents, icon, label) in [
                (false, Icon::Paperclip, text(locale, "Files", "Arquivos")),
                (
                    true,
                    Icon::FileText,
                    text(locale, "Documents", "Documentos"),
                ),
            ] {
                if theme::soft_button(ui, palette, Some(icon), &label, false).clicked() {
                    actions.push(Action::PickScheduleFiles { documents });
                }
            }
        }
        if matches!(attachment, None | Some(ScheduleAttachment::Location(_)))
            && theme::soft_button(
                ui,
                palette,
                Some(Icon::MapPin),
                &text(locale, "Location", "Localização"),
                attachment.is_some(),
            )
            .clicked()
        {
            actions.push(Action::ShowDialog(Dialog::ScheduleLocation));
        }
        if matches!(attachment, None | Some(ScheduleAttachment::Poll(_)))
            && theme::soft_button(
                ui,
                palette,
                Some(Icon::ListChecks),
                &text(locale, "Poll", "Enquete"),
                attachment.is_some(),
            )
            .clicked()
        {
            actions.push(Action::ShowDialog(Dialog::SchedulePoll));
        }
    });
    let remove = text(locale, "Remove", "Remover");
    let mut row = |ui: &mut Ui, label: &str, action| {
        ui.horizontal(|ui| {
            if theme::icon_button(ui, Icon::X, 14.0, palette.secondary, palette.text, &remove)
                .clicked()
            {
                actions.push(action);
            }
            ui.add(egui::Label::new(label).truncate())
                .on_hover_text(label);
        });
    };
    match attachment {
        Some(ScheduleAttachment::Files(files)) => {
            for (index, file) in files.iter().enumerate() {
                let name = file
                    .path
                    .file_name()
                    .unwrap_or(file.path.as_os_str())
                    .to_string_lossy();
                let label = if file.document {
                    format!("{} · {name}", text(locale, "Document", "Documento"))
                } else {
                    name.into_owned()
                };
                ui.push_id(index, |ui| {
                    row(ui, &label, Action::RemoveScheduleFile(index))
                });
            }
        }
        Some(ScheduleAttachment::Location(spot)) => {
            row(ui, &spot.text(), Action::SetScheduleAttachment(None))
        }
        Some(ScheduleAttachment::Poll(poll)) => {
            row(ui, &poll.question, Action::SetScheduleAttachment(None))
        }
        Some(ScheduleAttachment::Sticker(path)) => {
            let label = text(locale, "Sticker", "Figurinha");
            row(ui, &label, Action::SetScheduleAttachment(None));
            super::picker::scheduled_preview(ui, palette, path);
        }
        Some(ScheduleAttachment::Gif(gif)) => {
            row(ui, "GIF", Action::SetScheduleAttachment(None));
            if let Some(path) = &gif.still {
                super::picker::scheduled_preview(ui, palette, path);
            }
        }
        None => {}
    }
    ui.add_space(4.0);
    anchor
}

fn required_label(ui: &mut Ui, palette: &Palette, label: &str) -> egui::Response {
    let color = theme::readable_on(palette.surface, palette.danger, palette.text, 4.5);
    let mut job = egui::text::LayoutJob::default();
    for part in [
        RichText::new(label).strong(),
        RichText::new("\u{a0}*").strong().color(color),
    ] {
        part.append_to(
            &mut job,
            ui.style(),
            egui::FontSelection::Default,
            Align::Center,
        );
    }
    ui.add(egui::Label::new(job).wrap())
}

fn required_field(response: egui::Response, label: egui::Id) -> egui::Response {
    let response = response.labelled_by(label);
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_required());
    response
}

pub(crate) fn editor_id(account: &AccountId) -> egui::Id {
    egui::Id::unique(("scheduled-message", account))
}

pub(crate) fn insert_emoji(ctx: &egui::Context, id: egui::Id, draft: &mut String, emoji: &str) {
    use egui::text::{CCursor, CCursorRange};

    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let selection_id = id.with("format-selection");
    let selection = ctx.data(|data| data.get_temp::<CCursorRange>(selection_id));
    let at = selection.map_or_else(|| draft.chars().count(), |range| range.primary.index.0);
    let at = at.min(draft.chars().count());
    let byte = draft
        .char_indices()
        .nth(at)
        .map_or(draft.len(), |(byte, _)| byte);
    draft.insert_str(byte, emoji);
    let selection = CCursorRange::one(CCursor::new(at + emoji.chars().count()));
    state.cursor.set_char_range(Some(selection));
    egui::TextEdit::store_state(ctx, id, state);
    ctx.data_mut(|data| data.insert_temp(selection_id, selection));
    ctx.memory_mut(|memory| memory.request_focus(id));
}

pub(super) fn message_editor(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    draft: &mut String,
    rows: usize,
) -> egui::Response {
    use ComposerFormat::*;
    use egui::text::{CCursor, CCursorRange};

    let buttons = [
        (Bold, Icon::Bold, text(locale, "Bold", "Negrito")),
        (Italic, Icon::Italic, text(locale, "Italic", "Itálico")),
        (
            Strikethrough,
            Icon::Strikethrough,
            text(locale, "Strikethrough", "Tachado"),
        ),
        (
            Monospace,
            Icon::Monospace,
            text(locale, "Monospace", "Monoespaçado"),
        ),
        (
            InlineCode,
            Icon::Code,
            text(locale, "Inline code", "Código inline"),
        ),
        (
            BulletedList,
            Icon::List,
            text(locale, "Bulleted list", "Marcadores"),
        ),
        (
            NumberedList,
            Icon::ListOrdered,
            text(locale, "Numbered list", "Lista numerada"),
        ),
        (Quote, Icon::Quote, text(locale, "Quote", "Citação")),
    ];
    let mut chosen = None;
    let editor = Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            Frame::new()
                .fill(palette.surface)
                .corner_radius(egui::CornerRadius {
                    nw: 5,
                    ne: 5,
                    ..Default::default()
                })
                .inner_margin(Margin::symmetric(5, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                    ui.horizontal_wrapped(|ui| {
                        for (format, icon, label) in buttons {
                            let button = theme::icon_button(
                                ui,
                                icon,
                                16.0,
                                palette.text,
                                palette.accent,
                                &label,
                            );
                            theme::focus_outline(ui, button.id, button.rect, 5.0);
                            if button.clicked() {
                                chosen = Some(format);
                            }
                        }
                    });
                });
            ui.add(egui::Separator::default().spacing(1.0));
            egui::TextEdit::multiline(draft)
                .id(id)
                .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                .desired_width(ui.available_width())
                .desired_rows(rows)
                .show(ui)
        })
        .inner;

    // The editor collapses its selection when focus moves to the toolbar.
    let selection_id = id.with("format-selection");
    let selection = ui.ctx().data_mut(|data| {
        if let Some(selection) = editor.cursor_range {
            data.insert_temp(selection_id, selection);
            Some(selection)
        } else if draft.is_empty() {
            data.remove::<CCursorRange>(selection_id);
            None
        } else {
            data.get_temp::<CCursorRange>(selection_id)
        }
    });
    if let Some(format) = chosen {
        let selection =
            selection.unwrap_or_else(|| CCursorRange::one(CCursor::new(draft.chars().count())));
        crate::markup::format_editor(ui.ctx(), id, draft, format, selection);
    }
    editor.response.response
}

fn picker_button(ui: &mut Ui, palette: &Palette, icon: Icon, label: &str) -> egui::Response {
    let response = ui.add(
        egui::Button::image_and_text(icon.image(palette.secondary, 16.0), label)
            .min_size(vec2(ui.available_width(), 32.0))
            .fill(palette.panel)
            .corner_radius(6)
            .wrap(),
    );
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, response.rect, 6.0);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn date_label(locale: Locale, date: Date) -> String {
    if portuguese(locale) {
        format!("{:02}/{:02}/{}", date.day(), date.month(), date.year())
    } else {
        date.to_string()
    }
}

pub(super) fn date_picker(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    chosen: &mut Option<Date>,
    earliest: Option<Date>,
) {
    let heading = text(locale, "Date", "Data");
    let heading = if earliest.is_some() {
        required_label(ui, palette, &heading)
    } else {
        ui.strong(heading)
    };
    let label = chosen.map_or_else(
        || text(locale, "Select date", "Selecionar data").into_owned(),
        |date| date_label(locale, date),
    );
    let button = picker_button(ui, palette, Icon::Calendar, &label);
    let button = if earliest.is_some() {
        required_field(button, heading.id)
    } else {
        button.labelled_by(heading.id)
    };
    let today = util::today();
    let id = button.id.with("month");
    if button.clicked() {
        let initial = chosen.unwrap_or(today);
        let month = earliest
            .map_or(initial, |earliest| initial.max(earliest))
            .first_of_month();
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
                    .add_enabled_ui(
                        earliest.is_none_or(|earliest| month > earliest.first_of_month()),
                        |ui| {
                            theme::icon_button(
                                ui,
                                Icon::ChevronLeft,
                                16.0,
                                palette.secondary,
                                palette.text,
                                &gettext(locale, "Previous month"),
                            )
                        },
                    )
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
            let day = egui::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() - 76.0).max(32.0))
                .show(ui, |ui| {
                    calendar::month_grid(
                        ui,
                        palette,
                        locale,
                        "schedule-day",
                        month,
                        chosen.map(|date| date..=date),
                        |day| earliest.is_none_or(|earliest| day >= earliest),
                    )
                })
                .inner;
            if let Some(day) = day {
                *chosen = Some(day);
                ui.close();
            }
        });
}

pub(super) fn time_picker(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    chosen: &mut Option<Time>,
    required: bool,
) {
    let heading = text(locale, "Time", "Horário");
    let heading = if required {
        required_label(ui, palette, &heading)
    } else {
        ui.strong(heading)
    };
    let label = chosen.map_or_else(
        || text(locale, "Select time", "Selecionar horário").into_owned(),
        |time| format!("{:02}:{:02}", time.hour(), time.minute()),
    );
    let button = picker_button(ui, palette, Icon::Clock, &label);
    let button = if required {
        required_field(button, heading.id)
    } else {
        button.labelled_by(heading.id)
    };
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
        .max_height((ui.ctx().content_rect().height() - 94.0).clamp(32.0, 162.0))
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
    let label = text(locale, "Repeat message", "Repetir mensagem");
    let (_, changed) = egui::Sides::new().shrink_left().wrap().show(
        ui,
        |ui| ui.label(label.as_ref()),
        |ui| {
            let response = widgets::switch(ui, &mut enabled);
            theme::reveal_focus(&response);
            theme::focus_outline(ui, response.id, response.rect, response.rect.height() / 2.0);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), enabled, &label)
            });
            response.changed()
        },
    );
    if changed {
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

fn recipients(app: &mut App, ui: &mut Ui, palette: &Palette, heading: egui::Id) {
    let locale = app.locale;
    let mut remove_recipient = None;
    Frame::new()
        .fill(palette.panel)
        .corner_radius(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let chosen = &app.schedule_draft.recipients;
            if !chosen.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(6.0);
                    for id in chosen {
                        let name = if app.chat(id).is_some_and(|chat| chat.locked) {
                            text(locale, "Locked chat", "Conversa trancada").into_owned()
                        } else {
                            app.chat_title_of(id)
                        };
                        ui.push_id(id, |ui| {
                            let remove = ui.add(
                                egui::Button::image_and_text(
                                    Icon::X.image(palette.text, 14.0),
                                    name,
                                )
                                .selected(true)
                                .wrap(),
                            );
                            theme::reveal_focus(&remove);
                            if remove
                                .on_hover_text(text(
                                    locale,
                                    "Remove recipient",
                                    "Remover destinatário",
                                ))
                                .clicked()
                            {
                                remove_recipient = Some(id.clone());
                            }
                        });
                    }
                });
            }
            let button = ui
                .push_id("scheduled-recipients-trigger", |ui| {
                    required_field(
                        picker_button(
                            ui,
                            palette,
                            Icon::ChevronRight,
                            &text(locale, "Select recipients", "Selecionar destinatários"),
                        ),
                        heading,
                    )
                })
                .inner;
            if button.clicked() {
                ui.ctx().data_mut(|data| {
                    data.insert_temp(super::dialogs::schedule_recipient_trigger_key(), button.id);
                });
                let dialog = Dialog::ScheduleRecipients(chosen.clone());
                app.actions.push(Action::ShowDialog(dialog));
            }
        });
    if let Some(id) = remove_recipient {
        app.actions.push(Action::RemoveScheduleRecipient(id));
    }
}

pub(super) fn recipient_dialog(app: &mut App, ui: &mut Ui, selected: &[ChatId]) {
    let locale = app.locale;
    let palette = app.palette;
    let height = ui.ctx().content_rect().height();
    ui.set_height(
        (height * 0.8)
            .clamp(300.0, 800.0)
            .min((height - 48.0).max(1.0)),
    );
    ui.spacing_mut().item_spacing.y = 4.0;
    super::dialogs::title(
        ui,
        app,
        &text(locale, "Select recipients", "Selecionar destinatários"),
    );
    let search = widgets::search_field(
        ui,
        locale,
        &palette,
        super::dialogs::schedule_recipient_search_id(),
        &mut app.schedule_draft.search,
        &text(
            locale,
            "Search contacts and groups",
            "Buscar contatos e grupos",
        ),
        ui.available_width(),
    );
    if ui.memory(|memory| memory.focused().is_none()) {
        search.request_focus();
    }

    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("schedule-recipients-footer")
            .max_rect(ui.available_rect_before_wrap())
            .layout(Layout::bottom_up(Align::Min)),
    );
    footer.horizontal_wrapped(|ui| {
        if theme::pill_button(ui, &palette, &text(locale, "Cancel", "Cancelar"), false).clicked() {
            app.actions.push(Action::CloseDialog);
        }
        if theme::pill_button(ui, &palette, &text(locale, "Confirm", "Confirmar"), true).clicked() {
            app.actions.push(Action::ConfirmScheduleRecipients);
        }
    });

    let needle = search_key(app.schedule_draft.search.trim());
    let mut choices: Vec<_> = app
        .chats
        .iter()
        .filter(|chat| matches!(chat.kind, ChatKind::Direct | ChatKind::Group))
        .filter(|chat| super::dialogs::forwardable(chat) && !app.blocklist.contains(&chat.id))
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
        needle.is_empty() || search_matches(&search_key(name), &needle) || id.contains(&needle)
    });
    choices.sort_by_cached_key(|(_, name)| search_key(name));

    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("schedule-recipient-list")
        .max_height((footer.min_rect().top() - ui.cursor().top() - 8.0).max(1.0))
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
        .show_rows(
            ui,
            super::dialogs::RECIPIENT_ROW_HEIGHT,
            choices.len(),
            |ui, range| {
                for (id, name) in &choices[range] {
                    if super::dialogs::recipient_row(app, ui, id, name, selected.contains(id), true)
                        .1
                    {
                        app.actions
                            .push(Action::ToggleScheduleRecipient(id.clone()));
                    }
                }
                if choices.is_empty() {
                    ui.label(text(locale, "No results", "Nenhum resultado"));
                }
            },
        );
}

fn records(app: &mut App, ui: &mut Ui) {
    let locale = app.locale;
    let palette = app.palette;
    let heading = ui.heading(text(locale, "Scheduled messages", "Mensagens agendadas"));
    ui.add_space(8.0);
    let previous_filters = app.schedule_history_filters;
    filters::show(ui, &palette, locale, &mut app.schedule_history_filters);
    let mut pagination = app.schedule_history_pagination;
    if app.schedule_history_filters != previous_filters {
        pagination.page = 0;
    }
    ui.add_space(8.0);
    let rows: Vec<_> = app
        .scheduled_texts
        .iter()
        .filter(|row| !app.chat(&row.chat).is_some_and(|chat| chat.locked))
        .filter(|row| app.schedule_history_filters.matches(row))
        .collect();
    let total = rows.len();
    let range = pagination.rows(total);
    if rows.is_empty() {
        app.schedule_history_pagination = pagination;
        let filters = &app.schedule_history_filters;
        let message = if filters.period.is_some() || filters.status.is_some() {
            text(
                locale,
                "No scheduled messages match these filters.",
                "Nenhuma mensagem agendada corresponde aos filtros.",
            )
        } else {
            text(
                locale,
                "No scheduled messages.",
                "Nenhuma mensagem agendada.",
            )
        };
        theme::paragraph(ui, message, theme::regular(13.0), palette.secondary);
        return;
    }
    let rows = &rows[range.clone()];
    let mut cancel = None;
    Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(12.0)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if ui.available_width() < RECORDS_TABLE_MIN_WIDTH {
                for (index, &row) in rows.iter().enumerate() {
                    if index > 0 {
                        ui.add_space(3.0);
                        ui.separator();
                        ui.add_space(3.0);
                    }
                    ui.push_id(row.id, |ui| {
                        ui.strong(app.chat_title_of(&row.chat));
                        bounded_text(ui, &row.text, ui.available_width(), 2);
                        ui.label(schedule_stamp(row.at, portuguese(locale)));
                        if let Some(repeat) = row.repeat {
                            ui.label(RichText::new(repeat_description(locale, repeat)).small());
                        }
                        ui.horizontal_wrapped(|ui| {
                            status_badge(ui, &palette, locale, row.status);
                            if cancel_button(ui, &palette, locale, row) {
                                cancel = Some(row.id);
                            }
                        });
                    });
                }
            } else {
                let message_width = (ui.available_width() - 560.0).min(235.0);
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
                    .column(Column::exact(STATUS_COLUMN_WIDTH).clip(true))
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
                            table_row.col(|ui| {
                                bounded_text(ui, &app.chat_title_of(&row.chat), 130.0, 1)
                            });
                            table_row.col(|ui| bounded_text(ui, &row.text, message_width, 1));
                            table_row.col(|ui| {
                                let stamp = schedule_stamp(row.at, portuguese(locale));
                                if let Some(repeat) = row.repeat {
                                    let font = theme::regular(11.5);
                                    let height = ui.text_style_height(&egui::TextStyle::Body)
                                        + ui.spacing().item_spacing.y
                                        + ui.fonts_mut(|fonts| fonts.row_height(&font));
                                    ui.allocate_ui_with_layout(
                                        vec2(ui.available_width(), height),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.label(stamp);
                                            theme::text(
                                                ui,
                                                repeat_description(locale, repeat),
                                                font,
                                                palette.secondary,
                                            );
                                        },
                                    );
                                } else {
                                    ui.label(stamp);
                                }
                            });
                            table_row.col(|ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(ui.available_width(), 22.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| status_badge(ui, &palette, locale, row.status),
                                );
                            });
                            table_row.col(|ui| {
                                if cancel_button(ui, &palette, locale, row) {
                                    cancel = Some(row.id);
                                }
                            });
                        });
                    });
            }
        });
    ui.add_space(8.0);
    if pagination::show(ui, &palette, locale, total, range, &mut pagination) {
        ui.scroll_to_rect_animation(
            heading.rect,
            Some(Align::Min),
            egui::style::ScrollAnimation::none(),
        );
    }
    app.schedule_history_pagination = pagination;
    if let Some(id) = cancel {
        app.actions.push(Action::ConfirmCancelSchedule(id));
    }
}

fn repeat_description(locale: Locale, repeat: ScheduleRepeat) -> String {
    let count = repeat.every.get();
    let unit = repeat_unit(locale, repeat.unit, count == 1).to_lowercase();
    let each = text(locale, "Every", "A cada");
    format!("{each} {count} {unit}")
}

fn cancel_button(ui: &mut Ui, palette: &Palette, locale: Locale, row: &ScheduledText) -> bool {
    if row.status != ScheduleStatus::Pending {
        return false;
    }
    let label = if row.repeat.is_some() {
        text(locale, "Cancel series", "Cancelar série")
    } else {
        text(locale, "Cancel", "Cancelar")
    };
    let button = ui.add(
        egui::Button::new(RichText::new(label).small())
            .stroke(Stroke::new(1.0, palette.outline))
            .corner_radius(6)
            .min_size(vec2(0.0, 26.0))
            .wrap(),
    );
    theme::reveal_focus(&button);
    theme::focus_outline(ui, button.id, button.rect, 6.0);
    button.clicked()
}

pub(super) fn confirm_cancel(app: &mut App, ui: &mut Ui, id: i64) {
    let Some(row) = app.scheduled_texts.iter().find(|row| {
        row.id == id
            && row.status == ScheduleStatus::Pending
            && !app.chat(&row.chat).is_some_and(|chat| chat.locked)
    }) else {
        app.actions.push(Action::CloseDialog);
        return;
    };
    let locale = app.locale;
    let (title, body, button) = if row.repeat.is_some() {
        (
            text(locale, "Cancel this series?", "Cancelar esta série?"),
            text(
                locale,
                "Future messages in this series will no longer be sent.",
                "Os próximos envios desta série serão cancelados.",
            ),
            text(locale, "Cancel series", "Cancelar série"),
        )
    } else {
        (
            text(
                locale,
                "Cancel this scheduled message?",
                "Cancelar esta mensagem agendada?",
            ),
            text(
                locale,
                "The scheduled message will not be sent.",
                "O envio desta mensagem será cancelado.",
            ),
            text(locale, "Cancel scheduled message", "Cancelar envio"),
        )
    };
    ui.heading(title);
    ui.strong(app.chat_title_of(&row.chat));
    ui.label(body);
    ui.add_space(6.0);
    let buttons = |ui: &mut Ui| {
        let keep = text(locale, "Keep schedule", "Manter agendamento");
        if theme::pill_button(ui, &app.palette, &keep, false).clicked() {
            app.actions.push(Action::CloseDialog);
        }
        let fill = app.palette.danger;
        let foreground = if theme::contrast(fill, egui::Color32::WHITE) >= 4.5 {
            egui::Color32::WHITE
        } else {
            egui::Color32::BLACK
        };
        let confirm = ui.add(
            egui::Button::new(RichText::new(button.as_ref()).color(foreground).strong())
                .fill(fill)
                .min_size(vec2(0.0, 32.0))
                .wrap(),
        );
        theme::reveal_focus(&confirm);
        theme::focus_outline(ui, confirm.id, confirm.rect, 6.0);
        #[cfg(any(test, feature = "demo"))]
        super::focus::name_button(ui.ctx(), &button, confirm.id);
        if confirm.clicked() {
            app.actions.push(Action::CancelSchedule(id));
            app.actions.push(Action::CloseDialog);
        }
    };
    if ui.available_width() >= 330.0 {
        ui.horizontal(buttons);
    } else {
        ui.vertical(buttons);
    }
}

fn status_label(locale: Locale, status: ScheduleStatus) -> Cow<'static, str> {
    match status {
        ScheduleStatus::Pending => text(locale, "Pending", "Pendente"),
        ScheduleStatus::Sending => text(locale, "Sending", "Enviando"),
        ScheduleStatus::Sent => text(locale, "Sent", "Enviada"),
        ScheduleStatus::Failed => text(locale, "Failed", "Falhou"),
        ScheduleStatus::Cancelled => text(locale, "Cancelled", "Cancelada"),
        ScheduleStatus::Unconfirmed => text(locale, "Unconfirmed", "Sem confirmação"),
    }
}

fn status_badge(ui: &mut Ui, palette: &Palette, locale: Locale, status: ScheduleStatus) {
    let label = status_label(locale, status);
    let color = match status {
        ScheduleStatus::Pending => palette.text,
        ScheduleStatus::Sending | ScheduleStatus::Cancelled => palette.secondary,
        ScheduleStatus::Sent => palette.accent,
        ScheduleStatus::Failed => palette.danger,
        ScheduleStatus::Unconfirmed => palette.warning,
    };
    let fill = theme::blend(palette.panel, color, 0.12);
    let foreground = theme::readable_on(fill, color, palette.text, 4.5);
    Frame::new()
        .fill(fill)
        .corner_radius(6.0)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(label).small().color(foreground)).wrap());
        });
}

fn bounded_text(ui: &mut Ui, text: &str, width: f32, rows: usize) {
    let color = ui.visuals().text_color();
    let line = super::widgets::line(
        ui,
        text,
        TextStyle::Body.resolve(ui.style()),
        color,
        width,
        rows,
    );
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
        frame_at(ctx, vec2(460.0, 450.0), events, draw)
    }

    fn frame_at(
        ctx: &Context,
        size: egui::Vec2,
        events: Vec<Event>,
        draw: &mut impl FnMut(&mut Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            draw,
        );
        output.textures_delta.clear();
        output.shapes
    }

    fn click(ctx: &Context, pos: Pos2, draw: &mut impl FnMut(&mut Ui)) {
        click_at(ctx, vec2(460.0, 450.0), pos, draw);
    }

    fn click_at(ctx: &Context, size: egui::Vec2, pos: Pos2, draw: &mut impl FnMut(&mut Ui)) {
        frame_at(ctx, size, vec![Event::PointerMoved(pos)], draw);
        for pressed in [true, false] {
            frame_at(
                ctx,
                size,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
                draw,
            );
        }
        frame_at(ctx, size, Vec::new(), draw);
        frame_at(ctx, size, Vec::new(), draw);
    }

    fn labels(shapes: &[egui::epaint::ClippedShape], label: &str) -> Vec<Pos2> {
        shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    let center = text.galley.rect.translate(text.pos.to_vec2()).center();
                    shape.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn portuguese_status_badges_fit_the_table_column() {
        let ctx = Context::default();
        let palette = Palette::dark();
        let statuses = [
            (ScheduleStatus::Pending, "Pendente"),
            (ScheduleStatus::Sending, "Enviando"),
            (ScheduleStatus::Sent, "Enviada"),
            (ScheduleStatus::Failed, "Falhou"),
            (ScheduleStatus::Cancelled, "Cancelada"),
            (ScheduleStatus::Unconfirmed, "Sem confirmação"),
        ];
        let shapes = frame(&ctx, Vec::new(), &mut |ui| {
            ui.set_width(STATUS_COLUMN_WIDTH);
            for (status, _) in statuses {
                status_badge(ui, &palette, Locale::PortugueseBrazil, status);
            }
            assert_eq!(ui.min_rect().width(), STATUS_COLUMN_WIDTH);
        });
        assert!(
            shapes
                .iter()
                .all(|shape| !matches!(&shape.shape, Shape::Text(text) if text.galley.elided))
        );
        for (_, label) in statuses {
            assert_eq!(labels(&shapes, label).len(), 1);
        }
    }

    #[test]
    fn the_history_pages_filtered_records_and_resets_when_the_page_size_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        );
        app.locale = Locale::English;
        let chat = "15550002222@s.whatsapp.net";
        app.chats
            .push(crate::model::Chat::new(chat.into(), "Ada".into()));
        app.scheduled_texts = (1..=53)
            .map(|id| ScheduledText {
                id,
                chat: chat.into(),
                text: format!("Message {id:02}"),
                at: 1_800_000_000 + id,
                status: if id % 10 == 0 {
                    ScheduleStatus::Sent
                } else {
                    ScheduleStatus::Pending
                },
                repeat: None,
            })
            .collect();
        let app = std::cell::RefCell::new(app);
        let ctx = Context::default();
        let size = vec2(820.0, 2800.0);
        let mut draw = |ui: &mut Ui| records(&mut app.borrow_mut(), ui);
        let render = |draw: &mut _| frame_at(&ctx, size, Vec::new(), draw);
        let choose = |text: &str, draw: &mut _| {
            let shapes = render(draw);
            click_at(&ctx, size, *labels(&shapes, text).last().unwrap(), draw);
        };

        let first_page = render(&mut draw);
        assert_eq!(labels(&first_page, "Records 1–25 of 53").len(), 1);
        assert_eq!(labels(&first_page, "Message 25").len(), 1);
        assert!(labels(&first_page, "Message 26").is_empty());
        choose("›", &mut draw);
        let second_page = render(&mut draw);
        assert_eq!(labels(&second_page, "Records 26–50 of 53").len(), 1);
        assert_eq!(labels(&second_page, "Message 26").len(), 1);
        assert!(labels(&second_page, "Message 25").is_empty());

        choose("All statuses", &mut draw);
        choose("Pending", &mut draw);
        assert_eq!(app.borrow().schedule_history_pagination.page, 0);
        assert_eq!(labels(&render(&mut draw), "Records 1–25 of 48").len(), 1);
        let pending = labels(&render(&mut draw), "Pending")[0];
        click_at(&ctx, size, pending, &mut draw);
        choose("All statuses", &mut draw);
        choose("»", &mut draw);
        assert_eq!(labels(&render(&mut draw), "Records 51–53 of 53").len(), 1);

        app.borrow_mut().scheduled_texts.truncate(48);
        assert_eq!(labels(&render(&mut draw), "Records 26–48 of 48").len(), 1);
        choose("25", &mut draw);
        choose("50", &mut draw);
        assert_eq!(app.borrow().schedule_history_pagination.page, 0);
        assert_eq!(app.borrow().schedule_history_pagination.rows_per_page, 50);
        assert_eq!(labels(&render(&mut draw), "Records 1–48 of 48").len(), 1);
    }

    #[test]
    fn history_filters_combine_dates_times_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        );
        app.locale = Locale::English;
        let utc = |value: &str| value.parse::<jiff::Timestamp>().unwrap().as_second();
        let _clock = util::fixed_clock::set(util::fixed_clock::Clock {
            now: utc("2026-11-04T12:00:00Z"),
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        });
        let chat = "15550002222@s.whatsapp.net";
        app.chats
            .push(crate::model::Chat::new(chat.into(), "Ada".into()));
        app.scheduled_texts = [
            ("Too early", "2026-11-04T09:14:59Z", ScheduleStatus::Pending),
            ("At start", "2026-11-04T09:15:00Z", ScheduleStatus::Pending),
            (
                "In final minute",
                "2026-11-05T09:15:59Z",
                ScheduleStatus::Sent,
            ),
            ("Too late", "2026-11-05T09:16:00Z", ScheduleStatus::Pending),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (text, at, status))| ScheduledText {
            id: index as i64,
            chat: chat.into(),
            text: text.into(),
            at: utc(at),
            status,
            repeat: None,
        })
        .collect();
        let app = std::cell::RefCell::new(app);
        let ctx = Context::default();
        let mut draw = |ui: &mut Ui| records(&mut app.borrow_mut(), ui);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        for message in ["Too early", "At start", "In final minute", "Too late"] {
            assert!(!labels(&shapes, message).is_empty());
        }

        click(&ctx, labels(&shapes, "Select period")[0], &mut draw);
        for day in [4_i8, 5] {
            let day = egui::Id::unique(("schedule-history-day", 2026_i16, 11_i8, day));
            click(
                &ctx,
                ctx.read_response(day).unwrap().rect.center(),
                &mut draw,
            );
        }
        for (shown, typed) in [("00", "09"), ("00", "15"), ("23", "09"), ("59", "15")] {
            let shapes = frame(&ctx, Vec::new(), &mut draw);
            let matches = labels(&shapes, shown);
            let input = if shown == "23" {
                matches.last().unwrap()
            } else {
                &matches[0]
            };
            click(&ctx, *input, &mut draw);
            frame(&ctx, vec![Event::Text(typed.into())], &mut draw);
            frame(
                &ctx,
                vec![Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                &mut draw,
            );
        }
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Apply")[0], &mut draw);
        assert_eq!(
            app.borrow().schedule_history_filters.period,
            Some((utc("2026-11-04T09:15:00Z"), utc("2026-11-05T09:15:00Z")))
        );
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        assert!(labels(&shapes, "Too early").is_empty());
        assert!(labels(&shapes, "Too late").is_empty());
        assert!(!labels(&shapes, "At start").is_empty());
        assert!(!labels(&shapes, "In final minute").is_empty());

        click(&ctx, labels(&shapes, "All statuses")[0], &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, *labels(&shapes, "Pending").last().unwrap(), &mut draw);
        assert_eq!(
            app.borrow().schedule_history_filters.status,
            Some(ScheduleStatus::Pending)
        );
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        assert!(!labels(&shapes, "At start").is_empty());
        assert!(labels(&shapes, "In final minute").is_empty());

        let period_label = "2026-11-04 09:15 – 2026-11-05 09:15";
        click(&ctx, labels(&shapes, period_label)[0], &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Clear")[0], &mut draw);
        assert!(app.borrow().schedule_history_filters.period.is_none());
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        assert!(!labels(&shapes, "Too early").is_empty());
        assert!(labels(&shapes, "In final minute").is_empty());
    }

    #[test]
    fn dates_align_with_the_middle_of_single_and_recurring_rows() {
        use crate::model::{Chat, ScheduledText};

        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        );
        app.locale = Locale::PortugueseBrazil;
        for (id, name, at, repeat) in [
            (
                1,
                "Ada Lovelace",
                1_800_000_000,
                Some(ScheduleRepeat {
                    every: NonZeroU32::MIN,
                    unit: RepeatUnit::Weeks,
                }),
            ),
            (2, "Grace Hopper", 1_800_086_400, None),
        ] {
            let chat = format!("1555000222{id}@s.whatsapp.net");
            app.chats.push(Chat::new(chat.clone(), name.into()));
            app.scheduled_texts.push(ScheduledText {
                id,
                chat,
                text: "Hello".into(),
                at,
                status: ScheduleStatus::Pending,
                repeat,
            });
        }
        let recurring_stamp = schedule_stamp(app.scheduled_texts[0].at, true);
        let single_stamp = schedule_stamp(app.scheduled_texts[1].at, true);
        let shapes = frame_at(
            &Context::default(),
            vec2(820.0, 450.0),
            Vec::new(),
            &mut |ui| {
                records(&mut app, ui);
            },
        );
        let center_y = |label: &str| labels(&shapes, label)[0].y;
        let recurring_center = (center_y(&recurring_stamp) + center_y("A cada 1 semana")) / 2.0;
        assert!((recurring_center - center_y("Ada Lovelace")).abs() <= 1.5);
        assert!((center_y(&single_stamp) - center_y("Grace Hopper")).abs() <= 1.0);
    }

    #[test]
    fn compact_records_keep_the_status_and_cancel_action_visible_at_zoom() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        );
        app.locale = Locale::PortugueseBrazil;
        let chat = "15550002222@s.whatsapp.net".to_owned();
        app.chats
            .push(crate::model::Chat::new(chat.clone(), "Ada Lovelace".into()));
        app.scheduled_texts.push(ScheduledText {
            id: 1,
            chat,
            text: "Olá!".into(),
            at: 1_800_000_000,
            status: ScheduleStatus::Pending,
            repeat: Some(ScheduleRepeat {
                every: NonZeroU32::MIN,
                unit: RepeatUnit::Weeks,
            }),
        });
        let ctx = Context::default();
        ctx.set_zoom_factor(1.5);
        // The page scrolls the history vertically. Leave enough height to
        // inspect the entire record while constraining its width at 150%.
        let shapes = frame_at(&ctx, vec2(400.0, 420.0), Vec::new(), &mut |ui| {
            ui.set_width(180.0);
            records(&mut app, ui);
            assert!(ui.min_rect().width() <= 181.0);
        });
        for label in [
            "Ada Lovelace",
            "Olá!",
            "A cada 1 semana",
            "Pendente",
            "Cancelar série",
        ] {
            assert_eq!(labels(&shapes, label).len(), 1, "{label}");
        }
    }

    #[test]
    fn the_form_fits_its_column_at_zoom_and_leaves_room_for_history() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        );
        app.locale = Locale::PortugueseBrazil;
        let ctx = Context::default();
        ctx.set_zoom_factor(1.5);
        frame_at(&ctx, vec2(400.0, 300.0), Vec::new(), &mut |ui| {
            ui.set_width(180.0);
            form(&mut app, ui, &Palette::light());
            assert!(ui.min_rect().width() <= 181.0, "{:?}", ui.min_rect());
        });
        frame_at(
            &Context::default(),
            vec2(820.0, 900.0),
            Vec::new(),
            &mut |ui| {
                form(&mut app, ui, &Palette::light());
                assert!(ui.min_rect().height() < 600.0, "{:?}", ui.min_rect());
            },
        );
    }

    #[test]
    fn required_schedule_fields_have_visible_and_accessible_markers() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        );
        app.locale = Locale::PortugueseBrazil;
        for palette in [Palette::light(), Palette::dark()] {
            let ctx = Context::default();
            ctx.enable_accesskit();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(820.0, 900.0))),
                    ..Default::default()
                },
                |ui| form(&mut app, ui, &palette),
            );
            output.textures_delta.clear();
            let required = [
                "Destinatários\u{a0}*",
                "Data\u{a0}*",
                "Horário\u{a0}*",
                "Mensagem\u{a0}*",
            ];
            let marked: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    let Shape::Text(text) = &shape.shape else {
                        return None;
                    };
                    text.galley
                        .text()
                        .ends_with('*')
                        .then_some(&text.galley.job)
                })
                .collect();
            assert_eq!(marked.len(), required.len());
            for label in required {
                let job = marked.iter().find(|job| job.text == label).unwrap();
                let marker = job.sections.last().unwrap();
                assert_eq!(
                    &job.text[marker.byte_range.start.0..marker.byte_range.end.0],
                    "\u{a0}*"
                );
                assert_eq!(
                    marker.format.color,
                    theme::readable_on(palette.surface, palette.danger, palette.text, 4.5)
                );
            }
            let tree = output.platform_output.accesskit_update.unwrap();
            assert_eq!(
                tree.nodes
                    .iter()
                    .filter(|(_, node)| node.is_required())
                    .count(),
                required.len()
            );
        }
    }

    #[test]
    fn formatting_buttons_apply_whatsapp_markup_to_the_selection() {
        use egui::text::{CCursor, CCursorRange};

        for (button, selection, expected) in [
            ("Negrito", 0..3, "*Olá*\nCafé\nFim"),
            ("Itálico", 0..3, "_Olá_\nCafé\nFim"),
            ("Tachado", 0..3, "~Olá~\nCafé\nFim"),
            ("Monoespaçado", 0..3, "```Olá```\nCafé\nFim"),
            ("Código inline", 0..3, "`Olá`\nCafé\nFim"),
            ("Código inline", 3..3, "Olá``\nCafé\nFim"),
            ("Marcadores", 1..9, "- Olá\n- Café\nFim"),
            ("Lista numerada", 1..9, "1. Olá\n2. Café\nFim"),
            ("Citação", 6..6, "Olá\n> Café\nFim"),
        ] {
            let ctx = Context::default();
            let draft = std::cell::RefCell::new("Olá\nCafé\nFim".to_owned());
            let id = egui::Id::unique("scheduled-message-test");
            let mut draw = |ui: &mut Ui| {
                let editor = message_editor(
                    ui,
                    &Palette::dark(),
                    Locale::PortugueseBrazil,
                    id,
                    &mut draft.borrow_mut(),
                    6,
                );
                assert!(editor.rect.height() >= 6.0 * ui.text_style_height(&TextStyle::Body));
            };
            let shapes = frame(&ctx, Vec::new(), &mut draw);
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(selection.start),
                CCursor::new(selection.end),
            )));
            state.store(&ctx, id);
            ctx.memory_mut(|memory| memory.request_focus(id));
            frame(&ctx, Vec::new(), &mut draw);
            let button_id = super::super::focus::named_button(&ctx, button).unwrap();
            let button_rect = ctx.read_response(button_id).unwrap().rect;
            assert!(button_rect.bottom() <= ctx.read_response(id).unwrap().rect.top());
            assert!(labels(&shapes, button).is_empty());
            click(&ctx, button_rect.center(), &mut draw);
            assert_eq!(*draft.borrow(), expected);
            assert!(ctx.memory(|memory| memory.has_focus(id)));
        }
    }

    #[test]
    fn the_repeat_switch_shows_and_hides_the_interval() {
        use egui::accesskit::{Role, Toggled};

        let ctx = Context::default();
        ctx.enable_accesskit();
        let repeat = std::cell::RefCell::new(None);
        let mut draw = |ui: &mut Ui| {
            recurrence(
                ui,
                &Palette::light(),
                Locale::PortugueseBrazil,
                &mut repeat.borrow_mut(),
            );
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(460.0, 450.0))),
                ..Default::default()
            },
            &mut draw,
        );
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.unwrap();
        let (switch_id, switch) = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Switch && node.label() == Some("Repetir mensagem")
            })
            .unwrap();
        assert_eq!(switch.toggled(), Some(Toggled::False));
        assert!(labels(&output.shapes, "A cada").is_empty());
        let bounds = switch.bounds().unwrap();
        let center = pos2(
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        let press = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, vec![press(egui::Key::Tab)], &mut draw);
        assert_eq!(
            ctx.memory(|memory| memory.focused().map(|id| id.accesskit_id())),
            Some(*switch_id)
        );
        let shapes = frame(&ctx, vec![press(egui::Key::Space)], &mut draw);
        assert_eq!(
            *repeat.borrow(),
            Some(ScheduleRepeat {
                every: NonZeroU32::MIN,
                unit: RepeatUnit::Days
            })
        );
        assert_eq!(labels(&shapes, "A cada").len(), 1);

        click(&ctx, center, &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        assert!(repeat.borrow().is_none());
        assert!(labels(&shapes, "A cada").is_empty());
    }

    #[test]
    fn the_recipient_modal_filters_and_confirms_selection() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::headless(
            crate::paths::AppDirs::under(dir.path()),
            crate::settings::Settings::default(),
        )
        .0;
        let first = "15550002222@s.whatsapp.net";
        let second = "120363000000001@g.us";
        app.locale = Locale::English;
        app.link = crate::backend::LinkStatus::Connected;
        app.page = Page::Scheduled;
        app.chats = vec![
            crate::model::Chat::new(first.into(), "Ada Lovelace".into()),
            crate::model::Chat::new(second.into(), "Rust Berlin".into()),
        ];
        let ctx = Context::default();
        app.attach(&ctx);
        let app = std::cell::RefCell::new(app);
        let mut draw = |ui: &mut Ui| app.borrow_mut().frame_ui(ui);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        let trigger = labels(&shapes, "Select recipients")[0];
        click(&ctx, trigger, &mut draw);
        let search = super::super::dialogs::schedule_recipient_search_id();
        assert!(ctx.memory(|memory| memory.has_focus(search)));
        let shapes = frame(&ctx, vec![Event::Text("Ada".into())], &mut draw);
        assert!(labels(&shapes, "Rust Berlin").is_empty());
        click(&ctx, labels(&shapes, "Ada Lovelace")[0], &mut draw);
        assert_eq!(
            app.borrow().dialog,
            Some(Dialog::ScheduleRecipients(vec![first.into()]))
        );
        assert!(app.borrow().schedule_draft.recipients.is_empty());

        frame(
            &ctx,
            vec![Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            &mut draw,
        );
        assert!(app.borrow().dialog.is_none());
        assert!(app.borrow().schedule_draft.recipients.is_empty());
        let trigger_id = ctx
            .data(|data| data.get_temp(super::super::dialogs::schedule_recipient_trigger_key()))
            .unwrap();
        assert!(ctx.memory(|memory| memory.has_focus(trigger_id)));

        click(&ctx, trigger, &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        assert!(app.borrow().schedule_draft.search.is_empty());
        click(&ctx, labels(&shapes, "Ada Lovelace")[0], &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        let row = labels(&shapes, "Rust Berlin")[0];
        let circle = |radius: f32| {
            shapes
                .iter()
                .find_map(|shape| {
                    let Shape::Circle(circle) = &shape.shape else {
                        return None;
                    };
                    ((circle.radius - radius).abs() < 0.1 && (circle.center.y - row.y).abs() < 2.0)
                        .then_some(circle.center)
                })
                .unwrap()
        };
        assert!(circle(19.0).x < row.x, "avatar is to the left");
        let checkbox = circle(8.25);
        assert!(checkbox.x > row.x, "checkbox is to the right");
        click(&ctx, checkbox, &mut draw);
        let shapes = frame(&ctx, Vec::new(), &mut draw);
        click(&ctx, labels(&shapes, "Confirm")[0], &mut draw);
        assert!(app.borrow().dialog.is_none());
        assert_eq!(app.borrow().schedule_draft.recipients, [first, second]);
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
            date_picker(
                ui,
                &Palette::dark(),
                Locale::English,
                &mut value,
                Some(util::today()),
            );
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
            time_picker(ui, &Palette::dark(), Locale::English, &mut value, true);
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
