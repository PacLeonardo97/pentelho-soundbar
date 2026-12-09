use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::voice::trigger_engine::normalize_text;

pub const MAX_TTS_RESPONSE_CHARS: usize = 500;

/// Typed, resolved action context shared between pre-action TTS confirmation templates,
/// action execution, and privacy-safe execution history.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedActionContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

impl ResolvedActionContext {
    /// Looks up a template variable by canonical name (camelCase).
    #[must_use]
    pub fn get_var(&self, name: &str) -> Option<String> {
        match name {
            "query" => self.query.clone().or_else(|| self.track_title.clone()),
            "provider" => self.provider.clone(),
            "trackTitle" => self.track_title.clone().or_else(|| self.query.clone()),
            "artistName" => self.artist_name.clone(),
            "volume" => self.volume.map(|v| v.to_string()),
            "soundId" => self.sound_id.map(|id| id.to_string()),
            "soundName" => self.sound_name.clone(),
            "videoId" => self.video_id.clone(),
            "videoName" => self.video_name.clone().or_else(|| self.query.clone()),
            "channelId" => self.channel_id.clone(),
            "channelName" => self
                .channel_name
                .clone()
                .or_else(|| self.channel_id.clone()),
            "text" => self.text.clone(),
            "username" => self.username.clone(),
            _ => None,
        }
    }
}

/// Metadata exposed to the frontend describing allowed variables, default template,
/// and an example preview for a supported voice action.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActionTemplateSpec {
    pub action: String,
    pub default_template: String,
    pub variables: Vec<String>,
    pub example_preview: String,
    pub example_context: ResolvedActionContext,
}

/// Returns the canonical default confirmation template for each supported action.
#[must_use]
pub fn default_template_for_action(action: &str) -> &'static str {
    match action {
        "music.play" => "Tocando no {provider} a música {query}.",
        "music.pause" => "Pausando a música.",
        "music.resume" => "Retomando a reprodução.",
        "music.skip" => "Pulando para a próxima música.",
        "playback.stop" => "Parando a reprodução.",
        "playback.volume" => "Ajustando o volume para {volume} por cento.",
        "video.play" => "Reproduzindo o vídeo {query}.",
        "video.stop" => "Parando a reprodução do vídeo.",
        "tts.speak" => "Claro, vou falar.",
        "sound.play" => "Reproduzindo o som {soundName}.",
        "bot.move" => "Movendo para o canal {channelName}.",
        _ => "",
    }
}

/// Returns the list of allowed template variables for the given voice action.
#[must_use]
pub fn allowed_variables_for_action(action: &str) -> &'static [&'static str] {
    match action {
        "music.play" => &["provider", "query", "trackTitle", "artistName", "username"],
        "playback.volume" => &["volume", "username"],
        "video.play" => &["query", "videoId", "videoName", "username"],
        "sound.play" => &["soundId", "soundName", "username"],
        "bot.move" => &["channelId", "channelName", "username"],
        "tts.speak" => &["text", "username"],
        "music.pause" | "music.resume" | "music.skip" | "playback.stop" | "video.stop" => {
            &["username"]
        }
        _ => &[],
    }
}

