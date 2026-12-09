//! Secret masking for the chat view. Only what is drawn is masked: the
//! stored messages keep the real text, the model gets it unchanged (it runs
//! locally). `mask` also returns the raw secrets it found, so `web_fetch`
//! can refuse a URL that carries one of them.
use regex::Regex;
use std::sync::OnceLock;

/// What a masked secret is shown as.
pub const MASK: &str = "•••masked•••";

/// One pattern: `pre` is kept visible, `val` is the secret (may be empty).
/// `check`: the value must also look like a credential (see `plausible`).
struct Pat {
    re: Regex,
    check: bool,
}

/// A key=value value is masked unless it is too short or (unquoted) looks like
/// code: brackets or operators, a dotted path of digit-free identifiers
/// (`self.cfg.token`), or, after `:` only, one Capitalized word (`String`).
fn maskable(v: &str, sep: &str, quoted: bool) -> bool {
    if v.chars().count() < 6 {
        return false;
    }
    if quoted {
        // a quoted value is a string the user typed: always masked
        return true;
    }
    if v.chars().any(|c| "()[]{};<>".contains(c)) {
        return false;
    }
    let ident = |p: &str| {
        p.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && p.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
    };
    let dotted = v.contains('.') && v.split('.').all(ident);
    let capitalized = sep == ":" && v.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && v.chars().all(|c| c.is_ascii_alphabetic());
    !(dotted || capitalized)
}

fn pats() -> &'static [Pat] {
    static PATS: OnceLock<Vec<Pat>> = OnceLock::new();
    PATS.get_or_init(|| {
        let src: [(&str, bool); 8] = [
            // JWT: three base64url parts, always masked
            (r"(?P<pre>)(?P<val>eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,})", false),
            // private key blocks: BEGIN line through END line, or to the end of the text
            (r"(?s)(?P<pre>)(?P<val>-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z))", false),
            (r"(?P<pre>)(?P<val>gh[pousr]_[A-Za-z0-9]{20,})", false),
            (r"(?P<pre>)(?P<val>github_pat_\w{20,})", false),
            (r"(?P<pre>)(?P<val>sk-[A-Za-z0-9_-]{20,})", false),
            (r"(?P<pre>)(?P<val>xox[abp]-\S+)", false),
            (r"(?P<pre>)(?P<val>AKIA[0-9A-Z]{16})", false),
            // key = value: only the value is masked (up to whitespace or a closing quote)
            // a quoted value runs to its closing quote on the same line (spaces included);
            // without one, the value is read up to whitespace as an unquoted one
            (r#"(?i)(?P<pre>(?:password|passwd|token|secret|api_key)\s*(?P<sep>[=:])\s*)(?:"(?P<dq>[^"\n]*)"|'(?P<sq>[^'\n]*)'|(?P<val>["']?[^\s"']+))"#, true),
        ];
        src.iter().map(|(p, check)| Pat { re: Regex::new(p).expect("secret pattern"), check: *check }).collect()
    })
}

/// Masked text, and the raw secret values that were hidden (in order found).
pub fn mask(s: &str) -> (String, Vec<String>) {
    let mut text = s.to_string();
    let mut found: Vec<String> = Vec::new();
    for p in pats() {
        if !p.re.is_match(&text) {
            continue;
        }
        let out = p.re.replace_all(&text, |c: &regex::Captures| {
            // a quoted value keeps its quotes; the text inside them is the secret
            let (quote, val) = match (c.name("dq"), c.name("sq")) {
                (Some(m), _) => ("\"", m.as_str()),
                (None, Some(m)) => ("'", m.as_str()),
                _ => ("", c.name("val").map_or("", |m| m.as_str())),
            };
            let sep = c.name("sep").map_or("", |m| m.as_str());
            // already masked (a JWT or key block matched first): nothing new
            if val == MASK || (p.check && !maskable(val, sep, !quote.is_empty())) {
                // looks like code or prose: leave the text as it is
                return c[0].to_string();
            }
            if !val.is_empty() && !found.iter().any(|f| f == val) {
                found.push(val.to_string());
            }
            format!("{}{quote}{MASK}{quote}", c.name("pre").map_or("", |m| m.as_str()))
        });
        text = out.into_owned();
    }
    (text, found)
}

