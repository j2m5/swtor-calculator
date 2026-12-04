use super::{validate_text, BuildStore, Catalog, Character, Result};

#[derive(Clone, Debug)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub updated: String,
}

#[derive(Clone, Debug)]
pub struct ChatTurnHandle {
    pub chat_id: String,
    pub id: String,
    attempt: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnStatus {
    Pending,
    Done,
    Failed,
}

pub struct StoredTurn {
    pub id: String,
    pub prompt: String,
    pub answer: String,
    pub status: TurnStatus,
    pub reports: String,
    pub created: String,
    pub updated: String,
    pub saved_key: Option<String>,
}

pub struct TurnCommit {
    pub applied: bool,
    pub saved_key: Option<String>,
}

impl StoredTurn {
    /// Returns only the visible options from a successful clarification report
    /// that belongs to this exact persisted answer.
    pub fn reply_options(&self) -> Vec<String> {
        Self::options_for(self.status, &self.answer, &self.reports)
    }

    fn options_for(status: TurnStatus, answer: &str, raw_reports: &str) -> Vec<String> {
        if status != TurnStatus::Done {
            return Vec::new();
        }
        let Ok(reports) = serde_json::from_str::<Vec<serde_json::Value>>(raw_reports) else {
            return Vec::new();
        };
        let candidates = reports
            .iter()
            .filter(|report| report["tool"] == "clarify")
            .map(|report| &report["result"])
            .filter(|result| {
                result["question"].as_str() == Some(answer)
                    && result
                        .get("error")
                        .is_none_or(|error| error.is_null() || error == "")
            })
            .filter_map(|result| result["options"].as_array())
            .flatten()
            .filter_map(serde_json::Value::as_str);
        crate::alfe::clarification_options(candidates, |_| true)
    }
}

fn saved(key: &str) -> Option<String> {
    (!key.is_empty()).then(|| key.to_owned())
}

impl BuildStore {
    /// Starts a new user turn only when the latest completed turn still offers
    /// the exact selected clarification option.
    pub fn begin_choice(
        &self,
        chat: &str,
        question_id: &str,
        option: &str,
    ) -> Result<Option<ChatTurnHandle>> {
        if chat.trim().is_empty() || question_id.trim().is_empty() {
            return Ok(None);
        }
        self.connection.transaction(|| {
            let rows = self.connection.query(
                "SELECT turn_id,status,answer,reports
                FROM alfe_turns WHERE chat_id=?1 ORDER BY rowid DESC LIMIT 1",
                &[chat],
            )?;
            let Some(row) = rows.first() else {
                return Ok(None);
            };
            if row[0] != question_id || row[1] != "done" {
                return Ok(None);
            }
            if !StoredTurn::options_for(TurnStatus::Done, &row[2], &row[3])
                .iter()
                .any(|visible| visible == option)
            {
                return Ok(None);
            }
            let handle = self.insert_turn(chat, option)?;
            Ok(Some(handle))
        })
    }

    fn insert_turn(&self, chat_id: &str, prompt: &str) -> Result<ChatTurnHandle> {
        let handle = ChatTurnHandle {
            chat_id: chat_id.to_owned(),
            id: self.new_key()?,
            attempt: self.new_key()?,
        };
        self.connection.query(
            "INSERT INTO alfe_turns (chat_id,turn_id,attempt,prompt) VALUES (?1,?2,?3,?4)",
            &[&handle.chat_id, &handle.id, &handle.attempt, prompt],
        )?;
        Ok(handle)
    }

    /// Deletes one conversation and all of its turns without affecting saved builds.
    pub fn delete_chat(&self, chat_id: &str) -> Result<bool> {
        validate_text(chat_id, "Идентификатор чата")?;
        self.connection.transaction(|| {
            self.connection
                .query("DELETE FROM alfe_turns WHERE chat_id=?1", &[chat_id])?;
            self.connection
                .query("DELETE FROM alfe_chats WHERE id=?1", &[chat_id])?;
            Ok(self.connection.query("SELECT changes()", &[])?[0][0] != "0")
        })
    }

