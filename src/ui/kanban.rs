use egui::{Frame, Margin, RichText, Sense, Stroke, Ui, vec2};

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::kanban::{self, Card, Change, ChecklistItem, Column, Editor, MessageLink, Target};
use crate::model::{AccountId, Action, Dialog, Page};
use crate::theme::{self, Icon, Palette};

use super::focus::{Stop, TabStop};
use super::{labels, schedule, widgets};

const COLUMN_MARGIN: i8 = 10;
const COLUMN_GAP: f32 = 12.0;
const COLUMN_BORDER: f32 = 1.0;
const SOURCE_AVATAR: f32 = 28.0;

pub(super) fn create_card_label(locale: Locale) -> std::borrow::Cow<'static, str> {
    translated(locale, "Create card", "Criar card")
}

fn translated(
    locale: Locale,
    english: &'static str,
    portuguese: &'static str,
) -> std::borrow::Cow<'static, str> {
    match locale {
        Locale::PortugueseBrazil | Locale::PortuguesePortugal => portuguese.into(),
        locale => gettext(locale, english),
    }
}

pub(crate) fn save_error(locale: Locale) -> std::borrow::Cow<'static, str> {
    translated(
        locale,
        "Could not save the Kanban change. Try again.",
        "Não foi possível salvar a alteração. Tente novamente.",
    )
}

fn column_title(locale: Locale, column: &Column) -> std::borrow::Cow<'_, str> {
    if let Some(title) = &column.title {
        return title.as_str().into();
    }
    match column.id {
        2 => translated(locale, "In progress", "Em andamento"),
        3 => translated(locale, "Done", "Concluído"),
        _ => translated(locale, "To do", "A fazer"),
    }
}

fn edit(target: Target, title: impl Into<String>) -> Action {
    Action::ShowDialog(Dialog::Kanban(Editor::new(target, title)))
}

#[derive(Clone, Copy)]
enum DragItem {
    Card(u64),
    Column(u64),
}

struct Drag {
    account: AccountId,
    item: DragItem,
    title: String,
}

impl Drag {
    fn start(response: &egui::Response, account: &AccountId, item: DragItem, title: &str) {
        if response.drag_started() {
            egui::DragAndDrop::set_payload(
                &response.ctx,
                Self {
                    account: account.clone(),
                    item,
                    title: title.to_owned(),
                },
            );
        }
    }
}

#[cfg(test)]
pub(crate) fn geometry_id(kind: &str, id: u64) -> egui::Id {
    egui::Id::unique(("kanban-geometry", kind, id))
}

#[derive(Clone, Default)]
struct Filters {
    text: String,
    label: Option<String>,
}

impl Filters {
    fn show(&mut self, ui: &mut Ui, locale: Locale, board: &kanban::Board, id: egui::Id) {
        use crate::util::search_key;
        let mut labels = std::collections::BTreeMap::new();
        for label in board
            .columns
            .iter()
            .flat_map(|column| &column.cards)
            .flat_map(|card| &card.details.labels)
        {
            labels
                .entry(search_key(&label.name))
                .or_insert(label.name.as_str());
        }
        if self
            .label
            .as_ref()
            .is_some_and(|label| !labels.contains_key(label))
        {
            self.label = None;
        }
        let search = translated(locale, "Search cards", "Buscar cartões");
        ui.add(
            egui::TextEdit::singleline(&mut self.text)
                .id(id.with("search"))
                .hint_text(search)
                .desired_width(ui.available_width().clamp(1.0, 220.0)),
        );
        let all = translated(locale, "All labels", "Todas as etiquetas");
        let selected = self
            .label
            .as_ref()
            .and_then(|label| labels.get(label).copied());
        let response = egui::ComboBox::from_id_salt(id.with("label"))
            .selected_text(selected.unwrap_or(&all))
            .width(150.0)
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.label, None, all.as_ref());
                for (key, name) in labels {
                    #[cfg(test)]
                    let option_id = id.with(("label-option", &key));
                    let _option = ui.selectable_value(&mut self.label, Some(key), name);
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(option_id, _option.rect));
                }
            })
            .response;
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(geometry_id("filter-label", 0), response.rect));
        response.on_hover_text(translated(
            locale,
            "Filter by label",
            "Filtrar por etiqueta",
        ));
    }
}

struct CardFilter<'a> {
    query: String,
    label: Option<&'a str>,
}

impl CardFilter<'_> {
    fn matches(&self, card: &Card) -> bool {
        use crate::util::search_key;
        let details = &card.details;
        self.label.is_none_or(|key| {
            details
                .labels
                .iter()
                .any(|label| search_key(&label.name) == key)
        }) && (self.query.is_empty()
            || search_key(&card.title).contains(&self.query)
            || search_key(&details.description).contains(&self.query)
            || details
                .labels
                .iter()
                .any(|label| search_key(&label.name).contains(&self.query))
            || details
                .checklist
                .iter()
                .any(|item| search_key(&item.text).contains(&self.query)))
    }
}

