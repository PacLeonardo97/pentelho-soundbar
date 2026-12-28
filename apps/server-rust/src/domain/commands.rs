use crate::shared::error::{AppError, AppResult};

pub const NATIVE_COMMANDS: &[(&str, &str)] = &[
    ("help", "lista os comandos"),
    ("sons", "lista os sons cadastrados"),
    (
        "playvideo <nome ou URL>",
        "transmite um vídeo local no compartilhamento de tela",
    ),
    ("play <nome ou URL>", "reproduz um som ou música"),
    ("search <nome>", "pesquisa músicas"),
    ("select <número>", "seleciona um resultado"),
    ("playlist <URL>", "adiciona uma playlist à fila"),
    ("stop", "interrompe a reprodução"),
    ("pause", "pausa a reprodução"),
    ("resume", "retoma a reprodução"),
    ("shuffle", "embaralha a fila"),
    ("previous", "reproduz o áudio anterior"),
    ("repeat", "alterna a repetição"),
    ("seek <segundos>", "avança para uma posição"),
    ("skip", "pula o áudio atual"),
    ("volume <0-100>", "ajusta o volume"),
    ("join", "entra no seu canal"),
    ("leave", "volta ao canal padrão"),
    ("queue", "mostra a fila"),
    ("clearqueue", "limpa a fila"),
    ("nowplaying", "mostra o áudio atual"),
    ("status", "mostra o estado do bot"),
];

pub fn is_reserved_command(trigger: &str) -> bool {
    const HOST_RESERVED: &[&str] = &[
        "dashboard",
        "network",
        "disk",
        "containers",
        "logs",
        "start",
        "restart",
        "dns",
        "dns-sync",
        "entrar",
        "sair",
    ];
    NATIVE_COMMANDS
        .iter()
        .any(|(usage, _)| usage.split_whitespace().next() == Some(trigger))
        || HOST_RESERVED.contains(&trigger)
}

pub fn command_from_name(name: &str) -> String {
    let mut normalized = String::with_capacity(name.len());
    let mut last_dash = true;

    for ch in name.trim().chars() {
        let mapped = fold_latin_char(ch);
        if mapped.is_ascii_alphanumeric() {
            normalized.push(mapped.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            normalized.push('-');
            last_dash = true;
        }
    }

    while normalized.ends_with('-') {
        normalized.pop();
    }
    normalized.truncate(32);
    normalized
}

fn fold_latin_char(ch: char) -> char {
    match ch.to_lowercase().next().unwrap_or(ch) {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    }
}

pub fn validate_trigger(raw: &str) -> AppResult<String> {
    let cleaned = raw.trim().to_ascii_lowercase();
    let trigger = cleaned.trim_start_matches('!');
    let valid_len = (2..=32).contains(&trigger.len());
    let valid_chars = trigger
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');

    if !valid_len || !valid_chars || is_reserved_command(trigger) {
        return Err(AppError::bad_request("Comando inválido ou reservado"));
    }

    Ok(trigger.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedChatCommand {
    pub command: String,
    pub args: Vec<String>,
}

pub fn parse_chat_command(message: &str, prefix: &str) -> Option<ParsedChatCommand> {
    let text = message.trim();
    let call = prefix.trim();
    if call.is_empty() {
        return None;
    }
    let rest = if text == call {
        ""
    } else {
        let after = text.strip_prefix(call)?;
        if !after.starts_with(' ') {
            return None;
        }
        after
    };

    let mut parts = rest.split_whitespace();
    let command = parts.next().unwrap_or("help").to_ascii_lowercase();
    let args = parts.map(ToOwned::to_owned).collect();
    Some(ParsedChatCommand { command, args })
}

pub fn help_message(prefix: &str, custom: &[(String, String)]) -> String {
    let mut lines = Vec::with_capacity(NATIVE_COMMANDS.len() + custom.len() + 2);
    lines.push("Comandos do bot:".to_owned());
    for (usage, description) in NATIVE_COMMANDS {
        lines.push(format!("{prefix} {usage} — {description}"));
    }
    if !custom.is_empty() {
        lines.push("Personalizados:".to_owned());
        for (trigger, name) in custom {
            lines.push(format!("{prefix} {trigger} — {name}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_validates_triggers() {
        assert_eq!(command_from_name(" Olá Mundo! 2026 "), "ola-mundo-2026");
        assert_eq!(validate_trigger("!horn_1").expect("valid"), "horn_1");
        assert!(validate_trigger("play").is_err());
        assert!(validate_trigger("a").is_err());
    }

    #[test]
    fn parses_prefixed_chat_commands() {
        let parsed =
            parse_chat_command("!pentelho play musica legal", "!pentelho").expect("should parse");
        assert_eq!(parsed.command, "play");
        assert_eq!(parsed.args, vec!["musica", "legal"]);

        assert_eq!(
            parse_chat_command("!pentelho", "!pentelho"),
            Some(ParsedChatCommand {
                command: "help".to_owned(),
                args: vec![],
            })
        );
        assert!(parse_chat_command("!pentelhox play", "!pentelho").is_none());
    }
}
