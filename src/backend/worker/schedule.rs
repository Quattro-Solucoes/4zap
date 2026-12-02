use super::{Event, Worker};
use crate::model::{ChatId, ChatKind, ScheduleRepeat};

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

    pub(super) fn save_schedule(
        &self,
        recipients: Vec<ChatId>,
        text: &str,
        at: i64,
        repeat: Option<ScheduleRepeat>,
    ) {
        let mut recipients: Vec<_> = recipients
            .iter()
            .map(|chat| self.canonical_str(chat))
            .collect();
        recipients.sort_unstable();
        recipients.dedup();
        let saved = !recipients.is_empty()
            && at > crate::util::now()
            && jiff::Timestamp::from_second(at).is_ok()
            && !text.trim().is_empty()
            && repeat
                .is_none_or(|repeat| crate::util::next_schedule_repeat(repeat, at, at).is_some())
            && recipients
                .iter()
                .all(|chat| self.scheduled_destination(chat))
            && self
                .archive
                .schedule_texts(&recipients, text, at, repeat)
                .is_ok();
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

    pub(super) fn pump_scheduled_texts(&mut self) {
        if !self.privacy_ready
            || self.blocklist.loading
            || self.blocklist.pending
            || self.connected_client().is_none()
        {
            return;
        }
        let Ok(Some(entry)) = self.archive.due_text(crate::util::now()) else {
            return;
        };
        let chat = self.canonical_str(&entry.chat);
        if !self.scheduled_destination(&chat) {
            if self.archive.fail_scheduled_text(entry.id).unwrap_or(false) {
                self.emit_scheduled_texts();
            }
            return;
        }
        self.send_text(chat, entry.text, None, Vec::new(), None, Some(entry.id));
    }
}
