//! Text templates filled from a JSON response before scheduling a message.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct ScheduleTemplate {
    pub url: String,
    pub body: String,
}

impl std::fmt::Debug for ScheduleTemplate {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("ScheduleTemplate").finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateError {
    InvalidUrl,
    InvalidTemplate,
    RequestFailed,
    Http(u16),
    ResponseTooLarge,
    InvalidJson,
    MissingField(String),
    NonScalarField(String),
    MessageTooLarge,
    EmptyMessage,
    CouldNotLoad,
}

#[derive(Default)]
pub struct TemplateDraft {
    pub config: ScheduleTemplate,
    pub loaded: bool,
    pub pending: Option<u64>,
    pub result: Option<Result<String, TemplateError>>,
    serial: u64,
}

impl TemplateDraft {
    pub(crate) fn invalidate(&mut self) {
        self.pending = None;
        self.result = None;
    }

    pub(crate) fn start_request(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.pending = Some(self.serial);
        self.result = None;
        self.serial
    }
}

const MESSAGE_LIMIT: usize = 64 * 1024;

fn append(output: &mut String, part: &str) -> Result<(), TemplateError> {
    if part.len() > MESSAGE_LIMIT - output.len() {
        return Err(TemplateError::MessageTooLarge);
    }
    output.push_str(part);
    Ok(())
}

pub(crate) fn render(mut template: &str, data: &Value) -> Result<String, TemplateError> {
    let mut output = String::new();
    while let Some((literal, variable)) = template.split_once("{{") {
        if literal.contains("}}") {
            return Err(TemplateError::InvalidTemplate);
        }
        append(&mut output, literal)?;
        let (path, rest) = variable
            .split_once("}}")
            .ok_or(TemplateError::InvalidTemplate)?;
        let path = path.trim();
        if !path.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
        }) {
            return Err(TemplateError::InvalidTemplate);
        }
        let value = path
            .split('.')
            .try_fold(data, |value, segment| match value {
                Value::Object(fields) => fields.get(segment),
                Value::Array(items) => segment
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| items.get(index)),
                _ => None,
            })
            .ok_or_else(|| TemplateError::MissingField(path.to_owned()))?;
        match value {
            Value::String(text) => append(&mut output, text)?,
            Value::Bool(value) => append(&mut output, if *value { "true" } else { "false" })?,
            Value::Number(value) => append(&mut output, &value.to_string())?,
            _ => return Err(TemplateError::NonScalarField(path.to_owned())),
        }
        template = rest;
    }
    if template.contains("}}") {
        return Err(TemplateError::InvalidTemplate);
    }
    append(&mut output, template)?;
    if output.trim().is_empty() {
        return Err(TemplateError::EmptyMessage);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn template_resolves_named_and_numbered_fields_including_nested_values() {
        let data =
            json!({"cliente": {"nome": "João {{outro}}"}, "1": 42, "itens": [{"pronto": true}]});
        assert_eq!(
            render(
                "Olá, {{ cliente.nome }}!\nPedido {{1}} — {{itens.0.pronto}}",
                &data
            )
            .unwrap(),
            "Olá, João {{outro}}!\nPedido 42 — true"
        );
    }

    #[test]
    fn template_reports_invalid_missing_and_non_scalar_variables() {
        let data = json!({"cliente": {"nome": null}});
        assert_eq!(
            render("{{cliente..nome}}", &data),
            Err(TemplateError::InvalidTemplate)
        );
        assert_eq!(
            render("{{cliente.nome", &data),
            Err(TemplateError::InvalidTemplate)
        );
        assert_eq!(
            render("{{cliente.email}}", &data),
            Err(TemplateError::MissingField("cliente.email".into()))
        );
        assert_eq!(
            render("{{cliente.nome}}", &data),
            Err(TemplateError::NonScalarField("cliente.nome".into()))
        );
        assert_eq!(
            render("{{cliente}}", &data),
            Err(TemplateError::NonScalarField("cliente".into()))
        );
        assert_eq!(render("  ", &data), Err(TemplateError::EmptyMessage));
        assert_eq!(
            render(
                "{{nome}}{{nome}}",
                &json!({"nome": "x".repeat(MESSAGE_LIMIT)})
            ),
            Err(TemplateError::MessageTooLarge)
        );
    }
}
