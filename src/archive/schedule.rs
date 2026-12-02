use rusqlite::{OptionalExtension, Result, Row, params};

use crate::model::{RepeatUnit, ScheduleRepeat, ScheduleStatus, ScheduledText};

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
";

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
            "pending" => ScheduleStatus::Pending,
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
    repeat: Option<ScheduleRepeat>,
    anchor: i64,
) -> Result<()> {
    let occurrence = batch.query_row(
        "INSERT INTO scheduled_texts (chat, body, due_at) VALUES (?1, ?2, ?3) RETURNING id",
        params![chat, text, at],
        |row| row.get::<_, i64>(0),
    )?;
    if let Some(repeat) = repeat {
        batch.execute(
            "INSERT INTO scheduled_repeats (occurrence, anchor, every, unit) VALUES (?1, ?2, ?3, ?4)",
            params![occurrence, anchor, repeat.every.get(), repeat.unit.key()],
        )?;
    }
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
            enqueue(&batch, chat, text, at, repeat, at)?;
        }
        batch.commit()
    }

    pub(crate) fn scheduled_texts(&self) -> Result<Vec<ScheduledText>> {
        let mut statement = self.connection.prepare(
            "SELECT s.id, s.chat, s.body, s.due_at, s.status, r.every, r.unit
             FROM scheduled_texts s LEFT JOIN scheduled_repeats r ON r.occurrence = s.id
             LEFT JOIN chats c ON c.id = s.chat WHERE COALESCE(c.locked, 0) = 0
             ORDER BY (s.status IN ('pending', 'sending')) DESC,
                      CASE WHEN s.status IN ('pending', 'sending') THEN s.due_at ELSE -s.due_at END,
                      s.id DESC",
        )?;
        statement.query_map([], entry)?.collect()
    }

    pub(crate) fn due_text(&self, now: i64) -> Result<Option<ScheduledText>> {
        self.connection
            .query_row(
                "SELECT s.id, s.chat, s.body, s.due_at, s.status, r.every, r.unit
                 FROM scheduled_texts s LEFT JOIN scheduled_repeats r ON r.occurrence = s.id
                 WHERE s.status = 'pending' AND s.due_at <= ?1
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
             WHERE id = ?1 AND status = 'pending'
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
        let updated = self.connection.execute(
            "UPDATE scheduled_texts SET status = ?2 WHERE id = ?1 AND status = 'pending'",
            params![id, status],
        )?;
        Ok(updated != 0)
    }

    pub(crate) fn finish_scheduled_text(
        &self,
        message: &str,
        sent: bool,
        now: i64,
    ) -> Result<bool> {
        let Some((row, anchor)) = self
            .connection
            .query_row(
                "SELECT s.id, s.chat, s.body, s.due_at, s.status, r.every, r.unit, r.anchor
             FROM scheduled_texts s LEFT JOIN scheduled_repeats r ON r.occurrence = s.id
             WHERE s.status = 'sending' AND s.message_id = ?1",
                [message],
                |row| Ok((entry(row)?, row.get::<_, Option<i64>>(7)?)),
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
            enqueue(&batch, &row.chat, &row.text, next, Some(repeat), anchor)?;
        }
        batch.commit()?;
        Ok(updated != 0)
    }

    /// A previous process could have sent this before it received the result.
    pub(crate) fn recover_scheduled_texts(&self) -> Result<()> {
        self.connection.execute(
            "UPDATE scheduled_texts SET status = 'unconfirmed' WHERE status = 'sending'",
            [],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