#[derive(Default)]
struct BoardOutput {
    actions: Vec<Action>,
    avatar_loads: Vec<String>,
}

pub(super) fn show(app: &mut App, ui: &mut Ui) {
    let locale = app.locale;
    let palette = app.palette;
    let mut output = BoardOutput::default();
    Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
        let room = super::caption_room(ui.ctx(), ui.available_rect_before_wrap(), 120.0);
        ui.add_space(room.top);
        ui.horizontal(|ui| {
            ui.add_space(room.left);
            if super::narrow(ui.ctx()) && theme::macos_chrome(ui.ctx()) {
                ui.add_space(theme::traffic_light_inset(ui.ctx()));
            }
            if theme::icon_button(
                ui,
                Icon::ArrowLeft,
                20.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "Back to chats"),
            )
            .tab_stop(Stop::Back)
            .clicked()
            {
                output.actions.push(Action::Open(Page::Chats));
            }
            ui.heading(gettext(locale, "Kanban"));
        });
        ui.add_space(12.0);
        match &app.kanban {
            Some(Ok(board)) => {
                let id = egui::Id::unique(("kanban-filters", &app.account().id));
                let mut filters = ui
                    .ctx()
                    .data(|data| data.get_temp::<Filters>(id))
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    filters.show(ui, locale, board, id);
                    if theme::soft_button(
                        ui,
                        &palette,
                        Some(Icon::Plus),
                        &translated(locale, "Add column", "Adicionar coluna"),
                        true,
                    )
                    .clicked()
                    {
                        output.actions.push(edit(Target::NewColumn, ""));
                    }
                });
                let filter = CardFilter {
                    query: crate::util::search_key(filters.text.trim()),
                    label: filters.label.as_deref(),
                };
                if (!filter.query.is_empty() || filter.label.is_some())
                    && !board
                        .columns
                        .iter()
                        .flat_map(|column| &column.cards)
                        .any(|card| filter.matches(card))
                {
                    ui.label(translated(
                        locale,
                        "No cards match the filters.",
                        "Nenhum cartão corresponde aos filtros.",
                    ));
                }
                ui.add_space(10.0);
                let viewport = ui.available_width();
                let padding = 2.0 * (f32::from(COLUMN_MARGIN) + COLUMN_BORDER);
                let width = ((viewport - 2.0 * COLUMN_GAP) / 3.0 - padding).clamp(216.0, 304.0);
                egui::ScrollArea::both()
                    .id_salt(("kanban-board", &app.account().id))
                    .show(ui, |ui| {
                        scroll_drag(ui, &app.account().id);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                            for (index, column) in board.columns.iter().enumerate() {
                                let next = board.columns.get(index + 1).map(|next| next.id);
                                ui.push_id(column.id, |ui| {
                                    ui.vertical(|ui| {
                                        lane(app, ui, column, next, width, &filter, &mut output)
                                    });
                                });
                            }
                        });
                    });
                paint_drag(ui, &palette, &app.account().id);
                ui.ctx().data_mut(|data| data.insert_temp(id, filters));
            }
            Some(Err(())) => {
                ui.label(translated(
                    locale,
                    "Could not open the Kanban board.",
                    "Não foi possível abrir o quadro Kanban.",
                ));
                if ui
                    .button(translated(locale, "Retry", "Tentar novamente"))
                    .clicked()
                {
                    output.actions.push(Action::LoadKanban);
                }
            }
            None => {
                ui.label(translated(locale, "Loading board…", "Carregando quadro…"));
            }
        }
    });
    for chat in output.avatar_loads {
        app.avatar(&chat);
    }
    app.actions.extend(output.actions);
}

