use std::io::Read;
use std::time::Duration;

use crate::schedule_template::{self, ScheduleTemplate, TemplateError};

use super::{Command, Event, Worker};

const META_KEY: &str = "schedule_template";
const RESPONSE_LIMIT: u64 = 1024 * 1024;

fn endpoint(url: &str) -> Result<reqwest::Url, TemplateError> {
    let mut url = reqwest::Url::parse(url.trim()).map_err(|_| TemplateError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
        return Err(TemplateError::InvalidUrl);
    }
    url.set_fragment(None);
    Ok(url)
}

fn preview(agent: &ureq::Agent, config: &ScheduleTemplate) -> Result<String, TemplateError> {
    let url = endpoint(&config.url)?;
    let mut response = agent
        .get(url.as_str())
        .header("Accept", "application/json")
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(status) => TemplateError::Http(status),
            _ => TemplateError::RequestFailed,
        })?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(RESPONSE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| TemplateError::RequestFailed)?;
    if bytes.len() as u64 > RESPONSE_LIMIT {
        return Err(TemplateError::ResponseTooLarge);
    }
    let data = serde_json::from_slice(&bytes).map_err(|_| TemplateError::InvalidJson)?;
    schedule_template::render(&config.body, &data)
}

impl Worker {
    pub(super) fn load_schedule_template(&self) {
        let result = self
            .archive
            .meta(META_KEY)
            .map_err(|_| TemplateError::CouldNotLoad)
            .and_then(|config| match config {
                None => Ok(ScheduleTemplate::default()),
                Some(config) => {
                    serde_json::from_str(&config).map_err(|_| TemplateError::CouldNotLoad)
                }
            });
        self.emit(Event::ScheduleTemplateLoaded(result));
    }

    pub(super) fn save_schedule_template(&self, config: &ScheduleTemplate) {
        let saved = endpoint(&config.url).is_ok()
            && !config.body.trim().is_empty()
            && serde_json::to_string(config)
                .is_ok_and(|config| self.archive.set_meta(META_KEY, &config).is_ok());
        if !saved {
            self.emit(Event::ScheduleTemplateSaveFailed);
        }
    }

    pub(super) fn preview_schedule_template(&self, request: u64, config: ScheduleTemplate) {
        let generation = self.privacy_generation;
        let commands = self.commands.clone();
        let agent = crate::proxy::agent();
        tokio::task::spawn_blocking(move || {
            let result = preview(&agent, &config);
            let _ = commands.send(Command::ScheduleTemplateResponse {
                generation,
                request,
                result,
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn schedule_template_get_uses_the_configured_url_and_only_renders_the_json_locally() {
        let server = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let config = ScheduleTemplate {
            url: format!("http://{}/status?pedido=42", server.local_addr().unwrap()),
            body: "Olá, {{cliente.nome}}!".into(),
        };
        let handler = std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&connection);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), "GET /status?pedido=42 HTTP/1.1");
            let mut headers = String::new();
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                headers.push_str(&line);
            }
            assert!(
                headers
                    .to_ascii_lowercase()
                    .contains("accept: application/json")
            );
            assert!(!headers.to_ascii_lowercase().contains("content-length"));
            let json = r#"{"cliente":{"nome":"Ana"}}"#;
            write!(connection, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", json.len(), json).unwrap();
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        assert_eq!(preview(&agent, &config), Ok("Olá, Ana!".into()));
        handler.join().unwrap();
        assert_eq!(
            endpoint("file:///fixture.json"),
            Err(TemplateError::InvalidUrl)
        );
    }
}
