use rusqlite::{OptionalExtension, Result, Row, params};

use crate::model::{RepeatUnit, ScheduleRepeat, ScheduleStatus, ScheduledContent, ScheduledText};

use super::{Archive, Batch};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS scheduled_texts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat TEXT NOT NULL,
    body TEXT NOT NULL,
    due_at INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    message_id TEXT UNIQUE
);
CREATE INDEX IF NOT EXISTS scheduled_texts_by_due ON scheduled_texts(status, due_at, id);
CREATE TABLE IF NOT EXISTS scheduled_repeats (
    occurrence INTEGER PRIMARY KEY REFERENCES scheduled_texts(id) ON DELETE CASCADE,
    anchor INTEGER NOT NULL,
    every INTEGER NOT NULL CHECK (every > 0),
    unit TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS scheduled_payloads (
    id INTEGER PRIMARY KEY,
    content TEXT NOT NULL,
    bytes BLOB
);
CREATE TABLE IF NOT EXISTS scheduled_payload_links (
    occurrence INTEGER PRIMARY KEY REFERENCES scheduled_texts(id) ON DELETE CASCADE,
    payload INTEGER NOT NULL REFERENCES scheduled_payloads(id)
);
CREATE INDEX IF NOT EXISTS scheduled_payload_links_by_payload ON scheduled_payload_links(payload);
";

pub struct SchedulePayload {
    pub(crate) summary: String,
    pub(crate) content: ScheduledContent,
    pub(crate) bytes: Option<Vec<u8>>,
}

impl std::fmt::Debug for SchedulePayload {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("SchedulePayload").finish_non_exhaustive()
    }
}

fn entry(row: &Row<'_>) -> Result<ScheduledText> {
    let count = row
        .get::<_, Option<u32>>(5)?
        .and_then(std::num::NonZeroU32::new);
    let unit = row.get::<_, Option<String>>(6)?;
    let repeat = count
        .zip(
            unit.as_deref()
                .and_then(|key| RepeatUnit::ALL.into_iter().find(|unit| unit.key() == key)),
        )
        .map(|(every, unit)| ScheduleRepeat { every, unit });
    Ok(ScheduledText {
        id: row.get(0)?,
        chat: row.get(1)?,
        text: row.get(2)?,
        at: row.get(3)?,
        status: match row.get::<_, String>(4)?.as_str() {
            "pending" | "pending_payload" => ScheduleStatus::Pending,
            "sending" => ScheduleStatus::Sending,
            "sent" => ScheduleStatus::Sent,
            "failed" => ScheduleStatus::Failed,
            "cancelled" => ScheduleStatus::Cancelled,
            _ => ScheduleStatus::Unconfirmed,
        },
        repeat,
    })
}

fn enqueue(
    batch: &Batch<'_>,
    chat: &str,
    text: &str,
    at: i64,
    repeat: Option<(ScheduleRepeat, i64)>,
    payload: Option<i64>,
) -> Result<()> {
    // Older builds only send 'pending' rows and would interpret the summary as text.
    let status = if payload.is_some() {
        "pending_payload"
    } else {
        "pending"
    };
    let occurrence = batch.query_row(
        "INSERT INTO scheduled_texts (chat, body, due_at, status) VALUES (?1, ?2, ?3, ?4) RETURNING id",
        params![chat, text, at, status],
        |row| row.get::<_, i64>(0),
    )?;
    if let Some((repeat, anchor)) = repeat {
        batch.execute(
            "INSERT INTO scheduled_repeats (occurrence, anchor, every, unit) VALUES (?1, ?2, ?3, ?4)",
            params![occurrence, anchor, repeat.every.get(), repeat.unit.key()],
        )?;
    }
    if let Some(payload) = payload {
        batch.execute(
            "INSERT INTO scheduled_payload_links (occurrence, payload) VALUES (?1, ?2)",
            params![occurrence, payload],
        )?;
    }
    Ok(())
}