fn lane(
    app: &App,
    ui: &mut Ui,
    column: &Column,
    next: Option<u64>,
    width: f32,
    filter: &CardFilter<'_>,
    output: &mut BoardOutput,
) {
    let BoardOutput {
        actions,
        avatar_loads,
    } = output;
    let palette = app.palette;
    let locale = app.locale;
    let account = &app.account().id;
    let title = column_title(locale, column);
    let response = Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(COLUMN_BORDER, palette.outline))
        .corner_radius(10)
        .inner_margin(Margin::same(COLUMN_MARGIN))
        .show(ui, |ui| {
            ui.set_width(width);
            let header = egui::Button::new(RichText::new(title.as_ref()).font(theme::bold(14.0)))
                .wrap()
                .sense(Sense::click_and_drag())
                .min_size(vec2(width, 32.0));
            let response = ui
                .add(header)
                .on_hover_cursor(egui::CursorIcon::Grab)
                .on_hover_text(translated(
                    locale,
                    "Drag to move or click to edit",
                    "Arraste para mover ou clique para editar",
                ));
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(geometry_id("column-header", column.id), response.rect);
            });
            Drag::start(&response, account, DragItem::Column(column.id), &title);
            if response.clicked() {
                let editor = Editor::for_column(column, &title);
                actions.push(Action::ShowDialog(Dialog::Kanban(editor)));
            }
            ui.add_space(4.0);
            for (index, card) in column.cards.iter().enumerate() {
                if !filter.matches(card) {
                    continue;
                }
                ui.push_id(card.id, |ui| {
                    let (response, source_rect) = card_face(ui, &palette, locale, card, width);
                    if let Some((source, rect)) = card.details.source.as_ref().zip(source_rect)
                        && ui.is_rect_visible(rect)
                    {
                        source_avatar(app, ui, card.id, source, rect, actions, avatar_loads);
                    }
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(geometry_id("card", card.id), response.rect);
                    });
                    Drag::start(&response, account, DragItem::Card(card.id), &card.title);
                    if response.clicked() {
                        let mut editor = Editor::new(
                            Target::Card {
                                id: card.id,
                                column: column.id,
                            },
                            &card.title,
                        );
                        editor.details.as_mut().clone_from(&card.details);
                        actions.push(Action::ShowDialog(Dialog::Kanban(editor)));
                    }
                    let Some(drag) = response.dnd_hover_payload::<Drag>() else {
                        return;
                    };
                    let DragItem::Card(id) = drag.item else {
                        return;
                    };
                    if drag.account != *account {
                        return;
                    }
                    let lower_half = ui
                        .ctx()
                        .pointer_interact_pos()
                        .is_some_and(|pointer| pointer.y > response.rect.center().y);
                    if id != card.id {
                        let y = if lower_half {
                            response.rect.bottom()
                        } else {
                            response.rect.top()
                        };
                        ui.painter().hline(
                            response.rect.x_range(),
                            y,
                            Stroke::new(2.0, palette.accent),
                        );
                    }
                    if response.dnd_release_payload::<Drag>().is_some() && id != card.id {
                        actions.push(Action::ChangeKanban(Change::Move {
                            id,
                            column: column.id,
                            before: if lower_half {
                                column.cards.get(index + 1).map(|next| next.id)
                            } else {
                                Some(card.id)
                            },
                        }));
                    }
                });
            }
            if theme::soft_button(
                ui,
                &palette,
                Some(Icon::Plus),
                &translated(locale, "Add card", "Adicionar cartão"),
                false,
            )
            .clicked()
            {
                actions.push(edit(Target::NewCard(Some(column.id)), ""));
            }
            ui.set_min_height(106.0);
        })
        .response;
    if let Some(color) = &column.color {
        let rect = response.rect;
        let inset = f32::from(COLUMN_MARGIN);
        let stripe = egui::Rect::from_min_max(
            egui::pos2(rect.left() + inset, rect.top()),
            egui::pos2(rect.right() - inset, rect.top() + 3.0),
        );
        ui.painter()
            .rect_filled(stripe, 1, labels::color_of(&palette, color));
    }
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(geometry_id("column", column.id), response.rect);
    });
    let Some(drag) =
        egui::DragAndDrop::payload::<Drag>(ui.ctx()).filter(|drag| drag.account == *account)
    else {
        return;
    };
    match drag.item {
        DragItem::Card(id) => {
            if response.contains_pointer() {
                ui.painter().rect_stroke(
                    response.rect,
                    10,
                    Stroke::new(1.0, palette.accent),
                    egui::StrokeKind::Inside,
                );
            }
            if response.dnd_release_payload::<Drag>().is_some() {
                actions.push(Action::ChangeKanban(Change::Move {
                    id,
                    column: column.id,
                    before: None,
                }));
            }
        }
        DragItem::Column(id) => {
            let rect = response.rect;
            let drop_rect = rect.expand2(vec2(COLUMN_GAP / 2.0, 0.0));
            let Some(pointer) = ui
                .ctx()
                .pointer_interact_pos()
                .filter(|pointer| ui.clip_rect().intersect(drop_rect).contains(*pointer))
            else {
                return;
            };
            let after = pointer.x > rect.center().x;
            let before = if after { next } else { Some(column.id) };
            if column.id != id && before != Some(id) {
                let edge = if after { rect.right() } else { rect.left() };
                ui.painter()
                    .vline(edge, rect.y_range(), Stroke::new(2.0, palette.accent));
            }
            if ui.input(|input| input.pointer.primary_released()) {
                egui::DragAndDrop::take_payload::<Drag>(ui.ctx());
                if column.id != id && before != Some(id) {
                    actions.push(Action::ChangeKanban(Change::MoveColumn { id, before }));
                }
            }
        }
    }
}

