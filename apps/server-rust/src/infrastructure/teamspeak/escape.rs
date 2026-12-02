use std::collections::HashMap;

pub fn escape_ts(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ' ' => out.push_str("\\s"),
            '/' => out.push_str("\\/"),
            '|' => out.push_str("\\p"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

pub fn unescape_ts(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('p') => out.push('|'),
                Some('/') => out.push('/'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') | None => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn parse_query_rows(line: &str) -> Vec<HashMap<String, String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed == "error id=0 msg=ok" {
        return Vec::new();
    }

    trimmed
        .split('|')
        .map(|part| {
            part.split(' ')
                .filter(|pair| !pair.is_empty())
                .map(|pair| match pair.split_once('=') {
                    Some((k, v)) => (k.to_owned(), unescape_ts(v)),
                    None => (pair.to_owned(), String::new()),
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_teamspeak_escaping() {
        let original = "Hello World/Foo|Bar\\Baz\nLine2";
        let escaped = escape_ts(original);
        assert_eq!(escaped, "Hello\\sWorld\\/Foo\\pBar\\\\Baz\\nLine2");
        assert_eq!(unescape_ts(&escaped), original);
    }

    #[test]
    fn parses_server_query_rows() {
        let rows = parse_query_rows(
            "clid=1 cid=2 client_nickname=Bot\\sOne|clid=2 cid=3 client_nickname=User\\pTwo",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].get("client_nickname").map(String::as_str),
            Some("Bot One")
        );
        assert_eq!(
            rows[1].get("client_nickname").map(String::as_str),
            Some("User|Two")
        );
        assert_eq!(parse_query_rows("error id=0 msg=ok").len(), 0);
    }
}
