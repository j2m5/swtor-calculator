//! Player-facing diagnostics in the language of the active chat turn.
use super::{game_tools, installed_augment_counts, installed_augments_summary, ratings, ChatMessage};
use swtor_core::{Catalog, Character};

pub(super) fn augment_install_failure(
    error: &str,
    scope: &game_tools::Scope,
    conversation: &[ChatMessage],
    catalog: &Catalog,
    character: &Character,
) -> Option<String> {
    if !(error.starts_with("Stale or ambiguous owned item ID ")
        || error == "Modification is not in inventory")
        || scope.allowed.len() != 1
        || !scope.allowed.contains("install")
        || scope.save
    {
        return None;
    }
    let order = game_tools::request_text(conversation);
    if !order.split(|c: char| !c.is_alphanumeric()).any(ratings::augment)
        || character.inventory.iter().flatten().any(|owned| {
            catalog.items.get(owned.item).is_some_and(|item| item.category == "augment")
        })
    {
        return None;
    }
    let installed = installed_augments_summary(&installed_augment_counts(catalog, character), scope.russian);
    Some(if scope.russian {
        format!("В сумке нет свободных аугментов для установки. {installed} Все чаты используют персонажа с главного экрана.")
    } else {
        format!("There are no loose augments in your inventory to install. {installed} All chats use the character on the main screen.")
    })
}

pub(super) fn missed_floor(error: &str, russian: bool) -> Option<String> {
    let (reason, values) = error.split_once(" (").unwrap_or((error, ""));
    let (message, hint) = match (reason, russian) {
        ("Requested accuracy floor is unreachable with a complete compatible build", true) => (
            "С указанными ограничениями полный билд не набирает нужную точность",
            "Можно изменить выбор стима или аугментов.",
        ),
        ("Requested accuracy floor is unreachable with a complete compatible build", false) => (
            "The full build cannot reach the accuracy minimum with these constraints",
            "You can change the stim or augments.",
        ),
        ("Requested alacrity floor is unreachable with a complete compatible build", true) => (
            "С указанными ограничениями полный билд не набирает нужную алакрити",
            "Можно изменить подбор экипировки, аугментов или гильдбафа.",
        ),
        ("Requested alacrity floor is unreachable with a complete compatible build", false) => (
            "The full build cannot reach the alacrity minimum with these constraints",
            "You can change the equipment, augments or guild bonus.",
        ),
        _ => return None,
    };
    let measured = values.strip_suffix(')').and_then(|v| v.split_once(" / "));
    Some(match measured {
        Some((actual, target)) if russian => format!(
            "{message} ({} из {}). {hint}",
            actual.replace('.', ","),
            target.replace('.', ",")
        ),
        Some((actual, target)) => format!("{message} ({actual} of {target}). {hint}"),
        None => format!("{message}. {hint}"),
    })
}

