use egui::{Frame, Margin, TextEdit, Ui};

use crate::app::App;
use crate::i18n::Locale;
use crate::model::Action;
use crate::schedule_template::TemplateError;
use crate::theme::{self, Icon};

use super::text;

pub(in crate::ui) fn dialog(app: &mut App, ui: &mut Ui) {
    let locale = app.locale;
    let palette = app.palette;
    let offline = app.backend.is_offline();
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::Code, 20.0, palette.accent);
        theme::text(
            ui,
            text(locale, "API template", "Template da API"),
            theme::bold(18.0),
            palette.text,
        );
    });
    let mut actions = Vec::new();
    let draft = &mut app.schedule_template;
    egui::ScrollArea::vertical()
        .id_salt("schedule-template-content")
        .max_height((ui.ctx().content_rect().height() - 150.0).max(1.0))
        .show(ui, |ui| {
            ui.add_enabled_ui(draft.loaded, |ui| {
                let url_label = ui.label(text(locale, "GET request URL", "URL da requisição GET"));
                let url = ui
                    .add(
                        TextEdit::singleline(&mut draft.config.url)
                            .id_salt("schedule-template-url")
                            .hint_text("https://api.exemplo.com/pedido/42")
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(url_label.id);
                let template_label =
                    ui.label(text(locale, "Message template", "Template da mensagem"));
                let body = ui
                    .add(
                        TextEdit::multiline(&mut draft.config.body)
                            .id_salt("schedule-template-body")
                            .hint_text(text(
                                locale,
                                "Hello, {{customer.name}}! Order {{order}} is ready.",
                                "Olá, {{cliente.nome}}! Seu pedido {{pedido}} está pronto.",
                            ))
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(template_label.id);
                if url.changed() || body.changed() {
                    draft.invalidate();
                }
                ui.label(text(
                    locale,
                    "Use {{name}} or {{customer.name}} for fields in the JSON response.",
                    "Use {{nome}} ou {{cliente.nome}} para inserir campos do JSON retornado.",
                ));
                let can_preview = !offline
                    && draft.pending.is_none()
                    && !draft.config.url.trim().is_empty()
                    && !draft.config.body.trim().is_empty();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled_ui(can_preview, |ui| {
                            theme::soft_button(
                                ui,
                                &palette,
                                None,
                                &text(locale, "Fetch preview", "Consultar API"),
                                false,
                            )
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(Action::PreviewScheduleTemplate);
                    }
                    if draft.pending.is_some() {
                        ui.spinner();
                        ui.label(text(locale, "Fetching API data…", "Consultando API…"));
                    }
                });
            });
            if !draft.loaded {
                ui.spinner();
            }
            match &draft.result {
                Some(Ok(message)) => {
                    let label = ui.label(text(locale, "Message preview", "Prévia da mensagem"));
                    Frame::new()
                        .fill(palette.bubble_out)
                        .corner_radius(8)
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::multiline(&mut message.as_str())
                                    .frame(Frame::NONE)
                                    .desired_rows(1)
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(label.id);
                        });
                }
                Some(Err(error)) => {
                    ui.colored_label(ui.visuals().error_fg_color, localized_error(locale, error));
                }
                None => {}
            }
        });
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if theme::soft_button(ui, &palette, None, &text(locale, "Close", "Fechar"), false).clicked()
        {
            actions.push(Action::CloseDialog);
        }
        let can_apply = draft.result.as_ref().is_some_and(Result::is_ok);
        if ui
            .add_enabled_ui(can_apply, |ui| {
                theme::pill_button(
                    ui,
                    &palette,
                    &text(locale, "Use message", "Usar mensagem"),
                    can_apply,
                )
            })
            .inner
            .clicked()
        {
            actions.push(Action::UseScheduleTemplate);
        }
    });
    app.actions.extend(actions);
}

fn localized_error(locale: Locale, error: &TemplateError) -> String {
    let label = |english, portuguese| text(locale, english, portuguese);
    match error {
        TemplateError::InvalidUrl => label(
            "Enter a valid HTTP or HTTPS URL.",
            "Informe uma URL HTTP ou HTTPS válida.",
        )
        .into_owned(),
        TemplateError::InvalidTemplate => label(
            "Check the placeholders in the template.",
            "Confira as variáveis do template.",
        )
        .into_owned(),
        TemplateError::RequestFailed => label(
            "Could not reach the API. Check the URL and connection.",
            "Não foi possível consultar a API. Confira a URL e a conexão.",
        )
        .into_owned(),
        TemplateError::Http(code) => label(
            "The API returned HTTP {code}.",
            "A API respondeu com HTTP {code}.",
        )
        .replace("{code}", &code.to_string()),
        TemplateError::ResponseTooLarge => label(
            "The JSON response exceeds 1 MiB.",
            "A resposta JSON ultrapassa 1 MiB.",
        )
        .into_owned(),
        TemplateError::InvalidJson => label(
            "The API did not return valid JSON.",
            "A API não retornou um JSON válido.",
        )
        .into_owned(),
        TemplateError::MissingField(path) => label(
            "The JSON does not contain the field {field}.",
            "O JSON não contém o campo {field}.",
        )
        .replace("{field}", path),
        TemplateError::NonScalarField(path) => label(
            "The field {field} must contain text, a number, or a boolean.",
            "O campo {field} deve conter texto, número ou valor booleano.",
        )
        .replace("{field}", path),
        TemplateError::MessageTooLarge => label(
            "The preview exceeds the message size limit.",
            "A prévia ultrapassa o limite de tamanho da mensagem.",
        )
        .into_owned(),
        TemplateError::EmptyMessage => label(
            "The template produced an empty message.",
            "O template gerou uma mensagem vazia.",
        )
        .into_owned(),
        TemplateError::CouldNotLoad => label(
            "Could not load the saved API template.",
            "Não foi possível carregar o template salvo da API.",
        )
        .into_owned(),
    }
}
