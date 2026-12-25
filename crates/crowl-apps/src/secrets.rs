//! Keys, tokens and passwords, as they look in commands and in what people paste: these are never kept.

/// Beginnings of keys that say what they are, and how long the rest is at least.
const KEYS: [(&str, usize); 30] = [
    ("sk-", 16), ("sk_live_", 10), ("sk_test_", 10), ("rk_live_", 10), ("pk_live_", 10), ("ghp_", 20), ("gho_", 20), ("ghu_", 20), ("ghs_", 20), ("ghr_", 20), ("github_pat_", 20), ("glpat-", 15), ("xoxb-", 10), ("xoxp-", 10), ("xoxa-", 10), ("xoxs-", 10), ("xoxc-", 10), ("xoxd-", 10), ("xapp-", 10), ("AKIA", 16),
    ("ASIA", 16), ("AIza", 30), ("ya29.", 20), ("hf_", 20), ("npm_", 20), ("pypi-", 20), ("dop_v1_", 20), ("SG.", 20), ("eyJ", 30), ("AGE-SECRET-KEY-", 20),
];

/// Words that a secret follows: "--password x", "TOKEN=x", "api_key: x".
const NAMES: [&str; 16] = ["password", "passwd", "passphrase", "pwd", "secret", "token", "api_key", "apikey", "api-key", "access_key", "access-key", "private_key", "private-key", "credential", "auth_key", "encryption_key"];

fn within(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '/' | '=')
}

fn is_key(word: &str) -> bool {
    KEYS.iter().any(|(start, rest)| word.strip_prefix(start).is_some_and(|r| r.len() >= *rest && r.chars().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase())))
}

/// The text with every key in it replaced, and private keys as a whole.
pub fn masked(s: &str) -> String {
    let s = without_private_keys(s);
    if !KEYS.iter().any(|(k, _)| s.contains(k)) {
        return s;
    }
    let mut out = String::with_capacity(s.len());
    let mut word = String::new();
    for c in s.chars().chain(std::iter::once('\0')) {
        if within(c) {
            word.push(c);
            continue;
        }
        // "KEY=sk-..." is one word: its value is looked at too
        let (name, value) = word.split_once('=').map_or(("", word.as_str()), |(n, v)| if v.is_empty() { ("", word.as_str()) } else { (&word[..n.len() + 1], v) });
        if is_key(value) {
            out.push_str(name);
            out.push_str("[key left out]");
        } else {
            out.push_str(&word);
        }
        word.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

fn without_private_keys(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("-----BEGIN ") {
        let after = &rest[i..];
        if !after.lines().next().is_some_and(|l| l.contains("PRIVATE KEY")) {
            out.push_str(&rest[..i + 11]);
            rest = &rest[i + 11..];
            continue;
        }
        out.push_str(&rest[..i]);
        out.push_str("[key left out]");
        rest = after.find("-----END ").and_then(|e| Some(&after[e + 9..][after[e + 9..].find("-----")? + 5..])).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Whether a command seems to hold a secret, so that it is left out as a whole. It would rather leave out one too many.
pub fn in_command(command: &str) -> bool {
    if masked(command) != command {
        return true;
    }
    let low = command.to_lowercase();
    // a name of a secret, then "=", ":" or a space, then something that is not just a variable or another option
    for n in NAMES {
        for (i, _) in low.match_indices(n) {
            let after = &command[i + n.len()..];
            let after = after.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '"' || c == '\'');
            let option = low[..i].ends_with('-');
            let value = match after.chars().next() {
                Some('=' | ':') => after[1..].trim_start(),
                Some(' ') if option => after.trim_start(),
                _ => continue,
            };
            let value = value.trim_start_matches(['"', '\'']);
            if !value.is_empty() && !value.starts_with(['$', '-', '<', '|', '>', '&', ';']) {
                return true;
            }
        }
    }
    low.contains("authorization:") && !low.contains("authorization: bearer $")
        || low.contains("bearer ") && !low.contains("bearer $")
        || address_with_password(command)
        || ["curl ", "wget ", "http "].iter().any(|c| low.contains(c)) && command.split_whitespace().zip(command.split_whitespace().skip(1)).any(|(a, b)| matches!(a, "-u" | "--user") && b.contains(':') && !b.contains(":$"))
        || ["mysql", "mariadb", "mysqldump", "sshpass"].iter().any(|c| low.contains(c)) && command.split_whitespace().any(|w| w.len() > 2 && w.starts_with("-p") && !w.starts_with("-p$"))
        || command.split(|c: char| !within(c)).any(random)
}

/// "https://me:secret@host"
fn address_with_password(s: &str) -> bool {
    s.match_indices("://").any(|(i, _)| {
        let host = s[i + 3..].split(|c: char| c == '/' || c.is_whitespace() || c == '"' || c == '\'').next().unwrap_or("");
        host.rsplit_once('@').is_some_and(|(who, _)| who.split_once(':').is_some_and(|(_, p)| !p.is_empty() && !p.starts_with('$')))
    })
}

/// A long run of mixed letters and digits, as only machines write. Names of commits and files (one case, or with
/// slashes) are not.
fn random(w: &str) -> bool {
    let w = w.rsplit('=').find(|p| !p.is_empty()).unwrap_or("");
    if w.len() < 28 || w.contains('/') || w.contains('.') {
        return false;
    }
    let n = |f: fn(&char) -> bool| w.chars().filter(f).count();
    let (up, low, digits) = (n(|c| c.is_ascii_uppercase()), n(|c| c.is_ascii_lowercase()), n(|c| c.is_ascii_digit()));
    up >= 4 && low >= 4 && digits >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    // made up, and written in two halves so that nothing takes them for real ones
    fn key() -> String {
        ["ghp_", "abcdEFGH0123456789abcdEFGH"].concat()
    }

    #[test]
    fn keys_in_a_text_are_replaced() {
        let k = key();
        assert_eq!(masked(&format!("use {k}, then run TOKEN={k} make")), "use [key left out], then run TOKEN=[key left out] make");
        assert_eq!(masked("a task-list, risk-assessment and sk-learn"), "a task-list, risk-assessment and sk-learn");
        let pem = format!("before\n-----BEGIN RSA {0} KEY-----\nAAAA\n-----END RSA {0} KEY-----\nafter", "PRIVATE");
        assert_eq!(masked(&pem), "before\n[key left out]\nafter");
        assert_eq!(masked("-----BEGIN CERTIFICATE-----\nx"), "-----BEGIN CERTIFICATE-----\nx");
    }

    #[test]
    fn commands_with_secrets_are_known() {
        let k = key();
        for c in [
            format!("export GITHUB_TOKEN={k}").as_str(), "mysql -u root -phunter2 shop", "curl -u me:hunter2 https://x.org", "curl -H 'Authorization: Bearer abc' https://x.org", "git clone https://me:hunter2@git.example/x.git", "deploy --password hunter2", "DB_PASSWORD='hunter2' ./run",
            "openssl enc -k aB3dE5fG7hJ9kL1mN3pQ5rS7tU9v",
        ] {
            assert!(in_command(c), "{c}");
        }
        for c in ["git checkout 9fceb02d0ae598e95dc970b74767f19372d61af8", "export TOKEN=$(pass show x)", "ls ~/token-store", "grep -r password src", "docker run --env-file .env app", "curl -H \"Authorization: Bearer $TOKEN\" https://x.org", "cargo test --all-features", "mkdir -p src/a"] {
            assert!(!in_command(c), "{c}");
        }
    }
}
