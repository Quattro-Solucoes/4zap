use std::io::Read;

use super::{
    Command, Event, Worker, download_gif_bytes, file_outbound, prepare_document, prepare_gif,
    prepare_media, prepare_sticker,
};
use crate::archive::SchedulePayload;
use crate::model::{
    ChatId, ChatKind, Message, ScheduleAttachment, ScheduleRepeat, ScheduledContent, ScheduledFile,
};

const FILES_LIMIT: u64 = 100 * 1024 * 1024;

fn read_snapshot(path: &std::path::Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(std::io::Error::other("Invalid scheduled attachment"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::other(
            "Scheduled attachment size limit exceeded",
        ));
    }
    Ok(bytes)
}

fn snapshot_files(
    files: Vec<ScheduledFile>,
    text: String,
) -> std::io::Result<Vec<SchedulePayload>> {
    let mut remaining = FILES_LIMIT;
    let mut caption = (!text.trim().is_empty()).then_some(text);
    files
        .into_iter()
        .map(|file| {
            let bytes = read_snapshot(&file.path, remaining)?;
            remaining -= bytes.len() as u64;
            let mime = mime_guess2::from_path(&file.path)
                .first_or_octet_stream()
                .to_string();
            let name = file
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into());
            let caption = caption.take();
            let summary = caption
                .as_ref()
                .map_or_else(|| name.clone(), |caption| format!("{name} — {caption}"));
            // WhatsApp audio messages have no caption field.
            let document =
                file.document || (caption.is_some() && super::whatsapp_audio_mime(&mime).is_some());
            let content = ScheduledContent::File {
                name,
                mime,
                document,
                caption,
            };
            Ok(SchedulePayload {
                summary,
                content,
                bytes: Some(bytes),
            })
        })
        .collect()
}

fn snapshot_attachments(
    attachment: ScheduleAttachment,
    text: String,
) -> Option<Vec<SchedulePayload>> {
    let (summary, content, bytes) = match attachment {
        ScheduleAttachment::Files(files) if !files.is_empty() => {
            return snapshot_files(files, text).ok();
        }
        ScheduleAttachment::Sticker(path) => (
            "Sticker",
            ScheduledContent::Sticker,
            read_snapshot(&path, FILES_LIMIT).ok()?,
        ),
        ScheduleAttachment::Gif(gif) => (
            "GIF",
            ScheduledContent::Gif {
                width: gif.width,
                height: gif.height,
            },
            download_gif_bytes(&gif.mp4).ok()?,
        ),
        _ => return None,
    };
    Some(vec![SchedulePayload {
        summary: summary.into(),
        content,
        bytes: Some(bytes),
    }])
}

impl Worker {
    pub(super) fn emit_scheduled_texts(&self) {
        match self.archive.scheduled_texts() {
            Ok(rows) => self.emit(Event::ScheduledTexts(rows)),
            Err(_) => log::warn!("could not read scheduled messages"),
        }
    }

    fn scheduled_destination(&self, chat: &str) -> bool {
        let kind = ChatKind::from_id(chat);
        matches!(kind, ChatKind::Direct | ChatKind::Group)
            && (kind != ChatKind::Group || self.archive.chat(chat).is_ok_and(|row| row.is_some()))
            && Self::jid_of(chat).is_some()
            && self.forward_writable(chat)
    }

    pub(super) fn pick_scheduled_files(&self, documents: bool) {
        let commands = self.commands.clone();
        let generation = self.privacy_generation;
        tokio::task::spawn_blocking(move || {
            let files = rfd::FileDialog::new()
                .pick_files()
                .unwrap_or_default()
                .into_iter()
                .map(|path| ScheduledFile {
                    path,
                    document: documents,
                })
                .collect();
            let _ = commands.send(Command::ScheduledFilesSelected { generation, files });
        });
    }

    fn schedule_recipients(&self, recipients: Vec<ChatId>, at: i64) -> Option<Vec<ChatId>> {
        let mut recipients: Vec<_> = recipients
            .iter()
            .map(|chat| self.canonical_str(chat))
            .collect();
        recipients.sort_unstable();
        recipients.dedup();
        (!recipients.is_empty()
            && at > crate::util::now()
            && recipients
                .iter()
                .all(|chat| self.scheduled_destination(chat)))
        .then_some(recipients)
    }

