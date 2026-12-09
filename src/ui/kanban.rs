use egui::{Frame, Margin, RichText, Ui};

use crate::app::App;
use crate::i18n::{Locale, gettext};
use crate::model::{Action, Page};
use crate::theme::{self, Icon};

use super::focus::{Stop, TabStop};

pub(super) fn show(app: &mut App, ui: &mut Ui) {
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
                app.palette.secondary,
                app.palette.text,
                &gettext(app.locale, "Back to chats"),
            )
            .tab_stop(Stop::Back)
            .clicked()
            {
                app.actions.push(Action::Open(Page::Chats));
            }
            ui.heading(gettext(app.locale, "Kanban"));
        });
        ui.add_space(12.0);
        let status = match app.locale {
            Locale::PortugueseBrazil | Locale::PortuguesePortugal => "Quadro em preparação.".into(),
            locale => gettext(locale, "Board in preparation."),
        };
        ui.label(RichText::new(status).color(app.palette.secondary));
    });
}