/// Masked text only (for drawing).
pub fn shown(s: &str) -> String {
    mask(s).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_gh_token() {
        let tok = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let (out, found) = mask(&format!("token is {tok} ok"));
        assert!(!out.contains(&tok), "{out}");
        assert!(out.contains(MASK), "{out}");
        assert_eq!(found, vec![tok]);
    }

    #[test]
    fn mask_private_key_block() {
        let s = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nAAAAB3Nza\nxyz\n-----END OPENSSH PRIVATE KEY-----\nafter";
        let (out, found) = mask(s);
        assert_eq!(out, format!("before\n{MASK}\nafter"));
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("AAAAB3Nza"));
    }

    #[test]
    fn mask_private_key_without_end_runs_to_text_end() {
        let (out, _) = mask("x -----BEGIN PRIVATE KEY-----\nabc\ndef");
        assert_eq!(out, format!("x {MASK}"));
    }

    #[test]
    fn no_false_positive_on_prose() {
        let s = "the password field is empty";
        assert_eq!(mask(s), (s.to_string(), vec![]));
    }

    #[test]
    fn mask_password_value_only() {
        let (out, found) = mask("password=hunter2xyz123");
        assert_eq!(out, format!("password={MASK}"));
        assert_eq!(found, vec!["hunter2xyz123".to_string()]);
    }

    #[test]
    fn code_is_not_masked() {
        for s in ["token = parser.next()", "token: String", "let secret = get_secret();", "self.token = None;", "password: the"] {
            assert_eq!(mask(s), (s.to_string(), vec![]), "{s}");
        }
    }

    #[test]
    fn quoted_key_value_is_masked() {
        let (out, found) = mask(r#"api_key="a1b2c3d4e5f6g7h8""#);
        assert_eq!(out, format!(r#"api_key="{MASK}""#));
        assert_eq!(found, vec!["a1b2c3d4e5f6g7h8".to_string()]);
    }

    #[test]
    fn short_key_value_is_not_a_secret() {
        // under 12 characters: not masked, not recorded
        assert_eq!(mask("token: x"), ("token: x".to_string(), vec![]));
        assert_eq!(mask("secret=1"), ("secret=1".to_string(), vec![]));
    }

    #[test]
    fn real_short_and_plain_secrets_are_masked() {
        for (s, v) in [
            ("password=hunter2", "hunter2"),
            ("password=Sup3r!Secret", "Sup3r!Secret"),
            ("token: correcthorsebatterystaple", "correcthorsebatterystaple"),
            (r#"api_key="a1b2c3d4e5f6g7h8""#, "a1b2c3d4e5f6g7h8"),
        ] {
            let (out, found) = mask(s);
            assert!(!out.contains(v), "{s} -> {out}");
            assert!(found.iter().any(|f| f == v), "{s} -> {found:?}");
        }
    }

    #[test]
    fn code_shapes_are_not_masked() {
        for s in [
            "token = parser.next()",
            "token: String",
            "let secret = get_secret();",
            "the password field is empty",
            "token: Option<String>",
            "self.token = self.cfg.token",
        ] {
            assert_eq!(mask(s), (s.to_string(), vec![]), "{s}");
        }
    }

    #[test]
    fn quoted_value_with_spaces_is_masked_whole() {
        let (out, found) = mask(r#"password="correct horse battery""#);
        assert_eq!(out, format!(r#"password="{MASK}""#));
        assert!(!out.contains("correct") && !out.contains("horse") && !out.contains("battery"), "{out}");
        assert_eq!(found, vec!["correct horse battery".to_string()]);
    }

    #[test]
    fn dotted_value_with_digit_is_masked() {
        let (out, _) = mask("password=pass.word1");
        assert_eq!(out, format!("password={MASK}"));
    }

    #[test]
    fn equals_then_capitalized_word_is_masked() {
        let (out, _) = mask("password=Sunshine");
        assert_eq!(out, format!("password={MASK}"));
    }

    #[test]
    fn jwt_is_always_masked() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.abcDEF123xyz";
        let (out, found) = mask(&format!("bearer {jwt} end"));
        assert_eq!(out, format!("bearer {MASK} end"));
        assert_eq!(found, vec![jwt.to_string()]);
    }

    #[test]
    fn type_annotation_and_member_access_are_not_masked() {
        for s in ["password: String", "token = self.cfg.token"] {
            assert_eq!(mask(s), (s.to_string(), vec![]), "{s}");
        }
    }

    #[test]
    fn quoted_value_does_not_cross_lines() {
        let s = "token: \"\nnormal line one\nnormal line two \"x\"";
        assert_eq!(mask(s), (s.to_string(), vec![]));
    }

    #[test]
    fn unclosed_quote_falls_back_to_plain_value() {
        let (out, found) = mask(r#"password="hunter2abc"#);
        assert_eq!(out, format!("password={MASK}"));
        assert_eq!(found, vec!["\"hunter2abc".to_string()]);
    }
}
