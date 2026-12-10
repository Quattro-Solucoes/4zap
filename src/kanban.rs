//! Local task boards, stored in each account's encrypted archive.

use serde::{Deserialize, Serialize};

pub const TITLE_LIMIT: usize = 160;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub columns: Vec<Column>,
    next_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub id: u64,
    /// Built-in columns use a localized name until renamed.
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub details: Details,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    pub description: String,
    #[serde(
        alias = "label",
        deserialize_with = "deserialize_labels",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub labels: Vec<CardLabel>,
    pub date: Option<jiff::civil::Date>,
    pub time: Option<jiff::civil::Time>,
    pub checklist: Vec<ChecklistItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<MessageLink>,
}

fn deserialize_labels<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<CardLabel>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StoredLabels {
        Multiple(Vec<CardLabel>),
        Single(Option<CardLabel>),
    }

    Ok(match StoredLabels::deserialize(deserializer)? {
        StoredLabels::Multiple(labels) => labels,
        StoredLabels::Single(label) => label.into_iter().collect(),
    })
}

/// Both identifiers belong to the account that owns the board.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageLink {
    pub chat: crate::model::ChatId,
    pub message: String,
}

impl MessageLink {
    pub(crate) fn supports(content: &crate::model::Content) -> bool {
        use crate::model::Content;
        !matches!(
            content,
            Content::Revoked
                | Content::PhoneOnly { .. }
                | Content::Call { .. }
                | Content::DisappearingTimer { .. }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardLabel {
    pub name: String,
    pub color: String,
}

impl Default for CardLabel {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: crate::archive::DEFAULT_COLOR.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub text: String,
    pub done: bool,
}

impl Details {
    pub fn completed(&self) -> usize {
        self.checklist.iter().filter(|item| item.done).count()
    }

    pub(crate) fn valid_label_colors(&self) -> bool {
        self.labels.iter().all(|label| {
            label.name.trim().is_empty() || crate::archive::normalize_color(&label.color).is_some()
        })
    }

    fn normalize(&mut self) -> Option<()> {
        self.labels.retain(|label| !label.name.trim().is_empty());
        for label in &mut self.labels {
            label.name = label.name.trim().to_owned();
            label.color = crate::archive::normalize_color(&label.color)?;
        }
        let mut seen = std::collections::HashSet::new();
        self.labels.retain(|label| {
            seen.insert((crate::util::search_key(&label.name), label.color.clone()))
        });
        if self.date.is_none() {
            self.time = None;
        }
        Some(())
    }
}

impl Default for Board {
    fn default() -> Self {
        Self {
            columns: (1..=3)
                .map(|id| Column {
                    id,
                    title: None,
                    color: None,
                    cards: Vec::new(),
                })
                .collect(),
            next_id: 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    NewColumn,
    Column(u64),
    NewCard(Option<u64>),
    Card { id: u64, column: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub target: Target,
    pub title: String,
    pub column_color: String,
    default_column_title: Option<String>,
    pub details: Box<Details>,
    pub checklist_input: String,
}

impl Editor {
    pub fn new(target: Target, title: impl Into<String>) -> Self {
        Self {
            target,
            title: title.into(),
            column_color: String::new(),
            default_column_title: None,
            details: Box::default(),
            checklist_input: String::new(),
        }
    }

    pub fn for_column(column: &Column, title: &str) -> Self {
        let mut editor = Self::new(Target::Column(column.id), title);
        editor.column_color = column.color.clone().unwrap_or_default();
        editor.default_column_title = column.title.is_none().then(|| title.to_owned());
        editor
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Edit(Editor),
    Move {
        id: u64,
        column: u64,
        before: Option<u64>,
    },
    MoveColumn {
        id: u64,
        before: Option<u64>,
    },
    RemoveColumn(u64),
}

impl Board {
    pub(crate) fn sources_mut(&mut self) -> impl Iterator<Item = &mut MessageLink> {
        self.columns
            .iter_mut()
            .flat_map(|column| &mut column.cards)
            .filter_map(|card| card.details.source.as_mut())
    }

    fn column(&self, id: u64) -> Option<usize> {
        self.columns.iter().position(|column| column.id == id)
    }

    fn card(&self, id: u64) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(index, column)| {
            column
                .cards
                .iter()
                .position(|card| card.id == id)
                .map(|card| (index, card))
        })
    }

    fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub(crate) fn apply(&mut self, change: Change) -> Option<()> {
        match change {
            Change::Move { id, column, before } => self.move_card(id, column, before),
            Change::MoveColumn { id, before } => self.move_column(id, before),
            Change::RemoveColumn(id) => {
                let index = self.column(id)?;
                self.columns.remove(index);
                Some(())
            }
            Change::Edit(Editor {
                target,
                title,
                column_color,
                default_column_title,
                mut details,
                ..
            }) => {
                let title = title.trim();
                if title.is_empty() || title.chars().count() > TITLE_LIMIT {
                    return None;
                }
                let rename_column = default_column_title.as_deref() != Some(title);
                let title = title.to_owned();
                let color = (!column_color.is_empty()).then_some(column_color);
                details.normalize()?;
                match target {
                    Target::NewColumn => {
                        let id = self.allocate_id();
                        self.columns.push(Column {
                            id,
                            title: Some(title),
                            color,
                            cards: Vec::new(),
                        });
                    }
                    Target::Column(id) => {
                        let column = self.column(id)?;
                        if rename_column {
                            self.columns[column].title = Some(title);
                        }
                        self.columns[column].color = color;
                    }
                    Target::NewCard(column) => {
                        let column = if let Some(id) = column {
                            self.column(id)?
                        } else {
                            if self.columns.is_empty() {
                                let id = self.allocate_id();
                                self.columns.push(Column {
                                    id,
                                    title: None,
                                    color: None,
                                    cards: Vec::new(),
                                });
                            }
                            0
                        };
                        let id = self.allocate_id();
                        self.columns[column].cards.push(Card {
                            id,
                            title,
                            details: *details,
                        });
                    }
                    Target::Card { id, column } => {
                        let (source, card) = self.card(id)?;
                        let destination = self.column(column)?;
                        details.source = self.columns[source].cards[card].details.source.take();
                        self.columns[source].cards[card] = Card {
                            id,
                            title,
                            details: *details,
                        };
                        if source != destination {
                            self.move_card(id, column, None)?;
                        }
                    }
                }
                Some(())
            }
        }
    }

    fn move_card(&mut self, id: u64, column: u64, before: Option<u64>) -> Option<()> {
        let (source, card) = self.card(id)?;
        let destination = self.column(column)?;
        if before == Some(id) {
            return (source == destination).then_some(());
        }
        let cards = &self.columns[destination].cards;
        let index = match before {
            Some(before) => cards.iter().position(|card| card.id == before)?,
            None => cards.len(),
        };
        let index = index - usize::from(source == destination && card < index);
        let card = self.columns[source].cards.remove(card);
        self.columns[destination].cards.insert(index, card);
        Some(())
    }

    fn move_column(&mut self, id: u64, before: Option<u64>) -> Option<()> {
        let source = self.column(id)?;
        let index = match before {
            Some(before) => self.column(before)?,
            None => self.columns.len(),
        };
        let index = index - usize::from(source < index);
        if source != index {
            let column = self.columns.remove(source);
            self.columns.insert(index, column);
        }
        Some(())
    }
}

const ARCHIVE_KEY: &str = "kanban_board_v1";

impl crate::archive::Archive {
    pub(crate) fn kanban_board(&self) -> anyhow::Result<Board> {
        self.meta(ARCHIVE_KEY)?
            .map(|json| serde_json::from_str(&json))
            .transpose()
            .map(|board| board.unwrap_or_default())
            .map_err(Into::into)
    }

    pub(crate) fn change_kanban(&self, change: Change) -> anyhow::Result<Board> {
        let mut board = self.kanban_board()?;
        board
            .apply(change)
            .ok_or_else(|| anyhow::anyhow!("invalid Kanban change"))?;
        self.set_meta(ARCHIVE_KEY, &serde_json::to_string(&board)?)?;
        Ok(board)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Archive;

    fn edit(target: Target, title: &str) -> Change {
        Change::Edit(Editor::new(target, title))
    }

    #[test]
    fn changes_round_trip_in_the_owning_archive() {
        let first = Archive::in_memory().unwrap();
        let second = Archive::in_memory().unwrap();
        let board = first
            .change_kanban(edit(Target::NewColumn, "Review"))
            .unwrap();
        let review = board.columns.last().unwrap().id;
        let board = first
            .change_kanban(edit(Target::NewCard(Some(1)), "Draft"))
            .unwrap();
        let id = board.columns[0].cards[0].id;
        first
            .change_kanban(edit(Target::Card { id, column: review }, "Ship"))
            .unwrap();
        first
            .change_kanban(edit(Target::Column(review), "Approved"))
            .unwrap();

        let saved = first.kanban_board().unwrap();
        assert!(saved.columns[0].cards.is_empty());
        assert_eq!(saved.columns[3].title.as_deref(), Some("Approved"));
        assert_eq!(
            saved.columns[3].cards,
            [Card {
                id,
                title: "Ship".into(),
                details: Details::default(),
            }]
        );
        assert_eq!(second.kanban_board().unwrap(), Board::default());
        first.clear().unwrap();
        assert_eq!(first.kanban_board().unwrap(), Board::default());
    }

    #[test]
    fn title_only_cards_load_and_store_new_details_when_moved() {
        let archive = Archive::in_memory().unwrap();
        archive.set_meta(ARCHIVE_KEY, r#"{"next_id":5,"columns":[{"id":1,"title":null,"cards":[{"id":4,"title":"Old card"}]},{"id":2,"title":null,"cards":[]}]}"#).unwrap();
        let original = archive.kanban_board().unwrap();
        assert_eq!(original.columns[0].cards[0].details, Details::default());
        assert_eq!(original.columns[0].color, None);

        let mut editor = Editor::new(Target::Card { id: 4, column: 2 }, "Updated");
        *editor.details = Details {
            description: "*Materials*\n- Read the notes".into(),
            labels: vec![CardLabel {
                name: "Meeting".into(),
                color: "#a855f7".into(),
            }],
            date: Some("2027-01-12".parse().unwrap()),
            time: Some("14:30".parse().unwrap()),
            checklist: vec![ChecklistItem {
                text: "Read the notes".into(),
                done: true,
            }],
            source: None,
        };
        let details = editor.details.as_ref().clone();
        archive.change_kanban(Change::Edit(editor)).unwrap();
        let updated = archive.kanban_board().unwrap();
        assert!(updated.columns[0].cards.is_empty());
        let card = &updated.columns[1].cards[0];
        assert_eq!(card.title, "Updated");
        assert_eq!(card.details, details);
        assert_eq!(card.details.completed(), 1);
    }

    #[test]
    fn moves_reorder_without_losing_cards_and_reject_stale_targets() {
        let mut board = Board::default();
        board
            .apply(edit(Target::NewCard(Some(1)), "First"))
            .unwrap();
        board
            .apply(edit(Target::NewCard(Some(1)), "Second"))
            .unwrap();
        board
            .apply(edit(Target::NewCard(Some(2)), "Third"))
            .unwrap();
        let first = board.columns[0].cards[0].id;
        let second = board.columns[0].cards[1].id;
        let third = board.columns[1].cards[0].id;
        board
            .apply(Change::Move {
                id: first,
                column: 1,
                before: None,
            })
            .unwrap();
        assert_eq!(board.columns[0].cards[0].id, second);
        board
            .apply(Change::Move {
                id: second,
                column: 2,
                before: Some(third),
            })
            .unwrap();
        assert_eq!(
            board.columns[1]
                .cards
                .iter()
                .map(|card| card.id)
                .collect::<Vec<_>>(),
            [second, third]
        );

        let snapshot = board.clone();
        assert!(
            board
                .apply(Change::Move {
                    id: first,
                    column: 2,
                    before: Some(first)
                })
                .is_none()
        );
        assert!(
            board
                .apply(edit(
                    Target::Card {
                        id: first,
                        column: 2
                    },
                    " "
                ))
                .is_none()
        );
        assert_eq!(board, snapshot);
    }

    #[test]
    fn column_order_is_saved_with_its_cards() {
        let archive = Archive::in_memory().unwrap();
        archive
            .change_kanban(edit(Target::NewCard(Some(1)), "Draft"))
            .unwrap();
        let original = archive.kanban_board().unwrap();
        archive
            .change_kanban(Change::MoveColumn {
                id: 1,
                before: None,
            })
            .unwrap();
        let saved = archive.kanban_board().unwrap();
        assert_eq!(
            saved.columns,
            [
                original.columns[1].clone(),
                original.columns[2].clone(),
                original.columns[0].clone()
            ]
        );
        assert!(
            archive
                .change_kanban(Change::MoveColumn {
                    id: 1,
                    before: Some(999)
                })
                .is_err()
        );
        assert_eq!(archive.kanban_board().unwrap(), saved);
        archive
            .change_kanban(Change::MoveColumn {
                id: 1,
                before: Some(2),
            })
            .unwrap();
        assert_eq!(archive.kanban_board().unwrap(), original);
    }

    #[test]
    fn column_colors_survive_reordering_and_can_be_cleared() {
        let archive = Archive::in_memory().unwrap();
        let mut editor = Editor::new(Target::NewColumn, "Review");
        editor.column_color = "#a855f7".into();
        let board = archive.change_kanban(Change::Edit(editor)).unwrap();
        let id = board.columns.last().unwrap().id;
        archive
            .change_kanban(Change::MoveColumn {
                id,
                before: Some(1),
            })
            .unwrap();
        let board = archive.kanban_board().unwrap();
        let column = &board.columns[0];
        let mut editor = Editor::for_column(column, "Review");
        assert_eq!(column.id, id);
        assert_eq!(editor.column_color, "#a855f7");
        editor.column_color.clear();
        let board = archive.change_kanban(Change::Edit(editor)).unwrap();
        assert_eq!(board.columns[0].color, None);
        assert_eq!(board.columns[0].title.as_deref(), Some("Review"));
    }

    #[test]
    fn removing_a_column_only_removes_its_own_cards() {
        let archive = Archive::in_memory().unwrap();
        archive
            .change_kanban(edit(Target::NewCard(Some(1)), "Remove with column"))
            .unwrap();
        let board = archive
            .change_kanban(edit(Target::NewCard(Some(2)), "Keep"))
            .unwrap();
        archive.change_kanban(Change::RemoveColumn(1)).unwrap();
        let saved = archive.kanban_board().unwrap();
        assert_eq!(saved.columns, board.columns[1..]);
        assert!(archive.change_kanban(Change::RemoveColumn(1)).is_err());
        assert_eq!(archive.kanban_board().unwrap(), saved);
        archive.change_kanban(Change::RemoveColumn(2)).unwrap();
        archive.change_kanban(Change::RemoveColumn(3)).unwrap();
        assert!(archive.kanban_board().unwrap().columns.is_empty());
    }

    #[test]
    fn a_message_link_survives_renaming_and_moving_a_card() {
        let archive = Archive::in_memory().unwrap();
        let source = MessageLink {
            chat: "1@s.whatsapp.net".into(),
            message: "old-message".into(),
        };
        let mut editor = Editor::new(Target::NewCard(None), "Follow up");
        editor.details.source = Some(source.clone());
        let board = archive.change_kanban(Change::Edit(editor)).unwrap();
        let id = board.columns[0].cards[0].id;
        archive
            .change_kanban(edit(Target::Card { id, column: 2 }, "Renamed"))
            .unwrap();
        let saved = archive.kanban_board().unwrap();
        assert_eq!(saved.columns[1].cards[0].details.source, Some(source));
    }

    #[test]
    fn a_legacy_label_round_trips_with_a_second_label() {
        let archive = Archive::in_memory().unwrap();
        archive
            .set_meta(ARCHIVE_KEY, r##"{"next_id":5,"columns":[{"id":1,"title":null,"cards":[{"id":4,"title":"Draft","details":{"label":{"name":"Meeting","color":"#a855f7"}}}]}]}"##)
            .unwrap();
        let original = archive.kanban_board().unwrap();
        let card = &original.columns[0].cards[0];
        assert_eq!(card.details.labels[0].name, "Meeting");
        let mut editor = Editor::new(
            Target::Card {
                id: card.id,
                column: 1,
            },
            &card.title,
        );
        editor.details.as_mut().clone_from(&card.details);
        editor.details.labels.push(CardLabel {
            name: "  Priority  ".into(),
            color: "#ef4444".into(),
        });
        let saved = archive.change_kanban(Change::Edit(editor)).unwrap();
        let latest = archive.kanban_board().unwrap();
        assert_eq!(latest, saved);
        let labels = &latest.columns[0].cards[0].details.labels;
        assert_eq!(
            labels
                .iter()
                .map(|label| label.name.as_str())
                .collect::<Vec<_>>(),
            ["Meeting", "Priority"]
        );
        assert_eq!(labels[0].color, "#a855f7");
        assert_eq!(labels[1].color, "#ef4444");
    }

    #[test]
    fn card_label_colors_are_normalized_and_invalid_values_leave_the_board_unchanged() {
        let archive = Archive::in_memory().unwrap();
        let mut editor = Editor::new(Target::NewCard(Some(1)), "Custom label");
        editor.details.labels = vec![CardLabel {
            name: "Priority".into(),
            color: "  #AbC  ".into(),
        }];
        let saved = archive.change_kanban(Change::Edit(editor.clone())).unwrap();
        assert_eq!(saved.columns[0].cards[0].details.labels[0].color, "#aabbcc");
        editor.details.labels[0].color = "#12ç456".into();
        assert!(archive.change_kanban(Change::Edit(editor)).is_err());
        assert_eq!(archive.kanban_board().unwrap(), saved);
    }
}