/// Returns example context values used for frontend template previews and TTS dry-run tests.
#[must_use]
pub fn example_context_for_action(action: &str) -> ResolvedActionContext {
    match action {
        "music.play" => ResolvedActionContext {
            provider: Some("YouTube Music".to_owned()),
            query: Some("Queen Bohemian Rhapsody".to_owned()),
            track_title: Some("Bohemian Rhapsody".to_owned()),
            artist_name: Some("Queen".to_owned()),
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
        "playback.volume" => ResolvedActionContext {
            volume: Some(35),
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
        "video.play" => ResolvedActionContext {
            query: Some("Show ao Vivo".to_owned()),
            video_id: Some("video-1".to_owned()),
            video_name: Some("Show ao Vivo".to_owned()),
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
        "sound.play" => ResolvedActionContext {
            sound_id: Some(1),
            sound_name: Some("Buzina".to_owned()),
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
        "bot.move" => ResolvedActionContext {
            channel_id: Some("1".to_owned()),
            channel_name: Some("Sala Principal".to_owned()),
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
        "tts.speak" => ResolvedActionContext {
            text: Some("Olá pessoal".to_owned()),
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
        _ => ResolvedActionContext {
            username: Some("Leonardo".to_owned()),
            ..ResolvedActionContext::default()
        },
    }
}

/// Lists template specifications for all 11 supported voice actions.
#[must_use]
pub fn all_action_template_specs() -> Vec<ActionTemplateSpec> {
    crate::domain::voice::actions::SUPPORTED_VOICE_ACTIONS
        .iter()
        .map(|&action| {
            let default_template = default_template_for_action(action).to_owned();
            let example_context = example_context_for_action(action);
            let example_preview = render_safe_template(&default_template, action, &example_context);
            ActionTemplateSpec {
                action: action.to_owned(),
                default_template,
                variables: allowed_variables_for_action(action)
                    .iter()
                    .map(|v| (*v).to_owned())
                    .collect(),
                example_preview,
                example_context,
            }
        })
        .collect()
}

/// Safely renders a TTS confirmation template in a **single pass**:
/// - Never re-interprets captured values as new templates (immune to `{var}` injection).
/// - Supports multiple and repeated variables.
/// - Preserves Unicode, Portuguese accents, and foreign words.
/// - Strips unknown or unresolved `{placeholders}` so raw braces are never spoken by TTS.
/// - Enforces [`MAX_TTS_RESPONSE_CHARS`].
#[must_use]
pub fn render_safe_template(template: &str, action: &str, ctx: &ResolvedActionContext) -> String {
    let allowed = allowed_variables_for_action(action);
    let mut raw_out = String::with_capacity(template.len() + 32);
    let mut cursor = 0;

    while let Some(rel_open) = template[cursor..].find('{') {
        let open = cursor + rel_open;
        raw_out.push_str(&template[cursor..open]);

        if let Some(rel_close) = template[open + 1..].find('}') {
            let close = open + 1 + rel_close;
            let var_name = template[open + 1..close].trim();
            if allowed.contains(&var_name)
                && let Some(val) = ctx.get_var(var_name)
            {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    raw_out.push_str(trimmed);
                }
            }
            cursor = close + 1;
        } else {
            // Unclosed brace: drop the stray '{' and continue safely.
            cursor = open + 1;
        }
    }

    if cursor < template.len() {
        raw_out.push_str(&template[cursor..]);
    }

    cleanup_rendered_speech(&raw_out)
}

/// Maps internal music provider identifiers (`youtube`, `youtube_music`, `spotify`)
/// to their commercial display names for spoken TTS confirmations.
#[must_use]
pub fn commercial_provider_name(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "youtube_music" | "youtube music" => "YouTube Music",
        "spotify" => "Spotify",
        _ => "YouTube",
    }
}

/// Parses a spoken or numeric volume string in Brazilian Portuguese (`0..=100`).
/// Supports digits (`"35"`, `"35%"`) and Portuguese number words (`"trinta e cinco"`, `"cem"`).
#[must_use]
pub fn parse_pt_volume(raw: &str) -> Option<u8> {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    if let Ok(num) = trimmed.parse::<u16>() {
        return (num <= 100).then(|| u8::try_from(num).unwrap_or(100));
    }

    let norm = normalize_text(trimmed);
    if norm.is_empty() {
        return None;
    }

    // Extract first numeric token if mixed with words (e.g. "35 por cento").
    for token in norm.split_whitespace() {
        if let Ok(num) = token.parse::<u16>() {
            return (num <= 100).then(|| u8::try_from(num).unwrap_or(100));
        }
    }

    let words: Vec<&str> = norm
        .split_whitespace()
        .filter(|w| !matches!(*w, "e" | "por" | "cento" | "porcento"))
        .collect();
    if words.is_empty() {
        return None;
    }

    if words.len() == 1 {
        return match words[0] {
            "zero" => Some(0),
            "cem" | "cento" => Some(100),
            other => pt_unit_or_teen(other).or_else(|| pt_tens(other)),
        };
    }

    if words.len() == 2
        && let (Some(tens), Some(unit)) = (pt_tens(words[0]), pt_unit(words[1]))
    {
        return Some(tens + unit);
    }

    None
}

fn pt_unit(word: &str) -> Option<u8> {
    match word {
        "um" | "uma" => Some(1),
        "dois" | "duas" => Some(2),
        "tres" => Some(3),
        "quatro" => Some(4),
        "cinco" => Some(5),
        "seis" => Some(6),
        "sete" => Some(7),
        "oito" => Some(8),
        "nove" => Some(9),
        _ => None,
    }
}

fn pt_unit_or_teen(word: &str) -> Option<u8> {
    pt_unit(word).or(match word {
        "dez" => Some(10),
        "onze" => Some(11),
        "doze" => Some(12),
        "treze" => Some(13),
        "quatorze" | "catorze" => Some(14),
        "quinze" => Some(15),
        "dezesseis" => Some(16),
        "dezessete" => Some(17),
        "dezoito" => Some(18),
        "dezenove" => Some(19),
        _ => None,
    })
}

fn pt_tens(word: &str) -> Option<u8> {
    match word {
        "vinte" => Some(20),
        "trinta" => Some(30),
        "quarenta" => Some(40),
        "cinquenta" => Some(50),
        "sessenta" => Some(60),
        "setenta" => Some(70),
        "oitenta" => Some(80),
        "noventa" => Some(90),
        _ => None,
    }
}

fn cleanup_rendered_speech(raw: &str) -> String {
    let mut collapsed = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            // Remove orphan space before punctuation when an optional variable was dropped.
            if matches!(ch, '.' | ',' | '!' | '?') && collapsed.ends_with(' ') {
                collapsed.pop();
            }
            collapsed.push(ch);
            prev_space = false;
        }
    }
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= MAX_TTS_RESPONSE_CHARS {
        return trimmed.to_owned();
    }
    trimmed.chars().take(MAX_TTS_RESPONSE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_single_pass_without_reexpanding_captured_braces() {
        let ctx = ResolvedActionContext {
            provider: Some("YouTube Music".to_owned()),
            query: Some("{provider} Queen Bohemian Rhapsody".to_owned()),
            ..ResolvedActionContext::default()
        };
        let rendered = render_safe_template(
            "Tocando no {provider} a música {query}.",
            "music.play",
            &ctx,
        );
        assert_eq!(
            rendered,
            "Tocando no YouTube Music a música {provider} Queen Bohemian Rhapsody."
        );
    }

    #[test]
    fn supports_repeated_variables_and_drops_unknown_or_missing_placeholders() {
        let ctx = ResolvedActionContext {
            provider: Some("Spotify".to_owned()),
            query: Some("Daft Punk".to_owned()),
            ..ResolvedActionContext::default()
        };
        let rendered = render_safe_template(
            "Tocando {query} no {provider} ({query}) {inexistente} {volume}.",
            "music.play",
            &ctx,
        );
        assert_eq!(rendered, "Tocando Daft Punk no Spotify (Daft Punk).");
        assert!(!rendered.contains("{inexistente}"));
        assert!(!rendered.contains("{volume}"));
    }

    #[test]
    fn parses_portuguese_digits_and_spoken_volumes() {
        assert_eq!(parse_pt_volume("0"), Some(0));
        assert_eq!(parse_pt_volume("35"), Some(35));
        assert_eq!(parse_pt_volume("35%"), Some(35));
        assert_eq!(parse_pt_volume("35 por cento"), Some(35));
        assert_eq!(parse_pt_volume("100"), Some(100));
        assert_eq!(parse_pt_volume("101"), None);
        assert_eq!(parse_pt_volume("zero"), Some(0));
        assert_eq!(parse_pt_volume("quinze"), Some(15));
        assert_eq!(parse_pt_volume("trinta e cinco"), Some(35));
        assert_eq!(parse_pt_volume("oitenta e dois por cento"), Some(82));
        assert_eq!(parse_pt_volume("cem"), Some(100));
        assert_eq!(parse_pt_volume("duzentos"), None);
    }
}
