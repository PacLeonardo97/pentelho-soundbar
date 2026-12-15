use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::domain::voice::configuration::{
    VoiceActionParameters, VoiceMatchType, VoiceSettings, VoiceTrigger,
};
use crate::domain::voice::wake_word::strip_wake_word_prefix;

/// Context for evaluating a voice utterance against configured triggers.
#[derive(Debug, Clone)]
pub struct TriggerEvaluationContext {
    pub raw_text: String,
    pub confidence: f64,
    pub wake_word_active: bool,
    pub speaker_roles: Vec<String>,
    pub dry_run: bool,
}

/// Successful match produced by `TriggerEngine`.
#[derive(Debug, Clone, PartialEq)]
pub struct TriggerMatch {
    pub trigger: VoiceTrigger,
    pub phrase_matched: String,
    /// Raw, unsanitized transcript heard by STT before normalization/resolution.
    pub spoken_text: String,
    pub parameters: VoiceActionParameters,
    pub response_tts: Option<String>,
    pub confidence: f64,
}

/// Short, privacy-safe ignore reason (never includes raw user transcript).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerRejection {
    Disabled,
    EmptyUtterance,
    WakeWordMissing,
    LowConfidence { trigger_name: String },
    CooldownActive { trigger_name: String },
    PermissionDenied { trigger_name: String },
    NoMatch,
}

impl TriggerRejection {
    #[must_use]
    pub fn short_reason(&self) -> &'static str {
        match self {
            Self::Disabled => "reconhecimento_desativado",
            Self::EmptyUtterance => "fala_vazia",
            Self::WakeWordMissing => "wake_word_ausente",
            Self::LowConfidence { .. } => "confianca_insuficiente",
            Self::CooldownActive { .. } => "em_cooldown",
            Self::PermissionDenied { .. } => "permissao_negada",
            Self::NoMatch => "sem_correspondencia",
        }
    }

    #[must_use]
    pub fn human_message(&self) -> String {
        match self {
            Self::Disabled => "Reconhecimento de voz está desativado nas configurações.".to_owned(),
            Self::EmptyUtterance => "Nenhuma fala reconhecida.".to_owned(),
            Self::WakeWordMissing => {
                "Palavra de ativação (wake word) ausente para este comando.".to_owned()
            }
            Self::LowConfidence { trigger_name } => {
                format!("Confiança abaixo do mínimo configurado para '{trigger_name}'.")
            }
            Self::CooldownActive { trigger_name } => {
                format!("Trigger '{trigger_name}' está em período de cooldown.")
            }
            Self::PermissionDenied { trigger_name } => {
                format!("Sem permissão para executar o trigger '{trigger_name}'.")
            }
            Self::NoMatch => "Nenhum voice trigger correspondeu à frase informada.".to_owned(),
        }
    }
}

/// Deterministic Trigger Engine evaluating priority-ordered triggers with
/// Portuguese normalization, dynamic placeholder extraction, permissions,
/// confidence thresholds, wake word enforcement, and per-trigger cooldowns.
#[derive(Debug, Default)]
pub struct TriggerEngine {
    cooldowns: HashMap<String, Instant>,
}

impl TriggerEngine {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evaluate(
        &mut self,
        settings: &VoiceSettings,
        triggers: &[VoiceTrigger],
        ctx: &TriggerEvaluationContext,
    ) -> Result<TriggerMatch, TriggerRejection> {
        if !settings.enabled && !ctx.dry_run {
            return Err(TriggerRejection::Disabled);
        }
        // In dry-run simulation, still honor disabled global recognition (matching frontend contract).
        if !settings.enabled {
            return Err(TriggerRejection::Disabled);
        }

        let norm_input = normalize_text(&ctx.raw_text);
        if norm_input.is_empty() {
            return Err(TriggerRejection::EmptyUtterance);
        }

        let (prefix_had_wake_word, stripped_cmd) =
            strip_wake_word_prefix(&ctx.raw_text, &settings.wake_word);
        let has_wake_word = ctx.wake_word_active || prefix_had_wake_word;
        if !has_wake_word {
            return Err(TriggerRejection::WakeWordMissing);
        }

        // Sort by priority descending, then name ascending (deterministic conflict resolution).
        let mut ordered: Vec<&VoiceTrigger> = triggers.iter().filter(|t| t.enabled).collect();
        ordered.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut best_rejection: Option<TriggerRejection> = None;

        for trigger in ordered {
            let candidate_text = if prefix_had_wake_word {
                &stripped_cmd
            } else {
                &norm_input
            };

            let Some((phrase_matched, extracted)) = match_trigger_phrases(trigger, candidate_text)
            else {
                continue;
            };

            if trigger.require_wake_word && !has_wake_word {
                best_rejection.get_or_insert(TriggerRejection::WakeWordMissing);
                continue;
            }

            if ctx.confidence < trigger.min_confidence {
                best_rejection.get_or_insert(TriggerRejection::LowConfidence {
                    trigger_name: trigger.name.clone(),
                });
                continue;
            }

            if !has_permission(&trigger.permissions, &ctx.speaker_roles) {
                best_rejection.get_or_insert(TriggerRejection::PermissionDenied {
                    trigger_name: trigger.name.clone(),
                });
                continue;
            }

            if !ctx.dry_run && self.is_in_cooldown(&trigger.id, trigger.cooldown_seconds) {
                best_rejection.get_or_insert(TriggerRejection::CooldownActive {
                    trigger_name: trigger.name.clone(),
                });
                continue;
            }

            if !ctx.dry_run && trigger.cooldown_seconds > 0 {
                self.cooldowns.insert(trigger.id.clone(), Instant::now());
            }

            let resolved_params = resolve_parameters(&trigger.parameters, &extracted);
            let response_tts = if trigger.response_tts.trim().is_empty() {
                None
            } else {
                Some(render_template(&trigger.response_tts, &extracted))
            };

            return Ok(TriggerMatch {
                trigger: trigger.clone(),
                phrase_matched,
                spoken_text: ctx.raw_text.trim().to_owned(),
                parameters: resolved_params,
                response_tts,
                confidence: ctx.confidence,
            });
        }

        Err(best_rejection.unwrap_or(TriggerRejection::NoMatch))
    }

