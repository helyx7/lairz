//! web_fetch: GET a URL with ureq and turn HTML into plain text.
use super::{arg_str, cap, ToolOut};
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// Refusal when the URL carries a secret seen in this chat (`None` = fine).
pub fn refused(a: &Value, secrets: &[String]) -> Option<ToolOut> {
    let url = a["url"].as_str()?;
    if secrets.iter().any(|s| !s.is_empty() && url.contains(s.as_str())) {
        return Some(ToolOut::err("refused: URL contains a secret from this chat"));
    }
    None
}

pub fn fetch(a: &Value) -> ToolOut {
    let url = match arg_str(a, "url") {
        Ok(u) => u.trim(),
        Err(e) => return e,
    };
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return ToolOut::err("only http:// and https:// URLs");
    }
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
    let resp = match agent.get(url).set("User-Agent", "lairz").call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => return ToolOut::err(format!("HTTP {code}")),
        Err(e) => return ToolOut::err(format!("{e}")),
    };
    let html = resp.content_type().contains("html");
    let mut body = Vec::new();
    // 5 MB is plenty for text; cap() trims what the model sees
    let _ = resp.into_reader().take(5 * 1024 * 1024).read_to_end(&mut body);
    let text = String::from_utf8_lossy(&body);
    let text = if html { html_to_text(&text) } else { text.into_owned() };
    ToolOut::ok(cap(text.as_bytes()))
}

/// Plain text from HTML: drops script/style/head noise, one line per block.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&decode(&rest[..lt]));
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else {
            rest = "";
            break;
        };
        let tag = after[..gt].trim().to_ascii_lowercase();
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        rest = &after[gt + 1..];
        if !tag.starts_with('/') && matches!(name.as_str(), "script" | "style" | "noscript" | "svg" | "title") {
            let close = format!("</{name}");
            match rest.to_ascii_lowercase().find(&close) {
                Some(i) => {
                    rest = &rest[i..];
                    if let Some(g) = rest.find('>') {
                        rest = &rest[g + 1..];
                    }
                }
                None => rest = "",
            }
            continue;
        }
        if matches!(name.as_str(), "p" | "br" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" | "pre" | "table" | "ul" | "ol") {
            out.push('\n');
        }
    }
    out.push_str(&decode(rest));
    out.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn html_to_text_drops_tags_scripts_and_decodes() {
        let h = "<html><head><style>x{}</style><script>var a=1;</script></head>\
                 <body><h1>Title</h1><p>a &amp; b &lt;c&gt;</p><p>two</p></body></html>";
        assert_eq!(html_to_text(h), "Title\na & b <c>\ntwo");
    }

    #[test]
    fn fetch_rejects_non_http() {
        let out = fetch(&json!({"url": "file:///etc/passwd"}));
        assert!(!out.ok && out.text.contains("http"));
    }
}