fn scroll_drag(ui: &Ui, account: &AccountId) {
    let ctx = ui.ctx();
    if !egui::DragAndDrop::payload::<Drag>(ctx).is_some_and(|drag| drag.account == *account) {
        return;
    }
    let rect = ui.clip_rect().intersect(ctx.content_rect());
    let Some(pointer) = ctx
        .pointer_interact_pos()
        .filter(|pointer| rect.contains(*pointer))
    else {
        return;
    };
    if !ui.input(|input| input.pointer.primary_down()) {
        return;
    }
    const EDGE: f32 = 32.0;
    let edge_speed = |from_start: f32, from_end: f32| {
        ((EDGE - from_start) / EDGE).clamp(0.0, 1.0) - ((EDGE - from_end) / EDGE).clamp(0.0, 1.0)
    };
    let speed = vec2(
        edge_speed(pointer.x - rect.left(), rect.right() - pointer.x),
        edge_speed(pointer.y - rect.top(), rect.bottom() - pointer.y),
    );
    if speed != egui::Vec2::ZERO {
        let distance = 500.0 * ui.input(|input| input.stable_dt.min(0.05));
        ui.scroll_with_delta_animation(speed * distance, egui::style::ScrollAnimation::none());
        ctx.request_repaint();
    }
}

fn paint_drag(ui: &Ui, palette: &Palette, account: &AccountId) {
    let ctx = ui.ctx();
    let Some(drag) =
        egui::DragAndDrop::payload::<Drag>(ctx).filter(|drag| drag.account == *account)
    else {
        return;
    };
    let Some(pointer) = ctx.pointer_interact_pos() else {
        return;
    };
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    let screen = ctx.content_rect();
    let width = 220.0_f32.min(screen.width());
    let size = vec2(width, 36.0);
    let position =
        (pointer + vec2(14.0, 16.0)).clamp(screen.min, (screen.max - size).max(screen.min));
    egui::Area::new(egui::Id::unique("kanban-drag-preview"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(position)
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.surface)
                .stroke(Stroke::new(1.0, palette.accent))
                .corner_radius(7)
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_max_width((width - 22.0).max(1.0));
                    ui.add(egui::Label::new(&drag.title).truncate().selectable(false));
                });
        });
}

fn card_face(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    card: &Card,
    width: f32,
) -> (egui::Response, Option<egui::Rect>) {
    let mut source_rect = None;
    let rect = Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(7)
        .inner_margin(Margin::same(9))
        .show(ui, |ui| {
            ui.set_width(width - 20.0);
            ui.set_min_height(24.0);
            ui.horizontal(|ui| {
                if card.details.source.is_some() {
                    source_rect = Some(ui.allocate_space(egui::Vec2::splat(SOURCE_AVATAR)).1);
                }
                ui.add(egui::Label::new(&card.title).wrap());
            });
            if !card.details.labels.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for label in &card.details.labels {
                        Frame::new()
                            .fill(palette.surface)
                            .corner_radius(4)
                            .inner_margin(Margin::symmetric(5, 2))
                            .show(ui, |ui| {
                                ui.set_max_width((width - 36.0).max(1.0));
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().interact_size.y = 16.0;
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let (dot, _) =
                                        ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                                    ui.painter().circle_filled(
                                        dot.center(),
                                        3.0,
                                        labels::color_of(palette, &label.color),
                                    );
                                    ui.add(
                                        egui::Label::new(RichText::new(&label.name).small())
                                            .truncate(),
                                    );
                                });
                            });
                    }
                });
            }
            if card.details.date.is_some() || !card.details.checklist.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if let Some(date) = card.details.date {
                        let mut stamp = schedule::date_label(locale, date);
                        if let Some(time) = card.details.time {
                            use std::fmt::Write;
                            let _ = write!(stamp, " {:02}:{:02}", time.hour(), time.minute());
                        }
                        metadata(ui, palette, Icon::Calendar, &stamp);
                    }
                    if !card.details.checklist.is_empty() {
                        let progress = format!(
                            "{}/{}",
                            card.details.completed(),
                            card.details.checklist.len()
                        );
                        metadata(ui, palette, Icon::ListChecks, &progress);
                    }
                });
            }
        })
        .response
        .rect;
    let response = ui
        .interact(rect, ui.scope_id().with("card"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &card.title));
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, rect, 7.0);
    (response, source_rect)
}