    pub(super) fn save_schedule(
        &self,
        recipients: Vec<ChatId>,
        text: String,
        attachment: Option<ScheduleAttachment>,
        at: i64,
        repeat: Option<ScheduleRepeat>,
    ) {
        if jiff::Timestamp::from_second(at).is_err()
            || repeat
                .is_some_and(|repeat| crate::util::next_schedule_repeat(repeat, at, at).is_none())
        {
            self.emit(Event::ScheduleSaved(false));
            return;
        }
        let Some(recipients) = self.schedule_recipients(recipients, at) else {
            self.emit(Event::ScheduleSaved(false));
            return;
        };

        let result = match attachment {
            None if !text.trim().is_empty() => {
                self.archive.schedule_texts(&recipients, &text, at, repeat)
            }
            Some(
                attachment @ (ScheduleAttachment::Files(_)
                | ScheduleAttachment::Sticker(_)
                | ScheduleAttachment::Gif(_)),
            ) => {
                let commands = self.commands.clone();
                let generation = self.privacy_generation;
                tokio::task::spawn_blocking(move || {
                    let payloads = snapshot_attachments(attachment, text);
                    let _ = commands.send(Command::ScheduledFilesRead {
                        generation,
                        recipients,
                        at,
                        repeat,
                        payloads,
                    });
                });
                return;
            }
            Some(ScheduleAttachment::Location(spot)) if spot.is_on_earth() => {
                let content = ScheduledContent::Location {
                    latitude: spot.latitude,
                    longitude: spot.longitude,
                };
                let payload = SchedulePayload {
                    summary: spot.text(),
                    content,
                    bytes: None,
                };
                self.archive
                    .schedule_payloads(&recipients, vec![payload], at, repeat)
            }
            Some(ScheduleAttachment::Poll(draft))
                if recipients
                    .iter()
                    .all(|chat| self.poll_destination_error(chat).is_none()) =>
            {
                let Ok(draft) = draft.validated() else {
                    self.emit(Event::ScheduleSaved(false));
                    return;
                };
                let payload = SchedulePayload {
                    summary: draft.question.clone(),
                    content: ScheduledContent::Poll(draft),
                    bytes: None,
                };
                self.archive
                    .schedule_payloads(&recipients, vec![payload], at, repeat)
            }
            _ => {
                self.emit(Event::ScheduleSaved(false));
                return;
            }
        };
        self.report_schedule_saved(result.is_ok());
    }

    pub(super) fn save_scheduled_files(
        &self,
        recipients: Vec<ChatId>,
        payloads: Option<Vec<SchedulePayload>>,
        at: i64,
        repeat: Option<ScheduleRepeat>,
    ) {
        let Some(payloads) = payloads else {
            self.emit(Event::ScheduleFilesUnreadable);
            return;
        };
        let saved = self
            .schedule_recipients(recipients, at)
            .is_some_and(|recipients| {
                self.archive
                    .schedule_payloads(&recipients, payloads, at, repeat)
                    .is_ok()
            });
        self.report_schedule_saved(saved);
    }

    fn report_schedule_saved(&self, saved: bool) {
        self.emit(Event::ScheduleSaved(saved));
        if saved {
            self.emit_scheduled_texts();
        }
    }

    pub(super) fn cancel_schedule(&self, id: i64) {
        match self.archive.cancel_scheduled_text(id) {
            Ok(_) => self.emit_scheduled_texts(),
            Err(_) => log::warn!("could not cancel scheduled message"),
        }
    }

    pub(super) fn claim_schedule(&self, id: i64, message: &str) -> bool {
        match self.archive.claim_scheduled_text(id, message) {
            Ok(true) => {
                self.emit_scheduled_texts();
                true
            }
            Ok(false) => false,
            Err(_) => {
                log::warn!("could not claim scheduled message");
                false
            }
        }
    }

    pub(super) fn finish_schedule(&self, message: &str, sent: bool) -> bool {
        let finished = self
            .archive
            .finish_scheduled_text(message, sent, crate::util::now())
            .unwrap_or(false);
        if finished {
            self.emit_scheduled_texts();
        }
        finished
    }

    pub(super) fn fail_pending_schedule(&self, id: i64) {
        if self.archive.fail_scheduled_text(id).unwrap_or(false) {
            self.emit_scheduled_texts();
        }
    }

