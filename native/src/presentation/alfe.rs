use super::{model, CalculatorWindow, Screen};
use crate::alfe::{self as runtime, ChatMessage, ProviderConfig, ToolReport, TurnResult};
use crate::{AlfeChatRow, AlfeController, AlfeMessageRow, DialogKind, Dialogs};
use slint::{ComponentHandle, Model, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::{Cell, LazyCell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
use swtor_core::saves::{ChatSummary, ChatTurnHandle, StoredTurn, TurnStatus};
#[cfg(test)]
mod clipboard_tests;
mod quota;
#[cfg(test)]
mod receipt_tests;
mod typing;
use typing::Words;

enum Event {
    Progress(String),
    Finished(Result<TurnResult, String>),
}
enum Submission<'a> {
    Draft,
    Retry,
    Choice { row_id: &'a str, text: &'a str },
}
struct Job {
    turn: ChatTurnHandle,
    russian: bool,
    revision: u64,
    cancel: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
    progress: String,
}

pub(super) struct UndoChange {
    turn: ChatTurnHandle,
    before: swtor_core::Character,
    revision: u64,
    russian: bool,
}

impl Screen {
    fn undo_alfe_change(&mut self, w: &CalculatorWindow, turn_id: &str) -> Result<bool, String> {
        let Some(change) = self
            .alfe_undo
            .as_ref()
            .filter(|change| change.turn.id == turn_id && change.revision == self.revision)
        else {
            return Ok(false);
        };
        if !self
            .store()?
            .turns(&change.turn.chat_id)?
            .iter()
            .any(|turn| turn.id == turn_id && turn.status == TurnStatus::Done)
        {
            self.alfe_undo = None;
            w.global::<AlfeController>().set_undo_id("".into());
            return Ok(false);
        }
        let change = self.alfe_undo.take().unwrap();
        self.publish_character(w, change.before);
        self.agent_save_request
            .take_if(|(turn, _)| turn.id == turn_id);
        let note = if change.russian {
            "Последнее изменение отменено: восстановлено состояние персонажа до этого запроса. Сохранённые билды остались в библиотеке."
        } else {
            "Change undone: the character state from before this request was restored. Saved builds remain in the library."
        };
        self.undo_notes.insert(turn_id.to_owned(), note.into());
        Ok(true)
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct Panel {
    screen: Rc<RefCell<Screen>>,
    selected: Option<String>,
    drafts: HashMap<Option<String>, String>,
    jobs: HashMap<String, Job>,
    rows: Rc<VecModel<AlfeMessageRow>>,
    reveal: Option<(usize, Words)>,
    timer: Timer,
}

fn row(id: &str, role: &str, text: &str, time: &str, pending: bool) -> AlfeMessageRow {
    AlfeMessageRow {
        id: format!("{id}/{role}").into(),
        role: role.into(),
        text: text.into(),
        time: time.into(),
        pending,
        ..Default::default()
    }
}

impl From<ChatSummary> for AlfeChatRow {
    fn from(chat: ChatSummary) -> Self {
        Self {
            id: chat.id.into(),
            title: chat.title.into(),
            preview: chat.preview.into(),
            updated: chat.updated.into(),
        }
    }
}

fn report_label(name: &str, russian: bool) -> &'static str {
    let (ru, en) = match name {
        "read_character" => ("Проверка персонажа", "Checking character"),
        "read_disciplines" => ("Проверка дисциплины", "Checking discipline"),
        "search_catalog" => ("Поиск в каталоге", "Searching catalog"),
        "simulate" | "simulate_requested_build" => (
            "Расчёт на копии персонажа",
            "Simulating on a character copy",
        ),
        "prepare_actions" => ("Подготовка предметов", "Preparing items"),
        "buy_items" | "buy_requested_item" => ("Покупка предметов", "Buying items"),
        "prepare_requested_build" => ("Сборка экипировки", "Assembling equipment"),
        "preview_current_refit" => (
            "Досборка текущего билда",
            "Previewing current build changes",
        ),
        "apply_current_refit" => ("Применение замен", "Applying proposed changes"),
        "analyze_gear" => ("Разбор экипировки", "Analyzing equipped gear"),
        "plan_augments" => ("План апгрейда аугментов", "Planning augment upgrades"),
        "explain_gear" => ("Объяснение расчёта", "Explaining calculated advice"),
        "apply_gear_advice" => ("Применение этапов", "Applying calculated stages"),
        "save_build" => ("Сохранение билда", "Saving build"),
        "clarify" => ("Уточнение запроса", "Clarifying request"),
        _ => ("Проверка результата", "Checking result"),
    };
    if russian {
        ru
    } else {
        en
    }
}

fn action_summary(turn: &StoredTurn, russian: bool) -> Option<String> {
    let reports: Vec<ToolReport> = serde_json::from_str(&turn.reports).ok()?;
    let mut steps = Vec::new();
    for r in reports {
        if r.result.get("error").is_some()
            || matches!(
                r.tool.as_str(),
                "clarify" | "save_build" | "theorycraft_scope"
                    | "build_choices_state" | "build_choices_completed" | "gear_advice_selection"
            )
        {
            continue;
        }
        let label = report_label(&r.tool, russian);
        if !steps.contains(&label) {
            steps.push(label);
        }
    }
    let mut result = steps.join(" · ");
    if let Some(key) = &turn.saved_key {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str(&format!(
            "{} · {key}",
            if russian {
                "Сохранено в библиотеке"
            } else {
                "Saved in library"
            }
        ));
    }
    (!result.is_empty()).then_some(result)
}

fn conversation(turns: &[StoredTurn], latest: &str) -> Result<Vec<ChatMessage>, String> {
    let index = turns
        .iter()
        .position(|t| t.id == latest)
        .ok_or("Сообщение для выполнения не найдено")?;
    let current = &turns[index];
    let mut bytes = current.prompt.len();
    let mut messages = vec![ChatMessage {
        role: "user".into(),
        content: current.prompt.clone(),
    }];
    // Send a bounded recent context, keeping whole question/answer pairs.
    // The full conversation remains visible and available in SQLite.
    for turn in turns[..index]
        .iter()
        .rev()
        .filter(|t| t.status == TurnStatus::Done)
        .take(48)
    {
        // Keep concrete search hits and owned IDs available for follow-up references.
        // Large read-only snapshots can be obtained fresh with read_character.
        let mut reports: Vec<ToolReport> =
            serde_json::from_str(&turn.reports).map_err(|e| e.to_string())?;
        let (prompt, mut content) =
            runtime::scope_history(&turn.prompt, &turn.answer, &mut reports);
        let clarification = runtime::clarification_history_fact(&content, &reports);
        let facts: Vec<_> = reports
            .into_iter()
            .filter_map(|r| {
                let value = match r.tool.as_str() {
                    "search_catalog" => r
                        .result
                        .get("items")?
                        .as_array()?
                        .iter()
                        .take(40)
                        .map(|i| serde_json::json!({"item":i["item"],"name":i["name"]}))
                        .collect::<Vec<_>>()
                        .into(),
                    "prepare_actions"
                    | "buy_items"
                    | "buy_requested_item"
                    | "prepare_requested_build"
                    | "simulate"
                    | "simulate_requested_build" => r.result.get("facts")?.clone(),
                    "preview_current_refit" | "apply_current_refit" => {
                        r.result.get("facts")?.clone()
                    }
                    _ => return None,
                };
                let mut fact = serde_json::json!({"tool":r.tool,"result":value});
                if r.result.get("source").and_then(serde_json::Value::as_str)
                    == Some("confirmed_catalog_alternative")
                {
                    fact["source"] = serde_json::json!("confirmed_catalog_alternative");
                }
                Some(fact)
            })
            .chain(clarification)
            .collect();
        if !facts.is_empty() {
            content.push_str(&format!(
                "\n[Calculator results] {}",
                serde_json::Value::Array(facts)
            ));
        }
        bytes = bytes
            .saturating_add(prompt.len())
            .saturating_add(content.len());
        if bytes > 128 * 1024 {
            break;
        }
        messages.push(ChatMessage {
            role: "assistant".into(),
            content,
        });
        messages.push(ChatMessage {
            role: "user".into(),
            content: prompt,
        });
    }
    messages.reverse();
    Ok(messages)
}

impl Panel {
    fn error_text(&self, error: &str) -> String {
        let screen = self.screen.borrow();
        let turns = self
            .selected
            .as_deref()
            .and_then(|chat| screen.store().ok()?.turns(chat).ok())
            .unwrap_or_default();
        let messages: Vec<_> = turns
            .iter()
            .map(|turn| ChatMessage {
                role: "user".into(),
                content: turn.prompt.clone(),
            })
            .collect();
        let russian = runtime::language::russian(&messages);
        runtime::diagnostics::for_player(error, russian, &screen.catalog)
    }

    fn remember_draft(&mut self, w: &CalculatorWindow) {
        let text = w.global::<AlfeController>().get_draft().to_string();
        if text.is_empty() {
            self.drafts.remove(&self.selected);
        } else {
            self.drafts.insert(self.selected.clone(), text);
        }
    }

    fn select(&mut self, w: &CalculatorWindow, chat: Option<String>) -> Result<(), String> {
        self.remember_draft(w);
        self.show_chat(w, chat)
    }

    fn show_chat(&mut self, w: &CalculatorWindow, chat: Option<String>) -> Result<(), String> {
        self.selected = chat;
        self.reveal = None;
        let view = w.global::<AlfeController>();
        view.set_draft(
            self.drafts
                .get(&self.selected)
                .cloned()
                .unwrap_or_default()
                .into(),
        );
        self.render(w, None)?;
        view.set_scroll_generation(view.get_scroll_generation().wrapping_add(1));
        Ok(())
    }

    fn refresh_chat_list(&self, w: &CalculatorWindow) -> Result<(), String> {
        let chats = self.screen.borrow().store()?.chats()?;
        w.global::<AlfeController>()
            .set_chats(model(chats.into_iter().map(AlfeChatRow::from).collect()));
        Ok(())
    }

    fn delete_chat(&mut self, w: &CalculatorWindow, id: &str) -> Result<(), String> {
        {
            let mut screen = self.screen.borrow_mut();
            screen.store()?.delete_chat(id)?;
            screen
                .agent_save_request
                .take_if(|(turn, _)| turn.chat_id == id);
            if screen
                .alfe_undo
                .as_ref()
                .is_some_and(|change| change.turn.chat_id == id)
            {
                screen.alfe_undo = None;
                w.global::<AlfeController>().set_undo_id("".into());
            }
        }
        // Only the UI thread applies a job's result. Dropping the job here
        // cancels the worker and discards any reply already queued for this chat.
        self.jobs.remove(id);
        let deleted = Some(id.to_owned());
        self.drafts.remove(&deleted);
        w.global::<Dialogs>().invoke_close();
        if self.selected == deleted {
            self.show_chat(w, None)
        } else {
            self.refresh_chat_list(w)
        }
    }

    fn render(&mut self, w: &CalculatorWindow, animate: Option<&str>) -> Result<(), String> {
        let view = w.global::<AlfeController>();
        let screen = self.screen.borrow();
        let db = screen.store()?;
        let chats = db.chats()?;
        let id = self.selected.as_deref().unwrap_or_default();
        view.set_title(
            chats
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.title.as_str())
                .unwrap_or_default()
                .into(),
        );
        view.set_selected_id(id.into());
        view.set_chats(model(chats.into_iter().map(AlfeChatRow::from).collect()));
        let turns = db.turns(id)?;
        let active = self.jobs.get(id);
        view.set_pending(active.is_some());
        view.set_retryable(false);
        view.set_status("".into());
        let mut rows = Vec::new();
        let mut language_history = Vec::new();
        self.reveal = None;
        for (index, turn) in turns.iter().enumerate() {
            language_history.push(ChatMessage {
                role: "user".into(),
                content: turn.prompt.clone(),
            });
            let russian = runtime::language::russian(&language_history);
            rows.push(row(&turn.id, "user", &turn.prompt, &turn.created, false));
            match turn.status {
                TurnStatus::Done => {
                    if let Some(label) = action_summary(turn, russian) {
                        rows.push(row(&turn.id, "tool", &label, &turn.updated, false));
                    }
                    let mut answer = row(&turn.id, "assistant", &turn.answer, &turn.updated, false);
                    if let Some(note) = screen.undo_notes.get(&turn.id) {
                        answer.text = format!("{}\n\n{note}", turn.answer).into();
                    }
                    let options = turn.reply_options();
                    if !options.is_empty() {
                        answer.choices_active = active.is_none() && index + 1 == turns.len();
                        answer.options = model(options.into_iter().map(Into::into).collect());
                    }
                    if animate == Some(&turn.id)
                        && index + 1 == turns.len()
                        && !screen.undo_notes.contains_key(&turn.id)
                    {
                        let mut words = Words::new(&turn.answer);
                        answer.text = words.advance().into();
                        if !words.done() {
                            self.reveal = Some((rows.len(), words));
                        }
                    }
                    rows.push(answer);
                }
                TurnStatus::Pending if active.is_some_and(|job| job.turn.id == turn.id) => {
                    rows.push(row(&turn.id, "tool", &active.unwrap().progress, "", true));
                }
                _ => {
                    let error = if turn.status == TurnStatus::Pending {
                        "Приложение было закрыто до завершения запроса."
                    } else {
                        turn.answer.as_str()
                    };
                    let error = runtime::diagnostics::for_player(error, russian, &screen.catalog);
                    rows.push(row(&turn.id, "error", &error, &turn.updated, false));
                    if index + 1 == turns.len() {
                        view.set_status(
                            if russian {
                                "Можно повторить запрос с текущим состоянием персонажа."
                            } else {
                                "You can retry with the current character state."
                            }
                            .into(),
                        );
                        view.set_retryable(true);
                    }
                }
            }
        }
        self.rows = Rc::new(VecModel::from(rows));
        view.set_messages(self.rows.clone().into());
        view.set_revealing(self.reveal.is_some());
        Ok(())
    }

    fn start(&mut self, w: &CalculatorWindow, submission: Submission<'_>) -> Result<(), String> {
        if self
            .selected
            .as_ref()
            .is_some_and(|id| self.jobs.contains_key(id))
        {
            return Ok(());
        }
        let view = w.global::<AlfeController>();
        let clear_draft = matches!(submission, Submission::Draft);
        let screen = self.screen.borrow();
        let db = screen.store()?;
        let (turn, prompt) = match submission {
            Submission::Draft => {
                let draft = view.get_draft();
                if draft.trim().is_empty() {
                    return Ok(());
                }
                (
                    db.begin_turn(self.selected.as_deref(), &draft)?,
                    draft.to_string(),
                )
            }
            Submission::Retry => {
                let chat = self.selected.as_deref().ok_or("Сначала выбери чат")?;
                let last = db.turns(chat)?.pop().ok_or("История чата пуста")?;
                (db.retry_turn(chat, &last.id)?, last.prompt)
            }
            Submission::Choice { row_id, text } => {
                let (Some(chat), Some(question)) =
                    (self.selected.as_deref(), row_id.strip_suffix("/assistant"))
                else {
                    return Ok(());
                };
                if !view.get_opened() {
                    return Ok(());
                }
                let Some(turn) = db.begin_choice(chat, question, text)? else {
                    drop(screen);
                    return self.render(w, None);
                };
                (turn, text.to_owned())
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (send, events) = mpsc::channel();
        let worker_cancel = cancel.clone();
        let character = screen.character.clone();
        let catalog = screen.catalog.clone();
        let mut russian = runtime::language::russian(&[ChatMessage {
            role: "user".into(),
            content: prompt,
        }]);
        let setup = db
            .turns(&turn.chat_id)
            .and_then(|turns| {
                Ok((
                    conversation(&turns, &turn.id)?,
                    runtime::pending_refit(&turns, &turn.id),
                    runtime::BuildContext::restore(&turns, &turn.id),
                ))
            })
            .and_then(|(messages, offer, build_context)| {
                russian = runtime::language::russian(&messages);
                std::thread::Builder::new()
                    .name("Alfe".into())
                    .spawn(move || {
                        let legacy_choice = if offer.is_some() || !build_context.has_advice() {
                            runtime::refit_choice(
                            offer.as_ref(),
                            &catalog,
                            &character,
                            &messages,
                            &worker_cancel,
                            )
                        } else { None };
                        let result = legacy_choice.unwrap_or_else(|| {
                            ProviderConfig::from_env().and_then(|config| {
                                runtime::run_with_context(
                                    &config,
                                    &catalog,
                                    &character,
                                    &messages,
                                    &build_context,
                                    &worker_cancel,
                                    |event| {
                                        let _ = send.send(Event::Progress(event.label()));
                                    },
                                )
                            })
                        });
                        let _ = send.send(Event::Finished(result));
                    })
                    .map_err(|e| format!("Не удалось запустить Alfe. {e}"))
            });
        if let Err(message) = setup {
            let message = runtime::diagnostics::for_player(&message, russian, &screen.catalog);
            db.fail_turn(&turn, &message)?;
        } else {
            self.jobs.insert(
                turn.chat_id.clone(),
                Job {
                    turn: turn.clone(),
                    russian,
                    revision: screen.revision,
                    cancel,
                    events,
                    progress: if russian {
                        "Готовлю запрос…"
                    } else {
                        "Preparing request…"
                    }
                    .into(),
                },
            );
        }
        drop(screen);
        if clear_draft {
            self.drafts.remove(&self.selected);
            view.set_draft("".into());
        }
        self.selected = Some(turn.chat_id);
        self.render(w, None)?;
        view.set_scroll_generation(view.get_scroll_generation().wrapping_add(1));
        Ok(())
    }

    fn stop(&mut self, w: &CalculatorWindow) -> Result<(), String> {
        let Some(id) = &self.selected else {
            return Ok(());
        };
        if let Some(job) = self.jobs.remove(id) {
            job.cancel.store(true, Ordering::Release);
            self.screen.borrow().store()?.fail_turn(
                &job.turn,
                if job.russian {
                    "Запрос остановлен."
                } else {
                    "Request stopped. No changes were applied."
                },
            )?;
            self.render(w, None)?;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        w: &CalculatorWindow,
        job: Job,
        result: Result<TurnResult, String>,
    ) -> Result<(), String> {
        if w.global::<AlfeController>().get_opened() {
            w.global::<AlfeController>().invoke_refresh_quota();
        }
        let mut screen = self.screen.borrow_mut();
        let visible = w.global::<AlfeController>().get_opened()
            && self.selected.as_ref() == Some(&job.turn.chat_id);
        let outcome = result.and_then(|reply| commit_reply(&mut screen, w, &job, reply, visible));
        let success = outcome.is_ok();
        if let Err(error) = outcome {
            let error = runtime::diagnostics::for_player(&error, job.russian, &screen.catalog);
            screen.store()?.fail_turn(&job.turn, &error)?;
        }
        drop(screen);
        if visible {
            self.render(w, success.then_some(job.turn.id.as_str()))?;
        } else if w.global::<AlfeController>().get_opened() {
            // Only the sidebar changed. Keep reading position, draft and ongoing
            // reveal in the currently selected chat.
            self.refresh_chat_list(w)?;
        }
        Ok(())
    }

    fn reveal_words(&mut self, w: &CalculatorWindow, all: bool) {
        if let Some((index, words)) = &mut self.reveal {
            if let Some(mut item) = self.rows.row_data(*index) {
                item.text = if all {
                    words.text.as_str()
                } else {
                    words.advance()
                }
                .into();
                self.rows.set_row_data(*index, item);
            }
            if all || words.done() {
                self.reveal = None;
                w.global::<AlfeController>().set_revealing(false);
            }
        }
    }

    fn tick(&mut self, w: &CalculatorWindow) {
        let mut done = Vec::new();
        for (chat, job) in &mut self.jobs {
            loop {
                match job.events.try_recv() {
                    Ok(Event::Progress(label)) => {
                        job.progress = label
                            .strip_prefix("Alfe: ")
                            .filter(|s| !s.contains(' '))
                            .map(|name| report_label(name, job.russian))
                            .unwrap_or(&label)
                            .into();
                        if self.selected.as_ref() == Some(chat) {
                            let index = self.rows.row_count().saturating_sub(1);
                            if let Some(mut item) = self.rows.row_data(index).filter(|r| r.pending)
                            {
                                item.text = job.progress.as_str().into();
                                self.rows.set_row_data(index, item);
                            }
                        }
                    }
                    Ok(Event::Finished(result)) => {
                        done.push((chat.clone(), result));
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done.push((
                            chat.clone(),
                            Err(if job.russian {
                                "Выполнение запроса прервалось."
                            } else {
                                "The request was interrupted."
                            }
                            .into()),
                        ));
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        for (chat, result) in done {
            if let Some(job) = self.jobs.remove(&chat) {
                if let Err(e) = self.finish(w, job, result) {
                    w.global::<AlfeController>()
                        .set_status(self.error_text(&e).into());
                }
            }
        }
        self.reveal_words(w, false);
        if self.jobs.is_empty() && self.reveal.is_none() {
            self.timer.stop();
        }
    }
}

fn commit_reply(
    screen: &mut Screen,
    w: &CalculatorWindow,
    job: &Job,
    reply: TurnResult,
    visible: bool,
) -> Result<(), String> {
    let affects_character =
        reply.character.is_some() || reply.save_name.is_some() || reply.ask_save_name;
    if affects_character && screen.revision != job.revision {
        return Err(if job.russian {
            "Персонаж изменился, пока выполнялся запрос. Повтори запрос с текущей экипировкой."
        } else {
            "The character changed while the request was running. Retry with the current equipment."
        }
        .into());
    }
    let subject = reply.character.as_ref().unwrap_or(&screen.character);
    let build = reply
        .save_name
        .as_deref()
        .map(|name| (name, subject, &screen.catalog));
    let mut answer = reply.text;
    let show_save =
        reply.ask_save_name && visible && w.global::<Dialogs>().get_kind() == DialogKind::None;
    if reply.ask_save_name && !show_save {
        answer.push_str(
            if job.russian { "\nНапиши «сохрани текущий билд под именем …» или нажми «Сохранить билд» на главном экране." } else { "\nAsk to save the current build with a name, or use the save button on the main screen." },
        );
    }
    // Runtime reports describe successful preparation, while character presence
    // confirms that this turn actually offers a mutation for publication. Neither
    // model prose nor requested arguments are evidence that an assembly ran.
    let assembled = reply.character.is_some()
        && reply.reports.iter().any(|report| {
            matches!(
                report.tool.as_str(),
                "prepare_requested_build" | "prepare_actions"
            ) && report.result.get("error").is_none()
                && report
                    .result
                    .get("simulation")
                    .and_then(serde_json::Value::as_bool)
                    == Some(false)
                && report
                    .result
                    .get("facts")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|facts| facts.iter().any(|fact| fact["action"] == "assemble"))
        });
    if assembled {
        answer.push_str(if job.russian {
            "\n\nБилд применён в калькуляторе."
        } else {
            "\n\nBuild applied in the calculator."
        });
    }
    let refitted = reply.character.is_some()
        && reply.reports.iter().any(|report| {
            matches!(report.tool.as_str(), "apply_current_refit" | "apply_gear_advice")
                && report.result.get("error").is_none()
                && report
                    .result
                    .get("simulation")
                    .and_then(serde_json::Value::as_bool)
                    == Some(false)
                && report
                    .result
                    .get("facts")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|facts| facts.iter().any(|fact| fact["action"] == "refit" || fact["action"] == "gear_advice"))
        });
    if refitted {
        answer.push_str(if job.russian {
            "\n\nПредложенные замены применены в калькуляторе."
        } else {
            "\n\nThe proposed changes were applied in the calculator."
        });
    }
    let reports = serde_json::to_string(&reply.reports).map_err(|e| e.to_string())?;
    // Persist the receipt with the answer, so restart/render cannot infer it for
    // old turns. A failed/stale/duplicate transaction never reaches publication.
    // No fallible work separates an applied commit from publishing the character.
    let commit = screen
        .store()?
        .finish_turn(&job.turn, &answer, &reports, build)?;
    if !commit.applied {
        return Ok(());
    }
    if show_save {
        screen.agent_save_request = Some((job.turn.clone(), subject.clone()));
        w.global::<Dialogs>()
            .invoke_open(DialogKind::Save, "".into(), job.turn.id.as_str().into());
    }
    if let Some(character) = reply.character {
        if character != screen.character {
            let before = screen.character.clone();
            screen.publish_character(w, character);
            screen.alfe_undo = Some(UndoChange {
                turn: job.turn.clone(),
                before,
                revision: screen.revision,
                russian: job.russian,
            });
            w.global::<AlfeController>()
                .set_undo_id(format!("{}/assistant", job.turn.id).into());
        }
    }
    if commit.saved_key.is_some() && w.get_page() == crate::Page::Builds {
        screen.list_builds(w);
    }
    Ok(())
}

fn dispatch(
    panel: &Rc<RefCell<Panel>>,
    w: &CalculatorWindow,
    action: impl FnOnce(&mut Panel, &CalculatorWindow) -> Result<(), String>,
) {
    let mut state = panel.borrow_mut();
    if let Err(error) = action(&mut state, w) {
        w.global::<AlfeController>()
            .set_status(state.error_text(&error).into());
    }
    if !state.timer.running() && (!state.jobs.is_empty() || state.reveal.is_some()) {
        let weak = w.as_weak();
        let owner = Rc::downgrade(panel);
        state
            .timer
            .start(TimerMode::Repeated, Duration::from_millis(40), move || {
                if let (Some(panel), Some(w)) = (owner.upgrade(), weak.upgrade()) {
                    panel.borrow_mut().tick(&w);
                }
            });
    }
}

fn build_suggestion_picker() -> impl Fn() -> SharedString {
    let suggestions = LazyCell::new(|| {
        swtor_core::alfe::profiles()
            .iter()
            .flat_map(|profile| profile.name.split('/'))
            .map(|name| SharedString::from(format!("Собери билд для {name}")))
            .collect::<Vec<_>>()
    });
    let previous = Cell::new(None);
    move || {
        let count = suggestions.len();
        if count == 0 {
            return SharedString::default();
        }
        let index = match previous.get() {
            Some(last) if count > 1 => (last + fastrand::usize(1..count)) % count,
            _ => fastrand::usize(..count),
        };
        previous.set(Some(index));
        suggestions[index].clone()
    }
}

pub(super) fn attach(w: &CalculatorWindow, screen: Rc<RefCell<Screen>>) {
    let panel = Rc::new(RefCell::new(Panel {
        screen,
        selected: None,
        drafts: HashMap::new(),
        jobs: HashMap::new(),
        rows: Rc::new(VecModel::default()),
        reveal: None,
        timer: Timer::default(),
    }));
    let view = w.global::<AlfeController>();
    quota::attach(w);
    view.on_pick_build_suggestion(build_suggestion_picker());
    let bind = |f: fn(&mut Panel, &CalculatorWindow) -> Result<(), String>| {
        let panel = panel.clone();
        let weak = w.as_weak();
        move || {
            if let Some(w) = weak.upgrade() {
                dispatch(&panel, &w, f);
            }
        }
    };
    view.on_open(bind(|p, w| {
        w.global::<AlfeController>().set_opened(true);
        w.global::<AlfeController>().invoke_refresh_quota();
        p.render(w, None)
    }));
    view.on_close(bind(|p, w| {
        p.remember_draft(w);
        p.reveal_words(w, true);
        w.global::<AlfeController>().set_opened(false);
        Ok(())
    }));
    view.on_new_chat(bind(|p, w| p.select(w, None)));
    view.on_send(bind(|p, w| p.start(w, Submission::Draft)));
    view.on_retry(bind(|p, w| p.start(w, Submission::Retry)));
    let owner = panel.clone();
    let weak = w.as_weak();
    view.on_undo_change(move |id| {
        if let Some(w) = weak.upgrade() {
            dispatch(&owner, &w, |p, w| {
                let view = w.global::<AlfeController>();
                if !view.get_opened()
                    || view.get_pending()
                    || view.get_revealing()
                    || view.get_undo_id() != id
                {
                    return Ok(());
                }
                let Some(turn_id) = id.strip_suffix("/assistant") else {
                    return Ok(());
                };
                let origin_visible = p.screen.borrow().alfe_undo.as_ref().is_some_and(|change| {
                    p.selected.as_deref() == Some(change.turn.chat_id.as_str())
                });
                let changed =
                    origin_visible && p.screen.borrow_mut().undo_alfe_change(w, turn_id)?;
                if changed {
                    p.render(w, None)?;
                }
                Ok(())
            });
        }
    });
    let owner = panel.clone();
    let weak = w.as_weak();
    view.on_choose_reply(move |id, text| {
        if let Some(w) = weak.upgrade() {
            dispatch(&owner, &w, |p, w| {
                p.start(
                    w,
                    Submission::Choice {
                        row_id: id.as_str(),
                        text: text.as_str(),
                    },
                )
            });
        }
    });
    view.on_stop(bind(Panel::stop));
    view.on_reveal_all(bind(|p, w| {
        p.reveal_words(w, true);
        Ok(())
    }));
    let owner = panel.clone();
    let weak = w.as_weak();
    w.global::<Dialogs>().on_confirm_chat_deletion(move |id| {
        let Some(w) = weak.upgrade() else { return };
        let dialog = w.global::<Dialogs>();
        if dialog.get_kind() != DialogKind::DeleteChat || dialog.get_value() != id {
            return;
        }
        if let Err(message) = owner.borrow_mut().delete_chat(&w, id.as_str()) {
            if dialog.get_kind() == DialogKind::DeleteChat {
                dialog.set_error(message.into());
            } else {
                w.global::<AlfeController>().set_status(message.into());
            }
        }
    });
    let weak = w.as_weak();
    view.on_select_chat(move |id| {
        if let Some(w) = weak.upgrade() {
            let result = panel.borrow_mut().select(&w, Some(id.to_string()));
            if let Err(e) = result {
                w.global::<AlfeController>()
                    .set_status(panel.borrow().error_text(&e).into());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads the fixed gateway's quota for this approved PC without sending a model request"]
    fn live_gateway_quota_indicator() {
        let value = runtime::fetch_quota()
            .expect("authenticated quota read")
            .expect("hosted mode");
        let (balance, reset) = quota::labels(&value);
        assert!(balance.contains('%'));
        assert_eq!(reset.is_empty(), value.resets_in == 0);
        println!("{balance} ({}/{}), {reset}", value.remaining, value.limit);
    }

    #[test]
    fn quota_labels_keep_small_balances_visible_and_round_reset_time_up() {
        for (remaining, seconds, balance, reset) in [
            (60000, 0, "Лимит Alfe · 100%", ""),
            (45000, 10800, "Лимит Alfe · 75%", "Сброс через 3 ч"),
            (1, 3599, "Лимит Alfe · <1%", "Сброс через 1 ч"),
            (0, 3601, "Лимит Alfe · 0%", "Сброс через 1 ч 1 мин"),
            (0, 1, "Лимит Alfe · 0%", "Сброс через 1 мин"),
        ] {
            let value = runtime::Quota {
                limit: 60000,
                remaining,
                resets_in: seconds,
            };
            assert_eq!(
                quota::labels(&value),
                (balance.to_owned(), reset.to_owned())
            );
        }
    }

    #[test]
    fn build_suggestions_cover_both_factions_and_resolve_to_their_profiles() {
        use std::collections::BTreeSet;

        let mut expected = BTreeSet::new();
        for profile in swtor_core::alfe::profiles() {
            for name in profile.name.split('/') {
                let prompt = format!("Собери билд для {name}");
                let resolved = swtor_core::alfe::resolve_discipline(&prompt).expect(&prompt);
                assert_eq!(resolved.name, profile.name, "{prompt}");
                expected.insert(prompt);
            }
        }
        fastrand::seed(43);
        let pick = build_suggestion_picker();
        let sampled: BTreeSet<_> = (0..expected.len() * 40)
            .map(|_| pick().to_string())
            .collect();
        assert_eq!(sampled, expected);
    }

    fn turn(n: usize, status: TurnStatus) -> StoredTurn {
        StoredTurn {
            id: n.to_string(),
            prompt: format!("question {n}"),
            answer: format!("reply {n}"),
            status,
            reports: "[]".into(),
            created: String::new(),
            updated: String::new(),
            saved_key: None,
        }
    }

    #[test]
    fn build_choices_show_only_actions_taken_for_the_player() {
        let mut stored = turn(0, TurnStatus::Done);
        stored.reports = serde_json::json!([
            {"tool":"clarify","arguments":{},"result":{}},
            {"tool":"build_choices_state","arguments":{},"result":{}}
        ])
        .to_string();
        assert!(action_summary(&stored, true).is_none());
        stored.reports = serde_json::json!([
            {"tool":"prepare_requested_build","arguments":{},"result":{}},
            {"tool":"build_choices_completed","arguments":{},"result":{}}
        ])
        .to_string();
        assert_eq!(
            action_summary(&stored, true).as_deref(),
            Some("Сборка экипировки")
        );
    }

    #[test]
    fn resumed_context_ends_with_the_request_and_keeps_complete_recent_pairs() {
        let mut history: Vec<_> = (0..60).map(|i| turn(i, TurnStatus::Done)).collect();
        history.push(turn(60, TurnStatus::Failed));
        history.push(turn(61, TurnStatus::Pending));
        let context = conversation(&history, "61").unwrap();
        assert_eq!(context.len(), 97);
        assert_eq!(context[0].content, "question 12");
        assert_eq!(context[context.len() - 2].content, "reply 59");
        assert_eq!(context.last().unwrap().content, "question 61");
        assert!(!context.iter().any(|m| m.content == "question 60"));
    }

    #[test]
    fn a_mixed_question_reopens_with_clickable_choices_and_only_the_supported_order() {
        let mut asked = turn(0, TurnStatus::Done);
        let supported = "Помоги выбрать экипировку";
        let question = "Рейд или соло?";
        let note = "Для расчёта DPS нужна модель боя.";
        asked.prompt = format!("{supported} и рассчитай DPS.");
        asked.answer = format!("{question}\n\n{note}");
        let options = serde_json::json!(["Рейд", "Соло"]);
        asked.reports = serde_json::json!([
            {"tool":"clarify","arguments":{},"result":{"question":asked.answer,"options":options}},
            {"tool":"theorycraft_scope","arguments":{"request":supported},"result":{"note":note}}
        ])
        .to_string();
        assert_eq!(asked.reply_options(), ["Рейд", "Соло"]);
        assert!(action_summary(&asked, true).is_none());
        let mut chosen = turn(1, TurnStatus::Pending);
        chosen.prompt = "Рейд".into();
        let context = conversation(&[asked, chosen], "1").unwrap();
        assert_eq!(context[0].content, supported);
        let (visible, facts) = context[1]
            .content
            .split_once("\n[Calculator results] ")
            .unwrap();
        let facts: serde_json::Value = serde_json::from_str(facts).unwrap();
        assert_eq!(visible, question);
        assert_eq!(facts[0]["result"]["question"], question);
        assert_eq!(facts[0]["result"]["options"], options);
        assert_eq!(context[2].content, "Рейд");
    }

    #[test]
    fn resumed_context_keeps_model_reply_options_for_freeform_questions() {
        let mut asked = turn(0, TurnStatus::Done);
        asked.prompt = "Собери билд на мерка без аугментов".into();
        asked.answer = "Рейд или соло?".into();
        asked.reports = serde_json::json!([{"tool":"clarify","arguments":{
            "question":asked.answer,"options":["Для рейда","Для соло"]
        },"result":{"question":asked.answer,"options":["Для рейда","Для соло"]}}])
        .to_string();
        let mut chosen = turn(1, TurnStatus::Pending);
        chosen.prompt = "Для рейда".into();
        let context = conversation(&[asked, chosen], "1").unwrap();
        let (question, raw_facts) = context[1]
            .content
            .split_once("\n[Calculator results] ")
            .unwrap();
        assert_eq!(question, "Рейд или соло?");
        let facts: serde_json::Value = serde_json::from_str(raw_facts).unwrap();
        assert_eq!(facts[0]["tool"], "clarify");
        assert_eq!(
            facts[0]["result"]["options"],
            serde_json::json!(["Для рейда", "Для соло"])
        );
        assert_eq!(context[2].content, "Для рейда");
    }

    #[test]
    fn followups_retain_real_item_ids_without_inserting_system_messages() {
        let mut result = turn(0, TurnStatus::Done);
        result.reports = serde_json::json!([
            {"tool":"search_catalog", "arguments":{}, "result":{"items":[{"item":41,"name":"Реликвия"}]}},
            {"tool":"buy_requested_item", "arguments":{"item":41,"quantity":1}, "result":{"facts":[{"item":41,"ids":[123456]}]}}
        ]).to_string();
        assert!(action_summary(&result, true)
            .unwrap()
            .contains("Покупка предметов"));
        let context = conversation(&[result, turn(1, TurnStatus::Pending)], "1").unwrap();
        assert_eq!(context[1].role, "assistant");
        assert!(context[1].content.contains("Реликвия") && context[1].content.contains("41"));
        assert!(context[1].content.contains("123456"));
        assert_eq!(context[2].role, "user");
    }

    #[test]
    fn resumed_job_language_uses_user_history_when_the_latest_prompt_is_a_title() {
        for (prompt, answer, russian) in [
            (
                "build my character",
                "Какую дисциплину использовать?",
                false,
            ),
            (
                "собери билд на ассассина",
                "Which discipline should I use?",
                true,
            ),
        ] {
            let mut first = turn(0, TurnStatus::Done);
            first.prompt = prompt.into();
            first.answer = answer.into();
            let mut latest = turn(1, TurnStatus::Pending);
            latest.prompt = "Darkness".into();
            let context = conversation(&[first, latest], "1").unwrap();
            assert_eq!(runtime::language::russian(&context), russian);
        }
    }

    #[test]
    fn chat_action_rows_use_the_turn_language_and_keep_the_saved_key() {
        let mut result = turn(0, TurnStatus::Done);
        result.reports = serde_json::json!([
            {"tool":"buy_requested_item", "arguments":{}, "result":{"facts":[]}}
        ])
        .to_string();
        result.saved_key = Some("Darkness 344".into());
        assert_eq!(
            action_summary(&result, false).unwrap(),
            "Buying items\nSaved in library · Darkness 344"
        );
        assert_eq!(
            action_summary(&result, true).unwrap(),
            "Покупка предметов\nСохранено в библиотеке · Darkness 344"
        );
    }
}