fn source_avatar(
    app: &App,
    ui: &Ui,
    _card_id: u64,
    source: &MessageLink,
    rect: egui::Rect,
    actions: &mut Vec<Action>,
    avatar_loads: &mut Vec<String>,
) {
    let id = ui.scope_id().with("source-message");
    let Some(chat) = app.chat(&source.chat).filter(|chat| !chat.locked) else {
        theme::paint_icon(ui, Icon::Link, rect, 17.0, app.palette.secondary);
        ui.interact(rect, id, Sense::hover())
            .on_hover_text(translated(
                app.locale,
                "Source conversation unavailable",
                "Conversa de origem indisponível",
            ));
        return;
    };
    let name = app.chat_title(chat);
    let label = translated(
        app.locale,
        "Open linked message in {chat}",
        "Abrir mensagem vinculada em {chat}",
    )
    .replace("{chat}", &name);
    if !app.avatars.contains_key(&chat.id) {
        avatar_loads.push(chat.id.clone());
    }
    let picture = app.avatars.get(&chat.id).and_then(|path| path.as_deref());
    widgets::paint_avatar(ui, &app.palette, rect, &name, &chat.id, picture);
    // Register after the card so the avatar owns its own clicks.
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(&label);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    theme::reveal_focus(&response);
    theme::focus_outline(ui, id, rect, SOURCE_AVATAR / 2.0);
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(geometry_id("source-avatar", _card_id), rect));
    if response.clicked() {
        actions.push(Action::OpenMessage {
            chat: chat.id.clone(),
            message: source.message.clone(),
        });
    }
}

fn metadata(ui: &mut Ui, palette: &Palette, icon: Icon, text: &str) {
    ui.horizontal(|ui| {
        ui.add(icon.image(palette.secondary, 14.0));
        ui.label(RichText::new(text).small().color(palette.secondary));
    });
}

fn editor_id() -> egui::Id {
    egui::Id::unique("kanban-title")
}

pub(crate) fn focus_editor(ctx: &egui::Context) {
    let id = editor_id();
    let description = id.with("description");
    for field in [id, description, id.with("checklist-input")] {
        egui::TextEdit::store_state(ctx, field, Default::default());
    }
    ctx.data_mut(|data| {
        data.remove_temp::<egui::text::CCursorRange>(description.with("format-selection"));
        data.insert_temp(id.with("focus"), true);
    });
}