fn prune_payloads(batch: &Batch<'_>) -> Result<()> {
    batch.execute(
        "DELETE FROM scheduled_payload_links AS l WHERE EXISTS (
             SELECT 1 FROM scheduled_texts s WHERE s.id = l.occurrence
               AND s.status NOT IN ('pending', 'pending_payload', 'sending')
         )",
        [],
    )?;
    batch.execute(
        "DELETE FROM scheduled_payloads WHERE id NOT IN (SELECT payload FROM scheduled_payload_links)",
        [],
    )?;
    Ok(())
}

impl Archive {
    pub(crate) fn schedule_texts(
        &self,
        recipients: &[String],
        text: &str,
        at: i64,
        repeat: Option<ScheduleRepeat>,
    ) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        for chat in recipients {
            enqueue(
                &batch,
                chat,
                text,
                at,
                repeat.map(|repeat| (repeat, at)),
                None,
            )?;
        }
        batch.commit()
    }

    pub(crate) fn schedule_payloads(
        &self,
        recipients: &[String],
        payloads: Vec<SchedulePayload>,
        at: i64,
        repeat: Option<ScheduleRepeat>,
    ) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        for payload in payloads {
            let content = serde_json::to_string(&payload.content)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
            let id = batch.query_row(
                "INSERT INTO scheduled_payloads (content, bytes) VALUES (?1, ?2) RETURNING id",
                params![content, payload.bytes],
                |row| row.get(0),
            )?;
            for chat in recipients {
                enqueue(
                    &batch,
                    chat,
                    &payload.summary,
                    at,
                    repeat.map(|repeat| (repeat, at)),
                    Some(id),
                )?;
            }
        }
        batch.commit()
    }

    pub(crate) fn scheduled_payload(&self, id: i64) -> Result<Option<SchedulePayload>> {
        self.connection
            .query_row(
                "SELECT p.content, p.bytes, s.body FROM scheduled_texts s
                 LEFT JOIN scheduled_payload_links l ON l.occurrence = s.id
                 LEFT JOIN scheduled_payloads p ON p.id = l.payload
                 WHERE s.id = ?1 AND s.status = 'pending_payload'",
                [id],
                |row| {
                    let content =
                        serde_json::from_str(&row.get::<_, String>(0)?).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                0,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })?;
                    Ok(SchedulePayload {
                        summary: row.get(2)?,
                        content,
                        bytes: row.get(1)?,
                    })
                },
            )
            .optional()
    }

    pub(crate) fn scheduled_texts(&self) -> Result<Vec<ScheduledText>> {
        let mut statement = self.connection.prepare(
            "SELECT s.id, s.chat, s.body, s.due_at, s.status, r.every, r.unit
             FROM scheduled_texts s LEFT JOIN scheduled_repeats r ON r.occurrence = s.id
             LEFT JOIN chats c ON c.id = s.chat WHERE COALESCE(c.locked, 0) = 0
             ORDER BY (s.status IN ('pending', 'pending_payload', 'sending')) DESC,
                      CASE WHEN s.status IN ('pending', 'pending_payload', 'sending') THEN s.due_at ELSE -s.due_at END,
                      s.id DESC",
        )?;
        statement.query_map([], entry)?.collect()
    }

    pub(crate) fn due_text(&self, now: i64) -> Result<Option<ScheduledText>> {
        self.connection
            .query_row(
                "SELECT s.id, s.chat, s.body, s.due_at, s.status, r.every, r.unit
                 FROM scheduled_texts s LEFT JOIN scheduled_repeats r ON r.occurrence = s.id
                 WHERE s.status IN ('pending', 'pending_payload') AND s.due_at <= ?1
                   AND NOT EXISTS (SELECT 1 FROM scheduled_texts WHERE status = 'sending')
                 ORDER BY s.due_at, s.id LIMIT 1",
                [now],
                entry,
            )
            .optional()
    }

    pub(crate) fn claim_scheduled_text(&self, id: i64, message: &str) -> Result<bool> {
        let updated = self.connection.execute(
            "UPDATE scheduled_texts SET status = 'sending', message_id = ?2
             WHERE id = ?1 AND status IN ('pending', 'pending_payload')
               AND NOT EXISTS (SELECT 1 FROM scheduled_texts WHERE status = 'sending')",
            params![id, message],
        )?;
        Ok(updated != 0)
    }

    pub(crate) fn cancel_scheduled_text(&self, id: i64) -> Result<bool> {
        self.stop_scheduled_text(id, "cancelled")
    }

    pub(crate) fn fail_scheduled_text(&self, id: i64) -> Result<bool> {
        self.stop_scheduled_text(id, "failed")
    }

    fn stop_scheduled_text(&self, id: i64, status: &str) -> Result<bool> {
        let batch = Batch::begin(&self.connection)?;
        let updated = batch.execute(
            "UPDATE scheduled_texts SET status = ?2 WHERE id = ?1 AND status IN ('pending', 'pending_payload')",
            params![id, status],
        )?;
        prune_payloads(&batch)?;
        batch.commit()?;
        Ok(updated != 0)
    }

    pub(crate) fn fail_claimed_schedule(&self, message: &str) -> Result<bool> {
        let batch = Batch::begin(&self.connection)?;
        let updated = batch.execute(
            "UPDATE scheduled_texts SET status = 'failed' WHERE status = 'sending' AND message_id = ?1",
            [message],
        )?;
        prune_payloads(&batch)?;
        batch.commit()?;
        Ok(updated != 0)
    }

    pub(crate) fn release_scheduled_upload(&self, message: &str) -> Result<bool> {
        let updated = self.connection.execute(
            "UPDATE scheduled_texts SET status = 'pending_payload', message_id = NULL
             WHERE status = 'sending' AND message_id = ?1",
            [message],
        )?;
        Ok(updated != 0)
    }

    pub(crate) fn finish_scheduled_text(
        &self,
        message: &str,
        sent: bool,
        now: i64,
    ) -> Result<bool> {
        let Some((row, anchor, payload)) = self
            .connection
            .query_row(
                "SELECT s.id, s.chat, s.body, s.due_at, s.status, r.every, r.unit, r.anchor, l.payload
             FROM scheduled_texts s LEFT JOIN scheduled_repeats r ON r.occurrence = s.id
             LEFT JOIN scheduled_payload_links l ON l.occurrence = s.id
             WHERE s.status = 'sending' AND s.message_id = ?1",
                [message],
                |row| Ok((entry(row)?, row.get::<_, Option<i64>>(7)?, row.get(8)?)),
            )
            .optional()?
        else {
            return Ok(false);
        };
        let batch = Batch::begin(&self.connection)?;
        let updated = batch.execute(
            "UPDATE scheduled_texts SET status = ?2 WHERE status = 'sending' AND message_id = ?1",
            params![message, if sent { "sent" } else { "unconfirmed" }],
        )?;
        if updated != 0
            && sent
            && let Some((repeat, anchor)) = row.repeat.zip(anchor)
            && let Some(next) = crate::util::next_schedule_repeat(repeat, anchor, now.max(row.at))
        {
            enqueue(
                &batch,
                &row.chat,
                &row.text,
                next,
                Some((repeat, anchor)),
                payload,
            )?;
        }
        prune_payloads(&batch)?;
        batch.commit()?;
        Ok(updated != 0)
    }

    /// A previous process could have sent this before it received the result.
    pub(crate) fn recover_scheduled_texts(&self) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        batch.execute(
            "UPDATE scheduled_texts SET status = 'unconfirmed' WHERE status = 'sending'",
            [],
        )?;
        prune_payloads(&batch)?;
        batch.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_picker_media_preserves_both_the_format_and_bytes() {
        let archive = Archive::in_memory().unwrap();
        for (format, bytes) in [
            (ScheduledContent::Sticker, b"webp"),
            (
                ScheduledContent::Gif {
                    width: 320,
                    height: 180,
                },
                b"mp4!",
            ),
        ] {
            archive
                .schedule_payloads(
                    &["1@s.whatsapp.net".into()],
                    vec![SchedulePayload {
                        summary: "Fixture".into(),
                        content: format.clone(),
                        bytes: Some(bytes.to_vec()),
                    }],
                    100,
                    None,
                )
                .unwrap();
            let row = archive.due_text(100).unwrap().unwrap();
            let payload = archive.scheduled_payload(row.id).unwrap().unwrap();
            assert_eq!(payload.content, format);
            assert_eq!(payload.bytes.as_deref(), Some(bytes.as_slice()));
            assert!(archive.cancel_scheduled_text(row.id).unwrap());
        }
    }

    #[test]
    fn a_scheduled_file_survives_reopen_and_is_shared_until_its_last_occurrence() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("archive.db");
        let open = || Archive::open_encrypted_for_test(&path, &[25; 32]).unwrap();
        let content = ScheduledContent::File {
            name: "fixture.pdf".into(),
            mime: "application/pdf".into(),
            document: true,
            caption: Some("Fixture".into()),
        };
        let repeat = ScheduleRepeat {
            every: std::num::NonZeroU32::MIN,
            unit: RepeatUnit::Minutes,
        };
        open()
            .schedule_payloads(
                &["1@s.whatsapp.net".into(), "2@g.us".into()],
                vec![SchedulePayload {
                    summary: "fixture.pdf".into(),
                    content: content.clone(),
                    bytes: Some(vec![1, 2, 3]),
                }],
                100,
                Some(repeat),
            )
            .unwrap();
        let archive = open();
        let first = archive.due_text(100).unwrap().unwrap();
        let payload = archive.scheduled_payload(first.id).unwrap().unwrap();
        assert_eq!(payload.content, content);
        assert_eq!(payload.bytes, Some(vec![1, 2, 3]));
        assert!(archive.claim_scheduled_text(first.id, "initial").unwrap());
        assert!(archive.release_scheduled_upload("initial").unwrap());
        assert_eq!(archive.due_text(100).unwrap().unwrap().id, first.id);
        assert!(archive.claim_scheduled_text(first.id, "retry").unwrap());
        assert!(archive.finish_scheduled_text("retry", true, 100).unwrap());
        assert!(archive.scheduled_payload(first.id).unwrap().is_none());
        let second = archive.due_text(100).unwrap().unwrap();
        assert!(archive.cancel_scheduled_text(second.id).unwrap());
        let next = archive.due_text(160).unwrap().unwrap();
        assert_eq!(next.chat, first.chat);
        assert_eq!(
            archive.scheduled_payload(next.id).unwrap().unwrap().bytes,
            Some(vec![1, 2, 3])
        );
        assert!(archive.claim_scheduled_text(next.id, "repeated").unwrap());
        assert!(archive.fail_claimed_schedule("repeated").unwrap());
        assert_eq!(
            archive
                .connection
                .query_row("SELECT COUNT(*) FROM scheduled_payloads", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn locations_and_polls_keep_their_parameters_separate_from_the_summary() {
        let archive = Archive::in_memory().unwrap();
        let location = ScheduledContent::Location {
            latitude: 18.1234567,
            longitude: -36.1234567,
        };
        let poll = ScheduledContent::Poll(crate::model::PollDraft {
            question: "Where?".into(),
            options: vec!["Here".into(), "There".into()],
            multiple: false,
        });
        archive
            .schedule_payloads(
                &["1@s.whatsapp.net".into()],
                [&location, &poll]
                    .into_iter()
                    .map(|content| SchedulePayload {
                        summary: "Fixture".into(),
                        content: content.clone(),
                        bytes: None,
                    })
                    .collect(),
                100,
                None,
            )
            .unwrap();
        let rows = archive.scheduled_texts().unwrap();
        let legacy_pending = archive
            .connection
            .query_row(
                "SELECT COUNT(*) FROM scheduled_texts WHERE status = 'pending'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        assert_eq!(legacy_pending, 0);
        let contents: Vec<_> = rows
            .iter()
            .map(|row| archive.scheduled_payload(row.id).unwrap().unwrap().content)
            .collect();
        assert_eq!(contents, [poll, location]);
        archive.clear().unwrap();
        assert!(archive.scheduled_payload(rows[0].id).unwrap().is_none());
    }

    #[test]
    fn a_repeat_keeps_history_and_advances_independently_for_each_recipient() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("archive.db");
        let open = || Archive::open_encrypted_for_test(&path, &[24; 32]).unwrap();
        let archive = open();
        let repeat = ScheduleRepeat {
            every: std::num::NonZeroU32::new(2).unwrap(),
            unit: RepeatUnit::Minutes,
        };
        archive
            .schedule_texts(
                &["1@s.whatsapp.net".into(), "2@g.us".into()],
                "Fixture",
                100,
                Some(repeat),
            )
            .unwrap();
        let first = archive.due_text(100).unwrap().unwrap();
        assert!(archive.claim_scheduled_text(first.id, "first").unwrap());
        assert!(archive.finish_scheduled_text("first", true, 500).unwrap());
        assert!(!archive.finish_scheduled_text("first", true, 501).unwrap());
        drop(archive);
        let archive = open();
        archive.recover_scheduled_texts().unwrap();
        let second = archive.due_text(500).unwrap().unwrap();
        assert_ne!(first.chat, second.chat);
        assert!(archive.claim_scheduled_text(second.id, "second").unwrap());
        assert!(archive.finish_scheduled_text("second", false, 505).unwrap());
        assert!(archive.due_text(579).unwrap().is_none());
        let next = archive.due_text(580).unwrap().unwrap();
        assert_eq!(next.chat, first.chat);
        assert_eq!(next.repeat, Some(repeat));
        assert_eq!(archive.scheduled_texts().unwrap().len(), 3);
        assert!(archive.cancel_scheduled_text(next.id).unwrap());
        assert!(archive.due_text(1_000).unwrap().is_none());
    }

    #[test]
    fn schedules_survive_reopen_and_an_uncertain_send_is_not_repeated() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("archive.db");
        let key = [23; 32];
        let open = || Archive::open_encrypted_for_test(&path, &key).unwrap();
        {
            let archive = open();
            archive
                .schedule_texts(&["1@s.whatsapp.net".into()], "Fixture", 100, None)
                .unwrap();
            archive
                .schedule_texts(&["2@g.us".into()], "Another fixture", 200, None)
                .unwrap();
            assert!(archive.due_text(99).unwrap().is_none());
            let due = archive.due_text(100).unwrap().unwrap();
            assert!(archive.claim_scheduled_text(due.id, "first").unwrap());
            assert!(!archive.cancel_scheduled_text(due.id).unwrap());
            assert!(archive.due_text(200).unwrap().is_none());
        }
        let archive = open();
        archive.recover_scheduled_texts().unwrap();
        let due = archive.due_text(200).unwrap().unwrap();
        assert_eq!(due.chat, "2@g.us");
        assert!(archive.claim_scheduled_text(due.id, "second").unwrap());
        assert!(archive.finish_scheduled_text("second", true, 200).unwrap());
        assert!(archive.due_text(999).unwrap().is_none());
        let states: Vec<_> = archive
            .scheduled_texts()
            .unwrap()
            .iter()
            .map(|row| row.status)
            .collect();
        assert_eq!(states, [ScheduleStatus::Sent, ScheduleStatus::Unconfirmed]);
    }

    #[test]
    fn cancelled_messages_stay_in_the_table_and_never_become_due() {
        let archive = Archive::in_memory().unwrap();
        archive
            .schedule_texts(&["1@s.whatsapp.net".into()], "Fixture", 100, None)
            .unwrap();
        let row = archive.scheduled_texts().unwrap().pop().unwrap();
        assert!(archive.cancel_scheduled_text(row.id).unwrap());
        assert!(archive.due_text(100).unwrap().is_none());
        assert_eq!(
            archive.scheduled_texts().unwrap()[0].status,
            ScheduleStatus::Cancelled
        );
        archive.clear().unwrap();
        assert!(archive.scheduled_texts().unwrap().is_empty());
    }
}