    pub(super) fn initialize_chats(&self) -> Result<()> {
        self.connection.query(
            "CREATE TABLE IF NOT EXISTS alfe_chats (
            id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL)",
            &[],
        )?;
        self.connection.query("CREATE TABLE IF NOT EXISTS alfe_turns (
            chat_id TEXT NOT NULL, turn_id TEXT NOT NULL, attempt TEXT NOT NULL,
            prompt TEXT NOT NULL, answer TEXT NOT NULL DEFAULT '', reports TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','done','failed')),
            saved_key TEXT NOT NULL DEFAULT '',
            created TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            PRIMARY KEY (chat_id,turn_id))", &[])?;
        self.connection.query(
            "CREATE INDEX IF NOT EXISTS alfe_turn_order ON alfe_turns(chat_id)",
            &[],
        )?;
        Ok(())
    }

    pub fn chats(&self) -> Result<Vec<ChatSummary>> {
        let rows = self.connection.query("SELECT c.id,c.title,
            substr(replace(CASE WHEN t.status='done' THEN t.answer ELSE t.prompt END,char(10),' '),1,90),
            coalesce(strftime('%Y-%m-%d %H:%M',t.updated,'localtime'),substr(t.updated,1,16)||' UTC')
            FROM alfe_chats c JOIN alfe_turns t ON t.rowid=(
              SELECT max(rowid) FROM alfe_turns WHERE chat_id=c.id) ORDER BY t.rowid DESC", &[])?;
        Ok(rows
            .into_iter()
            .map(|r| ChatSummary {
                id: r[0].clone(),
                title: r[1].clone(),
                preview: r[2].clone(),
                updated: r[3].clone(),
            })
            .collect())
    }

    pub fn turns(&self, chat_id: &str) -> Result<Vec<StoredTurn>> {
        self.connection
            .query(
                "SELECT turn_id,prompt,answer,status,reports,
            coalesce(strftime('%H:%M',created,'localtime'),substr(created,12,5)||' UTC'),
            coalesce(strftime('%H:%M',updated,'localtime'),substr(updated,12,5)||' UTC'),saved_key
            FROM alfe_turns WHERE chat_id=?1 ORDER BY rowid",
                &[chat_id],
            )?
            .into_iter()
            .map(|r| {
                let status = match r[3].as_str() {
                    "pending" => TurnStatus::Pending,
                    "done" => TurnStatus::Done,
                    "failed" => TurnStatus::Failed,
                    _ => return Err("Неизвестный статус сообщения".into()),
                };
                Ok(StoredTurn {
                    id: r[0].clone(),
                    prompt: r[1].clone(),
                    answer: r[2].clone(),
                    status,
                    reports: r[4].clone(),
                    created: r[5].clone(),
                    updated: r[6].clone(),
                    saved_key: saved(&r[7]),
                })
            })
            .collect()
    }

    pub fn begin_turn(&self, chat: Option<&str>, prompt: &str) -> Result<ChatTurnHandle> {
        let prompt = validate_text(prompt.trim(), "Сообщение")?;
        self.connection.transaction(|| {
            let chat_id = if let Some(chat) = chat {
                if self
                    .connection
                    .query("SELECT id FROM alfe_chats WHERE id=?1", &[chat])?
                    .is_empty()
                {
                    return Err("Чат не найден".into());
                }
                chat.to_owned()
            } else {
                let id = self.new_key()?;
                let first_line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut letters = first_line.chars();
                let mut title: String = letters.by_ref().take(160).collect();
                if letters.next().is_some() {
                    title.push('…');
                }
                self.connection.query(
                    "INSERT INTO alfe_chats (id,title) VALUES (?1,?2)",
                    &[&id, &title],
                )?;
                id
            };
            self.insert_turn(&chat_id, prompt)
        })
    }

    pub fn retry_turn(&self, chat: &str, id: &str) -> Result<ChatTurnHandle> {
        self.connection.transaction(|| {
            let attempt = self.new_key()?;
            self.connection.query(
                "UPDATE alfe_turns SET attempt=?3,status='pending',answer=''
                WHERE chat_id=?1 AND turn_id=?2 AND status!='done' AND rowid=(
                  SELECT max(rowid) FROM alfe_turns WHERE chat_id=?1)",
                &[chat, id, &attempt],
            )?;
            self.require_changed()?;
            Ok(ChatTurnHandle {
                chat_id: chat.into(),
                id: id.into(),
                attempt,
            })
        })
    }

    fn require_changed(&self) -> Result<()> {
        if self.connection.query("SELECT changes()", &[])?[0][0] == "1" {
            Ok(())
        } else {
            Err("Этот запрос уже завершён или запущен повторно".into())
        }
    }

    pub fn fail_turn(&self, turn: &ChatTurnHandle, error: &str) -> Result<()> {
        self.connection.transaction(|| {
            self.connection.query(
                "UPDATE alfe_turns SET answer=?4,status='failed',
                updated=CURRENT_TIMESTAMP
                WHERE chat_id=?1 AND turn_id=?2 AND attempt=?3 AND status='pending'",
                &[&turn.chat_id, &turn.id, &turn.attempt, error],
            )?;
            self.require_changed()
        })
    }

    /// Commits the reply and any explicitly named build together. Only the caller
    /// receiving applied=true may publish a character prepared for this attempt.
    pub fn finish_turn(
        &self,
        turn: &ChatTurnHandle,
        answer: &str,
        reports: &str,
        build: Option<(&str, &Character, &Catalog)>,
    ) -> Result<TurnCommit> {
        self.connection.transaction(|| {
            let rows = self.connection.query(
                "SELECT status,attempt,saved_key FROM alfe_turns
                WHERE chat_id=?1 AND turn_id=?2",
                &[&turn.chat_id, &turn.id],
            )?;
            let row = rows.first().ok_or("Сообщение не найдено")?;
            if row[0] == "done" {
                return Ok(TurnCommit {
                    applied: false,
                    saved_key: saved(&row[2]),
                });
            }
            if row[0] != "pending" || row[1] != turn.attempt {
                return Err("Попытка выполнения устарела".into());
            }
            validate_text(answer, "Ответ")?;
            serde_json::from_str::<Vec<serde_json::Value>>(reports).map_err(|e| e.to_string())?;
            let key = build
                .map(|(name, ch, cat)| self.insert_build(name, ch, cat))
                .transpose()?;
            self.connection.query(
                "UPDATE alfe_turns SET status='done',answer=?3,reports=?4,saved_key=?5,
                updated=CURRENT_TIMESTAMP WHERE chat_id=?1 AND turn_id=?2",
                &[
                    &turn.chat_id,
                    &turn.id,
                    answer,
                    reports,
                    key.as_deref().unwrap_or(""),
                ],
            )?;
            Ok(TurnCommit {
                applied: true,
                saved_key: key,
            })
        })
    }

    /// The player supplied a name in the desktop save dialog after this reply.
    pub fn name_turn_build(
        &self,
        turn: &ChatTurnHandle,
        name: &str,
        character: &Character,
        catalog: &Catalog,
    ) -> Result<String> {
        self.connection.transaction(|| {
            let rows = self.connection.query(
                "SELECT saved_key FROM alfe_turns
                WHERE chat_id=?1 AND turn_id=?2 AND attempt=?3 AND status='done'",
                &[&turn.chat_id, &turn.id, &turn.attempt],
            )?;
            let row = rows.first().ok_or("Ответ для сохранения не найден")?;
            if let Some(key) = saved(&row[0]) {
                return Ok(key);
            }
            let key = self.insert_build(name, character, catalog)?;
            self.connection.query(
                "UPDATE alfe_turns SET saved_key=?3 WHERE chat_id=?1 AND turn_id=?2",
                &[&turn.chat_id, &turn.id, &key],
            )?;
            Ok(key)
        })
    }
}