pub(super) fn editor(app: &mut App, ui: &mut Ui, mut editor: Editor) {
    let locale = app.locale;
    let palette: Palette = app.palette;
    let title = match editor.target {
        Target::NewColumn => translated(locale, "Add column", "Adicionar coluna"),
        Target::Column(_) => translated(locale, "Edit column", "Editar coluna"),
        Target::NewCard(_) if editor.details.source.is_some() => create_card_label(locale),
        Target::NewCard(_) => translated(locale, "Add card", "Adicionar cartão"),
        Target::Card { .. } => translated(locale, "Edit card", "Editar cartão"),
    };
    ui.heading(title);
    let is_card = matches!(editor.target, Target::NewCard(_) | Target::Card { .. });
    let board = app.kanban.as_ref().and_then(|result| result.as_ref().ok());
    let mut destination = match editor.target {
        Target::NewCard(column) => column.or_else(|| Some(board?.columns.first()?.id)),
        Target::Card { column, .. } => Some(column),
        _ => None,
    };
    // The single-line field consumes Enter while giving up focus.
    let enter = ui.memory(|memory| memory.has_focus(editor_id()))
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let opening = ui
        .ctx()
        .data_mut(|data| data.remove_temp::<bool>(editor_id().with("focus")))
        == Some(true);
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("kanban-editor")
        .max_height((ui.ctx().content_rect().height() - 136.0).max(80.0))
        .auto_shrink([false, true]);
    if opening {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    let mut retry = false;
    scroll.show(ui, |ui| {
        if is_card
            && let Some(board) = board
            && !board.columns.is_empty()
        {
            if ui.available_width() >= 340.0 {
                ui.columns(2, |columns| {
                    title_field(&mut columns[0], locale, &mut editor.title, opening);
                    column_field(&mut columns[1], locale, &board.columns, &mut destination);
                });
            } else {
                title_field(ui, locale, &mut editor.title, opening);
                column_field(ui, locale, &board.columns, &mut destination);
            }
        } else {
            title_field(ui, locale, &mut editor.title, opening);
        }
        if is_card {
            if let Some(source) = &editor.details.source
                && let Some(chat) = app.chat(&source.chat).filter(|chat| !chat.locked)
            {
                let source = translated(
                    locale,
                    "Linked to a message in {chat}",
                    "Vinculado a uma mensagem em {chat}",
                )
                .replace("{chat}", &app.chat_title(chat));
                ui.label(RichText::new(source).small().color(palette.secondary));
            }
            match &app.kanban {
                None => {
                    ui.label(translated(locale, "Loading board…", "Carregando quadro…"));
                }
                Some(Err(())) => {
                    ui.label(translated(
                        locale,
                        "Could not open the Kanban board.",
                        "Não foi possível abrir o quadro Kanban.",
                    ));
                    retry = ui
                        .button(translated(locale, "Retry", "Tentar novamente"))
                        .clicked();
                }
                Some(Ok(board)) if board.columns.is_empty() => {
                    ui.label(translated(
                        locale,
                        "A To do column will be created when you save.",
                        "Uma coluna A fazer será criada ao salvar.",
                    ));
                }
                Some(Ok(_)) => {}
            }
            card_fields(app, ui, &mut editor);
        } else {
            ui.add_space(6.0);
            ui.strong(translated(locale, "Column colour", "Cor da coluna"));
            labels::color_swatches(ui, &palette, locale, &mut editor.column_color);
            let clear = ui.selectable_label(
                editor.column_color.is_empty(),
                translated(locale, "No colour", "Sem cor"),
            );
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(geometry_id("column-no-color", 0), clear.rect);
            });
            if clear.clicked() {
                editor.column_color.clear();
            }
        }
    });
    match &mut editor.target {
        Target::NewCard(column) => *column = destination,
        Target::Card { column, .. } => *column = destination.unwrap_or(*column),
        _ => {}
    }
    let valid = !editor.title.trim().is_empty()
        && (!is_card || (board.is_some() && editor.details.valid_label_colors()));
    if retry {
        app.actions.push(Action::LoadKanban);
    }
    let mut save = valid && enter;
    let mut cancel = false;
    ui.horizontal_wrapped(|ui| {
        cancel = ui
            .button(translated(locale, "Cancel", "Cancelar"))
            .clicked();
        ui.add_enabled_ui(valid, |ui| {
            save |= theme::soft_button(
                ui,
                &palette,
                None,
                &translated(locale, "Save", "Salvar"),
                true,
            )
            .clicked();
        });
        if let Target::Column(id) = editor.target
            && ui
                .button(
                    RichText::new(translated(locale, "Remove column", "Remover coluna"))
                        .color(palette.danger),
                )
                .clicked()
        {
            app.actions
                .push(Action::ShowDialog(Dialog::ConfirmRemoveKanbanColumn(id)));
        }
    });
    if save {
        add_checklist_item(&mut editor);
        app.actions.push(Action::ChangeKanban(Change::Edit(editor)));
    } else if !cancel {
        app.dialog = Some(Dialog::Kanban(editor));
    }
    if save || cancel {
        app.actions.push(Action::CloseDialog);
    }
}

pub(super) fn confirm_remove_column(app: &mut App, ui: &mut Ui, id: u64) {
    let Some(column) = app
        .kanban
        .as_ref()
        .and_then(|board| board.as_ref().ok())
        .and_then(|board| board.columns.iter().find(|column| column.id == id))
    else {
        app.actions.push(Action::CloseDialog);
        return;
    };
    let locale = app.locale;
    let question = translated(
        locale,
        "Remove “{column}” from the board?",
        "Remover “{column}” do quadro?",
    )
    .replace("{column}", &column_title(locale, column));
    let consequence = if column.cards.is_empty() {
        translated(locale, "This is permanent.", "Esta ação é permanente.")
    } else {
        translated(
            locale,
            "All cards in the column will also be permanently removed.",
            "Todos os cartões da coluna também serão removidos permanentemente.",
        )
    };
    super::dialogs::confirm_destructive(
        app,
        ui,
        &translated(locale, "Remove column", "Remover coluna"),
        &[&question, &consequence],
        &translated(locale, "Remove", "Remover"),
        [Action::ChangeKanban(Change::RemoveColumn(id))],
    );
}

fn title_field(ui: &mut Ui, locale: Locale, title: &mut String, opening: bool) {
    let label = ui.strong(translated(locale, "Title", "Título"));
    let field = ui
        .add(
            egui::TextEdit::singleline(title)
                .id(editor_id())
                .char_limit(kanban::TITLE_LIMIT)
                .desired_width(ui.available_width()),
        )
        .labelled_by(label.id);
    if opening {
        field.request_focus();
    }
}