    pub(super) fn pump_scheduled_texts(&mut self) {
        if !self.privacy_ready || self.blocklist.loading || self.blocklist.pending {
            return;
        }
        let Some(client) = self.connected_client() else {
            return;
        };
        let Ok(Some(entry)) = self.archive.due_text(crate::util::now()) else {
            return;
        };
        let chat = self.canonical_str(&entry.chat);
        if !self.scheduled_destination(&chat) {
            self.fail_pending_schedule(entry.id);
            return;
        }
        let payload = match self.archive.scheduled_payload(entry.id) {
            Ok(Some(payload)) => payload,
            Ok(None) => {
                self.send_text(chat, entry.text, None, Vec::new(), None, Some(entry.id));
                return;
            }
            Err(_) => {
                self.fail_pending_schedule(entry.id);
                return;
            }
        };
        match payload.content {
            ScheduledContent::Location {
                latitude,
                longitude,
            } => {
                self.send_location(chat, latitude, longitude, None, Some(entry.id));
            }
            ScheduledContent::Poll(draft) => self.create_poll(chat, draft, Some(entry.id)),
            content @ (ScheduledContent::File { .. }
            | ScheduledContent::Sticker
            | ScheduledContent::Gif { .. }) => {
                let Some(bytes) = payload.bytes else {
                    self.fail_pending_schedule(entry.id);
                    return;
                };
                let id = client.generate_message_id().into_string();
                if !self.claim_schedule(entry.id, &id) {
                    return;
                }
                let commands = self.commands.clone();
                let generation = self.privacy_generation;
                let dir = self.dirs.media_cache_dir();
                let me = self.me();
                tokio::spawn(async move {
                    let result = async {
                        let (prepared, caption) = match content {
                            ScheduledContent::File {
                                name,
                                mime,
                                document,
                                caption,
                            } => {
                                let prepared = if document {
                                    prepare_document(&client, bytes, &mime, Some(&name), None)
                                        .await?
                                } else {
                                    prepare_media(&client, bytes, &mime, Some(&name), false, None)
                                        .await?
                                };
                                (prepared, caption)
                            }
                            ScheduledContent::Sticker => {
                                (prepare_sticker(&client, bytes).await?, None)
                            }
                            ScheduledContent::Gif { width, height } => {
                                (prepare_gif(&client, bytes, width, height).await?, None)
                            }
                            ScheduledContent::Location { .. } | ScheduledContent::Poll(_) => {
                                unreachable!("handled before media dispatch")
                            }
                        };
                        file_outbound(id.clone(), &chat, &me, &dir, prepared, caption, Vec::new())
                            .await
                    }
                    .await
                    .ok()
                    .map(|(row, raw)| (Box::new(row), raw));
                    let _ = commands.send(Command::ScheduledFilePrepared {
                        generation,
                        id,
                        result,
                    });
                });
            }
        }
    }

    pub(super) fn scheduled_file_prepared(
        &mut self,
        generation: u64,
        id: String,
        result: Option<(Box<Message>, Vec<u8>)>,
    ) {
        let current = generation == self.privacy_generation;
        let ready = self.privacy_ready
            && !self.blocklist.loading
            && !self.blocklist.pending
            && self.connected_client().is_some();
        if let Some((mut row, raw)) = result {
            if current && ready && self.scheduled_destination(&self.canonical_str(&row.chat)) {
                let chat = self.canonical_str(&row.chat);
                row.chat.clone_from(&chat);
                self.outbound(chat, *row, raw, None);
                return;
            }
            if let Some(path) = row.content.media().and_then(|media| media.path.clone()) {
                self.drop_cached_media(&[path]);
            }
        }
        if !current {
            return;
        }
        let updated = if ready {
            self.archive.fail_claimed_schedule(&id)
        } else {
            // Preparation may upload media, but the chat has not been contacted.
            self.archive.release_scheduled_upload(&id)
        };
        if updated.unwrap_or(false) {
            self.emit_scheduled_texts();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scheduled_sticker_snapshots_the_webp_without_the_text_draft() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.webp");
        std::fs::write(&path, b"fixture webp bytes").unwrap();
        let snapshots =
            snapshot_attachments(ScheduleAttachment::Sticker(path.clone()), "Draft".into())
                .unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(snapshots[0].content, ScheduledContent::Sticker);
        assert_eq!(
            snapshots[0].bytes.as_deref(),
            Some(b"fixture webp bytes".as_slice())
        );
        assert_eq!(snapshots[0].summary, "Sticker");
    }

    #[test]
    fn schedule_takes_a_snapshot_and_keeps_the_caption_on_the_first_file() {
        let root = tempfile::tempdir().unwrap();
        let audio = root.path().join("fixture.mp3");
        let pdf = root.path().join("fixture.pdf");
        std::fs::write(&audio, b"original").unwrap();
        std::fs::write(&pdf, b"document").unwrap();
        let files = vec![
            ScheduledFile {
                path: audio.clone(),
                document: false,
            },
            ScheduledFile {
                path: pdf.clone(),
                document: true,
            },
        ];
        let snapshots = snapshot_files(files.clone(), "Caption".into()).unwrap();
        std::fs::write(&audio, b"changed").unwrap();
        std::fs::remove_file(pdf).unwrap();
        assert_eq!(snapshots[0].bytes.as_deref(), Some(b"original".as_slice()));
        assert!(
            matches!(&snapshots[0].content, ScheduledContent::File { caption: Some(caption), document: true, .. } if caption == "Caption")
        );
        assert!(matches!(
            &snapshots[1].content,
            ScheduledContent::File {
                caption: None,
                document: true,
                ..
            }
        ));
        assert!(snapshot_files(files, String::new()).is_err());
    }
}
