//! Deterministic game tools used by the conversational agent. No network or storage.
mod actions;
mod advice;
pub use advice::*;
mod build;
mod discipline_search;
mod inflection;
mod rules;
mod refit;
mod spelling;
pub use actions::*;
pub use build::*;
pub use discipline_search::{needs_discipline_class, resolve_build_terms, search_disciplines};
pub use inflection::forms as glossary_forms;
pub use rules::*;
pub use refit::{refit, AdviceSource, RefitResult};
pub use spelling::typo_distance;

/// Keep the same visible reply labels when offering, storing, and reopening a question.
pub fn clarification_options<'a>(
    candidates: impl IntoIterator<Item = &'a str>,
    allow: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    candidates
        .into_iter()
        .filter(|text| {
            text.trim() == *text
                && text.chars().count() <= 160
                && !text.chars().any(char::is_control)
                && text.chars().any(char::is_alphanumeric)
                && allow(text)
                && seen.insert(text.to_lowercase())
        })
        .take(6)
        .map(str::to_owned)
        .collect()
}