fn column_field(ui: &mut Ui, locale: Locale, columns: &[Column], column: &mut Option<u64>) {
    let label = ui.strong(translated(locale, "Column", "Coluna"));
    let selected = columns
        .iter()
        .find(|item| Some(item.id) == *column)
        .map(|item| column_title(locale, item))
        .unwrap_or_default();
    egui::ComboBox::from_id_salt("kanban-card-column")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for item in columns {
                ui.selectable_value(column, Some(item.id), column_title(locale, item));
            }
        })
        .response
        .labelled_by(label.id);
}

fn card_fields(app: &App, ui: &mut Ui, editor: &mut Editor) {
    let locale = app.locale;
    let palette = &app.palette;
    let label = ui.strong(translated(locale, "Description", "Descrição"));
    let description_id = editor_id().with("description");
    schedule::message_editor(
        ui,
        palette,
        locale,
        description_id,
        &mut editor.details.description,
        4,
    )
    .labelled_by(label.id);
    if !editor.details.description.trim().is_empty() {
        egui::CollapsingHeader::new(translated(locale, "Preview", "Prévia"))
            .id_salt("kanban-description-preview")
            .show(ui, |ui| {
                description_preview(ui, palette, &editor.details.description)
            });
    }

    card_labels(ui, palette, locale, &mut editor.details.labels);

    let details = &mut editor.details;
    let date = |ui: &mut Ui, date: &mut _| schedule::date_picker(ui, palette, locale, date, None);
    let time = |ui: &mut Ui, time: &mut _, has_date: bool| {
        ui.add_enabled_ui(has_date, |ui| {
            schedule::time_picker(ui, palette, locale, time, false)
        });
    };
    if ui.available_width() >= 340.0 {
        ui.columns(2, |columns| {
            date(&mut columns[0], &mut details.date);
            time(&mut columns[1], &mut details.time, details.date.is_some());
        });
    } else {
        date(ui, &mut details.date);
        time(ui, &mut details.time, details.date.is_some());
    }
    if details.date.is_some()
        && ui
            .button(translated(
                locale,
                "Clear date and time",
                "Limpar data e horário",
            ))
            .clicked()
    {
        details.date = None;
        details.time = None;
    }
    checklist(ui, palette, locale, editor);
}

fn card_labels(ui: &mut Ui, palette: &Palette, locale: Locale, tags: &mut Vec<kanban::CardLabel>) {
    let add = ui
        .horizontal_wrapped(|ui| {
            ui.strong(translated(locale, "Labels", "Etiquetas"));
            ui.button(translated(locale, "Add label", "Adicionar etiqueta"))
        })
        .inner;
    let focus = editor_id().with("focus-new-label");
    let new_label = ui.ctx().data_mut(|data| data.remove_temp::<usize>(focus));
    let mut remove = None;
    for (index, tag) in tags.iter_mut().enumerate() {
        ui.push_id(("card-label", index), |ui| {
            let (field, trash) = egui::Sides::new().shrink_left().wrap().show(
                ui,
                |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut tag.name)
                            .id(editor_id().with(("label-name", index)))
                            .hint_text(translated(locale, "Label name", "Nome da etiqueta"))
                            .char_limit(crate::archive::NAME_LIMIT)
                            .desired_width(ui.available_width()),
                    )
                },
                |ui| {
                    theme::icon_button(
                        ui,
                        Icon::Trash,
                        14.0,
                        palette.secondary,
                        palette.text,
                        &translated(locale, "Remove label", "Remover etiqueta"),
                    )
                },
            );
            if new_label == Some(index) {
                field.request_focus();
                if field.rect != field.interact_rect {
                    field.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                }
            }
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(geometry_id("remove-label", index as u64), trash.id)
            });
            if trash.clicked() {
                remove = Some(index);
            }
            card_label_color(ui, palette, locale, tag, index);
        });
    }
    if let Some(index) = remove {
        tags.remove(index);
    }
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(geometry_id("add-label", 0), add.id));
    if add.clicked() {
        ui.ctx()
            .data_mut(|data| data.insert_temp(focus, tags.len()));
        tags.push(kanban::CardLabel::default());
        ui.ctx().request_repaint();
    }
}

