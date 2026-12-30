//! Take secret values (tokens, API keys, passwords, private keys) out of text before a library or the courier keeps it.
//! A shell puts a variable's value into a command before the courier sees it, so what was typed as $TOKEN arrives as
//! the value itself. The shape alone does not tell a token from a commit number (both can be forty hex digits), so a
//! value is known by what stands before it: a header, a name such as API_KEY, a flag, or a prefix its issuer gives it.
//! The courier builds this same file (courier/src/main.rs).

use regex::{Captures, Regex};
use std::sync::OnceLock;

pub const LABEL: &str = "[비밀값]";

/// A last part that makes a name such as TOKEN_FILE say where or how much, not the secret itself.
const NOT_A_SECRET: [&str; 18] = [
    "id", "ids", "file", "path", "dir", "url", "sha", "sha256", "hash", "count", "limit", "name", "len", "length", "type", "env", "ttl",
    "budget",
];

struct Rule {
    find: Regex,
    /// The value must hold a letter and a digit: words (token: required) and counts (token: 12000000) stay.
    mixed: bool,
}

fn rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        const VALUE: &str = r"(?P<v>[A-Za-z0-9!#%+./:=?@^_~-]{8,})";
        // Quotes and the backslashes that JSON or a shell puts before them.
        const Q: &str = r#"["'\x60*\\]*"#;
        const WORD: &str = r"(?:api[_-]?key|access[_-]?key|secret[_-]?key|private[_-]?key|token|secret|passwd|password|passphrase)";
        let rule = |pattern: String, mixed: bool| Rule { find: Regex::new(&pattern).expect("a fixed pattern"), mixed };
        vec![
            rule(
                r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----(?P<v>(?:\\n|\s)+[A-Za-z0-9+/=]{40,}[A-Za-z0-9+/=\s\\]*)".into(),
                false,
            ),
            rule(r#"://[^/\s:@"']*:(?P<v>[^/\s@"'$<>{}()\[\]*]{3,})@"#.into(), false),
            rule(format!(r"(?i)authorization{Q}\s*[:=]\s*{Q}(?:(?:token|bearer|basic)\s+)?{VALUE}"), true),
            rule(r"(?i)\bbearer\s+(?P<v>[A-Za-z0-9+/=._~-]{16,})".into(), true),
            rule(format!(r"(?i)(?P<name>[A-Za-z0-9_-]*{WORD}(?:[_-][A-Za-z0-9_-]*)?){Q}\s*[:=]\s*{Q}{VALUE}"), true),
            rule(format!(r"(?P<name>\b[A-Z][A-Z0-9_]*_(?:KEY|PAT|PW)(?:_[A-Z0-9_]+)?){Q}\s*[:=]\s*{Q}{VALUE}"), true),
            // A password in an environment assignment may be a plain word.
            rule(r#"\b[A-Z][A-Z0-9_]*(?:PASSWORD|PASSWD|PASSPHRASE)=["'\\]*(?P<v>[A-Za-z][^\s"'\\$(){}<>\[\]]{7,})"#.into(), false),
            rule(format!(r"(?i)--[a-z-]*{WORD}{Q}\s+{Q}{VALUE}"), true),
            rule(format!(r"(?:\s|')(?:-u|--user){Q}[\s=]+{Q}[^\s:'\x22\\]+:{VALUE}"), true),
            rule(
                format!(r"(?:비밀번호|패스워드|비번|암호)\s?값?(?:(?:은|는|이|가)\s*[:=]?|\s*[:=]|\s*['\x22\x60*\\])\s*{Q}{VALUE}"),
                true,
            ),
            // These words are also said of other things (design tokens, a token's file), so a longer value is asked for.
            rule(
                r"(?:토큰|비밀값|인증키|비밀키|(?i:api) ?키)\s?값?(?:(?:은|는|이|가)\s*[:=]?|\s*[:=])\s*['\x22\x60*\\]*(?P<v>[A-Za-z0-9!#%+./:=?@^_~-]{16,})".into(),
                true,
            ),
            rule(
                r"(?:^|\\[ntr]|[^A-Za-z0-9_/-])(?P<v>(?:csk-|sk-|sk_live_|sk_test_|rk_live_|xapp-|pk-lf-|gh[opsu]_|github_pat_|glpat-|xox[abeprs]-|AKIA|AIza|hf_|lsv2_)[A-Za-z0-9_-]{16,})".into(),
                true,
            ),
            rule(r"\b(?P<v>npm_[A-Za-z0-9]{36})\b".into(), true),
            rule(r"hooks\.slack\.com/services/(?P<v>[A-Za-z0-9/_-]{20,})".into(), true),
            // A bot's token: its number, a colon and 35 characters.
            rule(r"\b(?:bot)?(?P<v>[0-9]{8,10}:[A-Za-z0-9_-]{35})(?:[^A-Za-z0-9_-]|$)".into(), true),
        ]
    })
}