pub(crate) fn for_player(error: &str, russian: bool, catalog: &swtor_core::Catalog) -> String {
    let text = error.trim();
    if let Some(message) = missed_floor(text, russian) {
        return message;
    }
    if let Some(rating) = text.strip_prefix("augment: No compatible item at requested rating ")
        .and_then(|value| value.parse::<u32>().ok())
    {
        let ratings: std::collections::BTreeSet<_> = catalog.items.iter()
            .filter(|item| item.category == "augment")
            .map(|item| item.rating)
            .collect();
        let available = ratings.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        return if russian {
            format!("Для этой сборки нет подходящего аугмента рейтинга {rating}. В каталоге есть аугменты следующих рейтингов — {available}.")
        } else {
            format!("This build has no compatible augment at rating {rating}. The catalog includes augment ratings {available}.")
        };
    }
    let lower = text.to_lowercase();
    let choose = |ru: &str, en: &str| {
        if russian {
            ru.to_owned()
        } else {
            en.to_owned()
        }
    };
    for (raw, ru, en) in [
        ("AI service HTTP 429 (42901)", "Лимит Alfe для этого ПК исчерпан. Время до сброса указано вверху чата.", "The Alfe allowance for this PC is used up. The time until reset is shown at the top of the chat."),
        ("AI service HTTP 429 (42902)", "Для этого запроса осталось слишком мало лимита Alfe. Отправь более короткий запрос в новом чате или дождись сброса.", "This request exceeds your remaining Alfe allowance. Send a shorter request in a new chat or wait for the reset."),
        ("AI service HTTP 429 (42903)", "Часть лимита Alfe занята. Дождись завершения другого запроса и повтори.", "Part of your Alfe allowance is reserved. Wait for the other request to finish and try again."),
    ] {
        if text == raw || text == ru || text == en {
            return choose(ru, en);
        }
    }
    for marker in [
        "AI service device_pending ",
        "Approval code: ",
        "Код подтверждения: ",
    ] {
        if let Some((_, tail)) = text.split_once(marker) {
            let code = tail
                .split(|c: char| !c.is_ascii_hexdigit())
                .next()
                .unwrap_or_default();
            if code.len() == 24
                && code
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            {
                return choose(
                    &format!("Устройство ожидает подтверждения доступа. Код подтверждения: {code}. Передай этот код администратору сервиса и повтори запрос после подтверждения."),
                    &format!("This device is waiting for approval. Approval code: {code}. Send this code to the service administrator, then retry after approval."),
                );
            }
        }
    }
    let http_code = lower
        .split_once("http ")
        .map(|(_, tail)| tail)
        .and_then(|tail| tail.get(..3))
        .filter(|code| code.bytes().all(|c| c.is_ascii_digit()));
    // Older chats can contain a localized service error instead of the raw transport diagnostic.
    let local_server =
        lower.contains("local model server") || lower.contains("локальный сервер модели");
    let previous_reason = text.split_once(' ').map(|(_, reason)| reason);
    let known_reason = matches!(
        previous_reason,
        Some(
            "missing AI_API_KEY"
                | "invalid AI_API_KEY"
                | "invalid .env"
                | "unreadable .env"
                | "network error"
                | "transport unavailable"
                | "request timed out"
                | "invalid response"
                | "AI_API_KEY belongs to another service"
        )
    );
    if text.starts_with("AI service ")
        || (http_code.is_some() && !local_server)
        || known_reason
        || text.contains("model configuration")
    {
        return match http_code {
            Some("429") if text.split(|c: char| !c.is_ascii_digit()).any(|code| code == "1305") =>
                choose("Сервис временно перегружен (HTTP 429, код 1305). Повтори запрос чуть позже.",
                    "The service is temporarily overloaded (HTTP 429, code 1305). Retry shortly."),
            Some("401") => choose("Сервис отклонил авторизацию (HTTP 401). Повтори запрос позже или обратись к администратору сервиса.",
                "Service authorization was rejected (HTTP 401). Retry later or contact the service administrator."),
            Some("402") => choose("Сервис временно недоступен (HTTP 402). Обратись к администратору сервиса.",
                "The service is temporarily unavailable (HTTP 402). Contact the service administrator."),
            Some("403") => choose("Сервис запретил доступ (HTTP 403). Обратись к администратору сервиса.",
                "The service denied access (HTTP 403). Contact the service administrator."),
            Some("429") => choose("Достигнут лимит запросов (HTTP 429). Попробуй позже.",
                "The request limit was reached (HTTP 429). Try again later."),
            Some("503") =>
                choose("Сервис временно перегружен (HTTP 503). Повтори запрос чуть позже.",
                    "The service is temporarily overloaded (HTTP 503). Retry shortly."),
            Some(code) => choose(&format!("Сервис вернул HTTP {code}. Повтори запрос позже."),
                &format!("The service returned HTTP {code}. Try again later.")),
            None if text.contains("AI_") || text.ends_with(".env") || text.contains("model configuration") => choose(
                "Не удалось подключиться к сервису. Повтори запрос позже или обратись к администратору сервиса.",
                "Could not connect to the service. Retry later or contact the service administrator."),
            None if lower.contains("timed out") || lower.contains("вовремя") =>
                choose("Сервис не ответил вовремя. Повтори запрос.", "The service did not respond in time. Retry the request."),
            None if lower.contains("network error") || lower.contains("transport unavailable")
                || lower.contains("соединение") || lower.contains("could not connect") =>
                choose("Не удалось подключиться к сервису. Проверь подключение к интернету.",
                    "Could not reach the service. Check your internet connection."),
            None => choose("Сервис вернул некорректный ответ. Повтори запрос.", "Could not read the service response. Retry the request."),
        };
    }
    if let Some(code) = http_code.filter(|_| local_server) {
        return if russian {
            format!("Локальный сервер модели вернул HTTP {code}. Проверь имя модели и поддержку инструментов, затем повтори запрос.")
        } else {
            format!("The local model server returned HTTP {code}. Check the model name and tool support, then retry.")
        };
    }
    // Keep distinct player-visible causes instead of replacing all failures
    // with an opaque generic error. Match the core's Display text as well as
    // runtime diagnostics; no model or network call is needed for translation.
    let reasons: &[(&[&str], &str, &str)] = &[
        (&["недостаточно кредитов", "insufficient funds", "not enough credits"], "Недостаточно кредитов", "Not enough credits"),
        (&["в сумке нет свободного места", "inventory full", "inventory is full"], "В сумке нет свободного места", "The inventory is full"),
        (&["закончились доступные идентификаторы"], "Закончились доступные идентификаторы предметов", "Available item identifiers are exhausted"),
        (&["предмет изменился", "stale or ambiguous owned item"], "Предмет изменился или больше не принадлежит персонажу. Проверь текущее снаряжение и повтори запрос.", "The item changed or is no longer owned. Check the current equipment and retry."),
        (&["модификация несовместима"], "Модификация несовместима с предметом", "The modification is incompatible with the item"),
        (&["модификация уже установлена"], "Модификация уже установлена или привязка повреждена", "The modification is already installed or its binding is invalid"),
        (&["самого себя"], "Нельзя установить предмет в самого себя", "An item cannot be installed into itself"),
        (&["предмет не найден", "unknown catalog item"], "Предмет не найден", "The item was not found"),
        (&["ячейка не найдена"], "Ячейка не найдена", "The slot was not found"),
        (&["ячейка пуста"], "Ячейка пуста", "The slot is empty"),
        (&["место уже занято"], "Место уже занято", "The slot is already occupied"),
        (&["этот предмет нельзя экипировать"], "Этот предмет нельзя экипировать", "This item cannot be equipped"),
        (&["owned item is not in inventory", "modification is not in inventory"], "Предмета нет в сумке. Проверь текущее снаряжение.", "The item is not in the inventory. Check the current equipment."),
        (&["owned item is not equipped"], "Предмет сейчас не экипирован", "The item is not currently equipped"),
        (&["request cancelled", "request canceled", "запрос остановлен", "запрос отменён", "запрос отменен"], "Запрос остановлен. Изменения не применены.", "Request stopped. No changes were applied."),
        (&["персонаж изменился", "character changed"], "Персонаж изменился, пока выполнялся запрос. Повтори запрос с текущей экипировкой.", "The character changed while the request was running. Retry with the current equipment."),
        (&["приложение было закрыто", "application was closed"], "Приложение было закрыто до завершения запроса.", "The application was closed before the request finished."),
        (&["выполнение запроса прервалось", "worker disconnected"], "Выполнение запроса прервалось. Повтори запрос.", "The request was interrupted. Retry the request."),
        (&["не удалось запустить", "failed to spawn"], "Не удалось запустить обработчик запроса. Повтори попытку.", "The request worker could not be started. Retry the request."),
        (&["cannot reach", "connection refused", "failed to send request", "server closed", "failed to read local model"], "Не удалось связаться с локальным сервером модели. Запусти сервер с поддержкой инструментов и проверь адрес и имя модели.", "Cannot reach the local model server. Start a local server with tool support and check its address and model name."),
        (&["no local tool-capable", "cloud models", "remote metadata"], "Выбери установленную локальную модель с поддержкой инструментов. Облачные модели не используются.", "Choose an installed local model with tool support. Cloud models are not used."),
        (&["local http endpoints only", "only local model endpoints", "invalid local model url", "loopback ip", "invalid endpoint path"], "Проверь адрес локального сервера модели. Разрешены только локальные подключения.", "Check the local model server address. Only local endpoints are allowed."),
        (&["timed out", "timeout", "deadline"], "Истекло время ожидания локальной модели. Дождись её готовности и повтори запрос.", "The local model response time limit expired. Wait until it is ready, then retry."),
        (&["20-step"], "Модель превысила лимит в 20 шагов. Изменения не применены; уточни запрос и повтори.", "The model exceeded the 20-step limit. No changes were applied; clarify the request and retry."),
        (&["2 mib"], "Размер запроса или ответа модели превысил лимит в 2 МиБ. Сократи запрос или начни новый чат.", "The model request or response exceeded the 2 MiB limit. Shorten the request or start a new chat."),
        (&["conversation is too long"], "История запроса слишком длинная. Начни новый чат.", "The conversation is too long. Start a new chat."),
        (&["too many tools", "too many actions", "supply 1", "supply between 1", "quantity must be between"], "В запросе слишком много действий или недопустимое количество предметов. Уменьши количество и повтори.", "The request has too many actions or an invalid item quantity. Reduce the quantity and retry."),
        (&["price overflow"], "Не удалось рассчитать стоимость: сумма слишком велика. Уменьши количество предметов.", "The total price is too large to calculate. Reduce the item quantity."),
        (&["player requested no augments", "player excluded augments"], "В запросе исключены аугменты. Изменения с аугментами не применены.", "The request excludes augments. Changes including augments were not applied."),
        (&["only weapon slots", "player requested weapons only"], "Запрошено только оружие. Изменения других слотов не применены.", "The request is for weapons only. Changes to other slots were not applied."),
        (&["1.3s gcd requires the zeal"], "ГКД 1,3 с поддерживается с Zeal и без него. Уточни цель ГКД и гильдейский бонус.", "A 1.3s GCD is supported with or without Zeal. Specify the GCD target and guild bonus."),
        (&["lightning alacrity windows are available only", "lightning alacrity choice differs"], "Уточни дисциплину и боевые бафы. Выбор пяти стаков и Polarity Shift / Mental Alacrity доступен для Lightning и Telekinetics.", "Please specify the discipline and combat buffs. Five stacks and Polarity Shift / Mental Alacrity are available for Lightning and Telekinetics."),
        (&["equipment is archived"], "Запрошенная экипировка архивная и недоступна для покупки. Доступна активная экипировка рейтинга 380; уточни нужный предмет.", "The requested equipment is archived and unavailable for purchase. Active rating 380 gear is available; specify the desired item."),
        (&["unknown buff"], "Указанный бонус не найден. Уточни его название.", "The requested buff was not found. Specify its name."),
        (&["invalid tool arguments", "invalid or oversized tool arguments", "unknown argument", "missing tool", "unknown tool"], "Модель передала некорректные параметры действия. Уточни запрос и повтори; изменения не применены.", "The model supplied invalid action arguments. Clarify the request and retry; no changes were applied."),
        (&["saving was not authorized"], "Сохранение не было подтверждено или запрос не прошёл проверку. Попроси сохранить текущий билд ещё раз.", "Saving was not authorized or the request failed validation. Ask to save the current build again."),
        (&["outside the player", "was invalidated", "failed validation"], "Действия модели не соответствуют запросу или не прошли проверку. Изменения не применены.", "The model actions do not match the request or failed validation. No changes were applied."),
        (&["save name", "name explicitly supplied", "не может быть пустым"], "Укажи непустое имя для сохранения билда. Нулевые символы в имени недопустимы.", "Provide a nonempty build name. Null characters are not allowed in the name."),
        (&["билд не найден"], "Билд не найден в библиотеке.", "The build was not found in the library."),
        (&["сохранённого билда не поддерживается", "сохраненного билда не поддерживается"], "Эта версия сохранённого билда не поддерживается.", "This saved build version is not supported."),
        (&["database is locked", "database is busy"], "Хранилище занято. Повтори сохранение через несколько секунд.", "The storage is busy. Retry saving in a few seconds."),
        (&["database or disk is full", "no space left"], "На диске недостаточно места для сохранения.", "There is not enough disk space to save."),
        (&["permission denied", "access is denied", "readonly database", "read-only database"], "Нет доступа для записи в хранилище. Проверь права доступа.", "The storage is not writable. Check access permissions."),
        (&["sqlite", "unable to open database", "хранилищу", "каталог данных пользователя", "домашний каталог"], "Не удалось открыть хранилище. Проверь доступ к каталогу данных и повтори запрос.", "Cannot open the storage. Check access to the data directory and retry."),
        (&["чат не найден", "сначала выбери чат", "история чата пуста"], "Чат не найден или его история пуста. Выбери чат и повтори запрос.", "The chat was not found or its history is empty. Select a chat and retry."),
        (&["попытка выполнения устарела", "запрос уже завершён", "сообщение не найдено", "ответ для сохранения не найден"], "Этот запрос уже завершён или устарел. Повтори запрос с текущим состоянием персонажа.", "This request is already complete or out of date. Retry with the current character state."),
        (&["invalid", "malformed", "truncated", "incomplete", "unsupported http", "response has no", "response was interrupted", "expected value", "expected ident", "eof while parsing", "http headers", "http body", "http chunk"], "Модель вернула неполный или некорректный ответ. Повтори запрос; изменения не применены.", "The model returned an incomplete or invalid response. Retry the request; no changes were applied."),
    ];
    for (patterns, ru, en) in reasons {
        if patterns.iter().any(|pattern| lower.contains(pattern)) {
            return choose(ru, en);
        }
    }
    if !text.is_empty() && super::language::matches(text, russian, catalog) {
        return text.to_owned();
    }
    choose(
        "Не удалось завершить запрос. Повтори его; если ошибка повторяется, проверь соединение и состояние персонажа.",
        "The request could not be completed. Retry; if it fails again, check the connection and character state.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;
    static CATALOG: LazyLock<swtor_core::Catalog> = LazyLock::new(swtor_core::Catalog::load);

    #[test]
    fn personal_quota_is_distinct_from_provider_overload_in_reopened_chats() {
        for (code, ru_hint, en_hint) in [
            (42901, "Лимит Alfe", "Alfe allowance"),
            (42902, "короткий", "shorter"),
            (42903, "другого запроса", "other request"),
        ] {
            let raw = format!("AI service HTTP 429 ({code})");
            let ru = for_player(&raw, true, &CATALOG);
            let en = for_player(&raw, false, &CATALOG);
            assert!(ru.contains(ru_hint), "{ru}");
            assert!(en.contains(en_hint), "{en}");
            assert_eq!(for_player(&ru, false, &CATALOG), en);
            assert_eq!(for_player(&en, true, &CATALOG), ru);
        }
    }

    #[test]
    fn pending_device_message_survives_reopening_and_language_changes() {
        let raw = "AI service device_pending 0123456789abcdef01234567";
        let ru = for_player(raw, true, &CATALOG);
        let en = for_player(raw, false, &CATALOG);
        assert!(
            ru.contains("Код подтверждения: 0123456789abcdef01234567"),
            "{ru}"
        );
        assert!(
            en.contains("Approval code: 0123456789abcdef01234567"),
            "{en}"
        );
        for saved in [&raw.to_owned(), &ru, &en] {
            assert_eq!(for_player(saved, true, &CATALOG), ru);
            assert_eq!(for_player(saved, false, &CATALOG), en);
        }
        assert_ne!(for_player("AI service HTTP 403", false, &CATALOG), en);
    }

    #[test]
    fn service_diagnostics_never_ask_players_for_provider_configuration() {
        for raw in [
            "AI service HTTP 401",
            "AI service HTTP 402",
            "AI service HTTP 403",
            "AI service missing AI_API_KEY",
            "AI service invalid .env",
            "AI service missing AI_BASE_URL",
            "AI service missing AI_MODEL",
        ] {
            for russian in [true, false] {
                let message = for_player(raw, russian, &CATALOG);
                for forbidden in ["AI_API_KEY", "AI_BASE_URL", "AI_MODEL", ".env"] {
                    assert!(!message.contains(forbidden), "{message}");
                }
            }
        }
    }
    #[test]
    fn technical_failures_keep_the_cause_in_the_requested_language() {
        for (error, ru_cause, en_cause) in [
            ("Local model server returned HTTP 503. Check the model name and tool-calling support, then retry.", "HTTP 503", "HTTP 503"),
            ("Cannot reach the local model server. Start a local tool-capable Ollama or llama.cpp server and set ALFE_BASE_URL / ALFE_MODEL.", "сервер", "server"),
            ("No local tool-capable model is available. Ollama cloud models are not used.", "локальную модель", "local model"),
            ("Local model request timed out; retry when the model is ready.", "время", "time"),
            ("Invalid tool arguments; expected JSON object", "параметры", "arguments"),
            ("Local model exceeded the 20-step limit; no changes were applied.", "20", "20"),
            ("Model request exceeds 2 MiB limit; start a new conversation.", "2", "2"),
            ("Saving was not authorized by the player or this turn failed validation", "Сохранение", "Saving"),
            ("Requested accuracy floor is unreachable with a complete compatible build", "точность", "accuracy minimum"),
            ("Requested alacrity floor is unreachable with a complete compatible build", "алакрити", "alacrity minimum"),
            ("A 1.3s GCD requires the Zeal guild bonus", "1,3", "1.3s"),
        ] {
            for (russian, cause) in [(true, ru_cause), (false, en_cause)] {
                let result = for_player(error, russian, &CATALOG);
                assert!(result.contains(cause), "{error}: {result}");
                assert!(super::super::language::matches(&result, russian, &CATALOG), "{result}");
            }
        }
    }

    #[test]
    fn action_errors_and_cancel_preserve_the_player_reason_in_both_languages() {
        for (error, english) in [
            (swtor_core::ActionError::InsufficientFunds, "credits"),
            (swtor_core::ActionError::InventoryFull, "inventory"),
            (swtor_core::ActionError::StaleItem, "item"),
            (
                swtor_core::ActionError::IncompatibleModification,
                "incompatible",
            ),
            (swtor_core::ActionError::OccupiedSlot, "occupied"),
        ] {
            let result = for_player(&error.to_string(), false, &CATALOG);
            assert!(result.contains(english), "{result}");
            assert!(
                super::super::language::matches(&result, false, &CATALOG),
                "{result}"
            );
        }
        assert_eq!(
            for_player(
                "Alfe request cancelled; no changes were applied.",
                true,
                &CATALOG
            ),
            "Запрос остановлен. Изменения не применены."
        );
        assert_eq!(
            for_player("Запрос остановлен.", false, &CATALOG),
            "Request stopped. No changes were applied."
        );
    }

    #[test]
    fn foreign_unknown_prose_is_replaced_without_leaking_into_the_reply() {
        let ru = for_player(
            "Something peculiar happened inside the model machinery.",
            true,
            &CATALOG,
        );
        assert!(super::super::language::matches(&ru, true, &CATALOG));
        let en = for_player("Произошла неожиданная внутренняя ошибка.", false, &CATALOG);
        assert!(super::super::language::matches(&en, false, &CATALOG));
        assert_eq!(
            for_player("Недостаточно кредитов", true, &CATALOG),
            "Недостаточно кредитов"
        );
    }
}