    fn is_in_cooldown(&self, trigger_id: &str, cooldown_seconds: i64) -> bool {
        if cooldown_seconds <= 0 {
            return false;
        }
        let secs = u64::try_from(cooldown_seconds).unwrap_or(0);
        self.cooldowns
            .get(trigger_id)
            .is_some_and(|last| last.elapsed() < Duration::from_secs(secs))
    }
}

/// Normalizes text for Brazilian Portuguese voice matching: lowercases, strips common
/// Portuguese diacritics, strips punctuation, and collapses whitespace.
#[must_use]
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => Some('u'),
            'ç' | 'Ç' => Some('c'),
            'ñ' | 'Ñ' => Some('n'),
            c if c.is_alphanumeric() => c.to_lowercase().next(),
            _ => None,
        };
        match mapped {
            Some(c) => {
                out.push(c);
                prev_space = false;
            }
            None if !prev_space => {
                out.push(' ');
                prev_space = true;
            }
            None => {}
        }
    }
    out.trim().to_owned()
}

fn match_trigger_phrases(
    trigger: &VoiceTrigger,
    normalized_text: &str,
) -> Option<(String, HashMap<String, String>)> {
    match trigger.match_type {
        VoiceMatchType::Exact => {
            for phrase in &trigger.phrases {
                let norm_phrase = normalize_text(phrase);
                if !norm_phrase.is_empty() && normalized_text == norm_phrase {
                    return Some((phrase.clone(), HashMap::new()));
                }
            }
            None
        }
        VoiceMatchType::Contains => {
            for phrase in &trigger.phrases {
                let norm_phrase = normalize_text(phrase);
                if !norm_phrase.is_empty() && normalized_text.contains(&norm_phrase) {
                    return Some((phrase.clone(), HashMap::new()));
                }
            }
            None
        }
        VoiceMatchType::Pattern => {
            // Pass 1: strict start-of-utterance match (prefer most specific phrase).
            for phrase in &trigger.phrases {
                if let Some(vars) = match_pattern(phrase, normalized_text, true) {
                    return Some((phrase.clone(), vars));
                }
            }
            // Pass 2: word-boundary match (longest phrase first so "coloca o volume em {volume}"
            // beats "volume {volume}" even after a phonetic wake-word variant like "peintelho ...").
            let mut by_len: Vec<&String> = trigger.phrases.iter().collect();
            by_len.sort_by_key(|p| std::cmp::Reverse(p.len()));
            for phrase in by_len {
                if let Some(vars) = match_pattern(phrase, normalized_text, false) {
                    return Some((phrase.clone(), vars));
                }
            }
            None
        }
    }
}