fn card_label_color(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    tag: &mut kanban::CardLabel,
    index: usize,
) {
    labels::color_swatches(ui, palette, locale, &mut tag.color);
    ui.horizontal_wrapped(|ui| {
        let color = crate::archive::normalize_color(&tag.color)
            .map_or(palette.accent, |hex| labels::color_of(palette, &hex));
        let mut rgb = [color.r(), color.g(), color.b()];
        let caption = translated(locale, "Choose custom colour", "Escolher cor personalizada");
        #[cfg(test)]
        let popup = ui.auto_id_with("popup");
        let picker = ui
            .color_edit_button_srgb(&mut rgb)
            .on_hover_text(caption.as_ref());
        let [r, g, b] = rgb;
        picker.widget_info(|| {
            let mut info =
                egui::WidgetInfo::labeled(egui::Role::ColorWell, ui.is_enabled(), caption.as_ref());
            info.current_text_value = Some(format!("#{r:02x}{g:02x}{b:02x}"));
            info
        });
        theme::reveal_focus(&picker);
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                geometry_id("label-color-picker", index as u64),
                (picker.id, popup),
            );
        });
        if picker.changed() {
            tag.color = format!("#{r:02x}{g:02x}{b:02x}");
        }
        let label = ui.label(translated(locale, "Hex", "Hex"));
        ui.add(
            egui::TextEdit::singleline(&mut tag.color)
                .id(editor_id().with(("label-hex", index)))
                .hint_text("#RRGGBB")
                .desired_width(88.0),
        )
        .labelled_by(label.id);
    });
    if !tag.name.trim().is_empty() && crate::archive::normalize_color(&tag.color).is_none() {
        ui.colored_label(
            palette.danger,
            translated(
                locale,
                "Enter a colour like #3b82f6.",
                "Digite uma cor como #3b82f6.",
            ),
        );
    }
}

fn description_preview(ui: &mut Ui, palette: &Palette, description: &str) {
    use crate::markup;
    let style = markup::Style {
        size: 14.0,
        color: palette.text,
        secondary: palette.secondary,
        link: palette.link,
        mention: palette.accent,
    };
    let result = markup::layout(ui, description, &[], &style, ui.available_width());
    let (rect, _) = ui.allocate_exact_size(result.galley.size(), Sense::hover());
    markup::paint(ui, &result, rect.min, palette.text);
}

fn checklist(ui: &mut Ui, palette: &Palette, locale: Locale, editor: &mut Editor) {
    ui.strong(translated(locale, "Checklist", "Checklist"));
    let mut remove = None;
    for (index, item) in editor.details.checklist.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            let (_checkbox, button) = egui::Sides::new().shrink_left().wrap().show(
                ui,
                |ui| checklist_checkbox(ui, palette, item),
                |ui| {
                    theme::icon_button(
                        ui,
                        Icon::Trash,
                        14.0,
                        palette.secondary,
                        palette.text,
                        &translated(locale, "Remove checklist item", "Remover item do checklist"),
                    )
                },
            );
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(geometry_id("checklist-item", index as u64), _checkbox.id);
            });
            if button.clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        editor.details.checklist.remove(index);
    }
    let id = editor_id().with("checklist-input");
    let enter = ui.memory(|memory| memory.has_focus(id))
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let (field, button) = egui::Sides::new().shrink_left().wrap().show(
        ui,
        |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut editor.checklist_input)
                    .id(id)
                    .hint_text(translated(
                        locale,
                        "New checklist item",
                        "Novo item do checklist",
                    ))
                    .char_limit(kanban::TITLE_LIMIT),
            )
        },
        |ui| ui.button(translated(locale, "Add item", "Adicionar item")),
    );
    if (enter || button.clicked()) && add_checklist_item(editor) {
        field.request_focus();
    }
}

fn checklist_checkbox(ui: &mut Ui, palette: &Palette, item: &mut ChecklistItem) -> egui::Response {
    let mut label = RichText::new(&item.text).color(palette.text);
    if item.done {
        label = label.strikethrough().color(palette.secondary);
    }
    let response = ui
        .scope(|ui| {
            let style = ui.style_mut();
            style.spacing.interact_size.y = 32.0;
            style.spacing.icon_width = 20.0;
            style.spacing.icon_width_inner = 10.0;
            style.spacing.icon_spacing = 10.0;
            let widgets = &mut style.visuals.widgets;
            for (widget, outline) in [
                (&mut widgets.inactive, palette.secondary),
                (&mut widgets.hovered, palette.accent),
                (&mut widgets.active, palette.accent),
            ] {
                widget.corner_radius = egui::CornerRadius::same(5);
                widget.bg_fill = if item.done {
                    palette.accent
                } else {
                    palette.surface
                };
                widget.bg_stroke =
                    Stroke::new(1.0, if item.done { palette.accent } else { outline });
                widget.fg_stroke = Stroke::new(2.0, palette.on_accent);
            }
            ui.checkbox(&mut item.done, label)
        })
        .inner
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, response.rect.expand(2.0), 5.0);
    if response.changed() {
        ui.ctx().request_repaint();
    }
    response
}

fn add_checklist_item(editor: &mut Editor) -> bool {
    let text = editor.checklist_input.trim();
    if text.is_empty() {
        return false;
    }
    editor.details.checklist.push(ChecklistItem {
        text: text.to_owned(),
        done: false,
    });
    editor.checklist_input.clear();
    true
}