/// `notes_24.md`, `app.layout.v1`: a short lower-case last part after a dot.
fn is_file_name(value: &str) -> bool {
    value.rsplit_once('.').is_some_and(|(_, last)| {
        (1..=5).contains(&last.len())
            && last.starts_with(|c: char| c.is_ascii_lowercase())
            && last.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

fn is_secret(found: &Captures, rule: &Rule, text: &str) -> bool {
    let value = &found["v"];
    if let Some(name) = found.name("name") {
        let last = name.as_str().rsplit(['_', '-']).next().unwrap_or("").to_ascii_lowercase();
        if NOT_A_SECRET.contains(&last.as_str()) {
            return false;
        }
    }
    if !rule.mixed {
        return value.bytes().any(|b| b.is_ascii_alphanumeric());
    }
    // A path, an address or a call (token = read_v2(…)) is where a secret comes from, not the secret.
    let end = found.name("v").map_or(0, |v| v.end());
    !value.starts_with(['/', '.', '~', '_', '-'])
        && !is_file_name(value)
        && !value.starts_with("http")
        && !text[end..].starts_with('(')
        && value.bytes().any(|b| b.is_ascii_digit())
        && value.bytes().any(|b| b.is_ascii_alphabetic())
}

/// The text with every secret value it names replaced by the label; everything else stays as written.
pub fn mask(text: &str) -> String {
    let mut out = text.to_owned();
    for rule in rules() {
        let mut next = String::new();
        let mut done = 0;
        for found in rule.find.captures_iter(&out) {
            let value = found.name("v").expect("every rule names its value");
            if is_secret(&found, rule, &out) {
                next.push_str(&out[done..value.start()]);
                next.push_str(LABEL);
                done = value.end();
            }
        }
        if done > 0 {
            next.push_str(&out[done..]);
            out = next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up values: no service ever gave them out.
    const HEX: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";

    #[test]
    fn a_value_named_by_what_stands_before_it_is_masked() {
        for text in [
            "curl -H 'Authorization: token @'",
            "'curl' '-s' '-H' 'Authorization: token @' 'http://git/api'",
            "bash -c 'curl -H '\\''Authorization: Bearer @'\\'''",
            r#"{\"Authorization\": \"token @\"}"#,
            r#"curl -s -m 30 -H \"X-API-Key: @\" http://a"#,
            "SERVICE_TOKEN=@ run",
            "export SERVICE_TOKEN_BOT=\"@\"",
            "SOME_PAT=@",
            r#"{"password":"@"}"#,
            "tool --token @ --all",
            "'tool' '--api-key' '@'",
            "curl -u me:@ http://a",
            "git clone https://me:@@git.example.com/a.git",
            "토큰은 `@`입니다",
            "비밀번호는 **@**",
            "비밀번호: @",
            "비밀번호 '@'",
            "API 키 = @",
        ] {
            let masked = mask(&text.replacen('@', HEX, 1));
            assert!(!masked.contains(HEX), "{text} -> {masked}");
            assert_eq!(masked, text.replacen('@', LABEL, 1), "the rest stays");
            assert_eq!(mask(&masked), masked, "masking again changes nothing");
        }
    }

    #[test]
    fn an_issuers_prefix_is_enough() {
        assert_eq!(mask("key sk_live_a1b2c3d4e5f6a7b8c9d0 x"), "key [비밀값] x");
        assert_eq!(mask("key xapp-1-A1B2C3-a1b2c3d4e5f6 x"), "key [비밀값] x");
        assert_eq!(mask("redis://:correct-horse@host/0"), "redis://:[비밀값]@host/0");
        assert_eq!(mask("DB_PASSWORD=correcthorse run"), "DB_PASSWORD=[비밀값] run");
        assert_eq!(mask("DB_PASSWORD=$OTHER_PASSWORD DB_PASSWORD=\"$(cat file)\""), "DB_PASSWORD=$OTHER_PASSWORD DB_PASSWORD=\"$(cat file)\"");
        assert_eq!(mask("질문: csk-a1b2c3d4e5f6a7b8c9d0 답"), "질문: [비밀값] 답");
        assert_eq!(mask("줄\\nghp_a1b2c3d4e5f6a7b8c9d0"), "줄\\n[비밀값]");
        let key = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----", "Ab1+".repeat(16));
        assert!(!mask(&key).contains("Ab1+"));
    }

    #[test]
    fn text_that_is_not_a_secret_stays() {
        for text in [
            &format!("commit {HEX}"),
            &format!("git show {HEX}:core/src/main.rs"),
            &format!("sha256 {HEX} → 기록 12"),
            &format!("TOKEN_SHA256={HEX}"),
            "SERVICE_TOKEN_FILE=/run/secrets/token1",
            "curl -H \"Authorization: token $SERVICE_TOKEN1\"",
            "SERVICE_TOKEN=\"${SERVICE_TOKEN_2024:?}\"",
            "max_tokens: 120000000 tokens=12000000",
            "token: required, password: \"something\"",
            "let token = read_token2(path)",
            "토큰은 SERVICE_TOKEN_NAME이고 비밀값은 ~/garden2/values.env에 있다",
            "비밀값 88건, 기록 122634",
            "토큰은 read_token_in_12.sh가 읽고, 봇 토큰 `feature-branch/run-12-tokens`",
            "디자인 토큰\" garden/202612_a 비밀번호_바꾸는_법과_비밀번호_12_1ab2345c67d8.md",
            "DRAFT_STORE_KEY = \"garden.homeLayout.v1\"",
            "http://example.com/post/sk-2024-1abcd23e-4567890",
            "postgresql://app:...@db postgres(ql)?://[^:]+:[^@]+@",
            "task-a1b2c3d4e5f6a7b8c9d0 risk-a1b2c3d4e5f6a7b8c9",
            "http://127.0.0.1:3000/a@b docker run -u 1000:1000 x",
        ] {
            assert_eq!(mask(text), *text);
        }
    }
}