/// Matches a pattern containing `{name}` placeholders against normalized text.
/// Example: `"toca a música {query}"` against `"toca a musica daft punk"` -> `{ "query": "daft punk" }`.
fn match_pattern(
    pattern: &str,
    normalized_text: &str,
    anchor_start: bool,
) -> Option<HashMap<String, String>> {
    let mut parts: Vec<PatternSegment> = Vec::new();
    let mut cursor = 0;
    while let Some(open) = pattern[cursor..].find('{') {
        let abs_open = cursor + open;
        if abs_open > cursor {
            let lit = normalize_text(&pattern[cursor..abs_open]);
            if !lit.is_empty() {
                parts.push(PatternSegment::Literal(lit));
            }
        }
        let close = pattern[abs_open + 1..].find('}')?;
        let var_name = pattern[abs_open + 1..abs_open + 1 + close]
            .trim()
            .to_owned();
        if var_name.is_empty() {
            return None;
        }
        parts.push(PatternSegment::Var(var_name));
        cursor = abs_open + 1 + close + 1;
    }
    if cursor < pattern.len() {
        let lit = normalize_text(&pattern[cursor..]);
        if !lit.is_empty() {
            parts.push(PatternSegment::Literal(lit));
        }
    }
    if parts.is_empty() {
        return None;
    }

    let mut vars = HashMap::new();
    let mut rest = normalized_text;

    for (idx, seg) in parts.iter().enumerate() {
        match seg {
            PatternSegment::Literal(lit) => {
                let pos = if idx == 0 {
                    if anchor_start {
                        rest.starts_with(lit.as_str()).then_some(0)
                    } else {
                        find_word_boundary(rest, lit.as_str())
                    }
                } else {
                    rest.find(lit.as_str())
                }?;
                rest = rest[pos + lit.len()..].trim_start();
            }
            PatternSegment::Var(name) => {
                let next_lit = parts[idx + 1..].iter().find_map(|s| match s {
                    PatternSegment::Literal(l) => Some(l.as_str()),
                    PatternSegment::Var(_) => None,
                });
                let captured = if let Some(lit) = next_lit {
                    let end = rest.find(lit)?;
                    let val = rest[..end].trim();
                    rest = &rest[end..];
                    val
                } else {
                    let val = rest.trim();
                    rest = "";
                    val
                };
                if captured.is_empty() {
                    return None;
                }
                vars.insert(name.clone(), captured.to_owned());
            }
        }
    }

    if !rest.is_empty() {
        return None;
    }
    Some(vars)
}

/// Finds `needle` inside `haystack` starting and ending on ASCII space/string boundaries.
/// Allows phrases like `"peintelho tocar musica mamonas assassinas"` to match `"tocar musica {query}"`
/// even when Whisper transcribes a phonetic variant of the wake word before the command.
fn find_word_boundary(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    let mut offset = 0;
    while let Some(rel) = haystack[offset..].find(needle) {
        let start = offset + rel;
        let end = start + needle.len();
        let left_ok = start == 0 || haystack.as_bytes()[start - 1] == b' ';
        let right_ok = end == haystack.len() || haystack.as_bytes()[end] == b' ';
        if left_ok && right_ok {
            return Some(start);
        }
        offset = start + 1;
    }
    None
}

enum PatternSegment {
    Literal(String),
    Var(String),
}

fn has_permission(required: &[String], speaker_roles: &[String]) -> bool {
    if required.is_empty() {
        return true;
    }
    if required
        .iter()
        .any(|r| matches!(normalize_text(r).as_str(), "todos" | "everyone" | "*"))
    {
        return true;
    }
    let norm_speaker: Vec<String> = speaker_roles.iter().map(|r| normalize_text(r)).collect();
    required
        .iter()
        .any(|req| norm_speaker.contains(&normalize_text(req)))
}

fn resolve_parameters(
    template: &VoiceActionParameters,
    vars: &HashMap<String, String>,
) -> VoiceActionParameters {
    let mut out = template.clone();
    if let Some(ref q) = out.query {
        out.query = Some(render_template(q, vars));
    } else if let Some(q) = vars.get("query") {
        out.query = Some(q.clone());
    }
    if let Some(ref t) = out.text {
        out.text = Some(render_template(t, vars));
    } else if let Some(t) = vars.get("text") {
        out.text = Some(t.clone());
    }
    if let Some(ref c) = out.channel_id {
        out.channel_id = Some(render_template(c, vars));
    }
    if let Some(v_str) = vars.get("volume")
        && let Some(parsed) = crate::domain::voice::templates::parse_pt_volume(v_str)
    {
        out.volume = Some(parsed);
    }
    out
}

#[must_use]
pub fn render_template<S: std::hash::BuildHasher>(
    template: &str,
    vars: &HashMap<String, String, S>,
) -> String {
    let mut out = template.to_owned();
    for (k, v) in vars {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

pub fn build_restricted_grammar(wake_word: &str, triggers: &[VoiceTrigger]) -> Vec<String> {
    let mut phrases = std::collections::BTreeSet::new();
    let norm_wake = normalize_text(wake_word);
    if !norm_wake.is_empty() {
        phrases.insert(norm_wake.clone());
    }

    for trigger in triggers.iter().filter(|t| t.enabled) {
        for raw_phrase in &trigger.phrases {
            // Strip `{placeholder}` tokens so Vosk grammar contains only spoken static words.
            let static_part = strip_placeholders(raw_phrase);
            let norm = normalize_text(&static_part);
            if !norm.is_empty() {
                phrases.insert(norm.clone());
                if trigger.require_wake_word && !norm_wake.is_empty() {
                    phrases.insert(format!("{norm_wake} {norm}"));
                }
            }
        }
    }

    let mut grammar: Vec<String> = phrases.into_iter().collect();
    grammar.push("[unk]".to_owned());
    grammar
}

fn strip_placeholders(phrase: &str) -> String {
    let mut out = String::with_capacity(phrase.len());
    let mut in_brace = false;
    for ch in phrase.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            _ if !in_brace => out.push(ch),
            _ => {}
        }
    }
    out
}
