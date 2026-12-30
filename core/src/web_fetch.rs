//! Fetch one public original for the shelf. Only public addresses are opened: every name is resolved first, every
//! resolved address must be public, and the connection is pinned to those addresses so a second lookup cannot move it
//! inside. Redirects are followed by hand and checked the same way. The body is kept as received; HTML also gets a
//! text-only reading copy.
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

/// A longer question is likely a pasted document.
pub const MAX_QUESTION: usize = 300;
/// One original.
const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Opening a connection to a site that is there takes far less; one that is gone does not answer at all.
pub(crate) const CONNECT_WAIT: Duration = Duration::from_secs(15);
/// Fewer letters on an HTML page: a script shell or a block page, not the article.
const THIN_TEXT: usize = 200;
const MAX_REDIRECTS: usize = 10;
const USER_AGENT: &str = "Mozilla/5.0 (compatible; library-web/1.0)";

/// What must never leave the library inside a question (name, pattern). Matched case-insensitively.
const OUTBOUND: [(&str, &str); 6] = [
    (
        "비밀값 모양",
        r"\b(?:sk|pk|ghp|gho|glpat|xox[abpr])[-_][A-Za-z0-9_-]{10,}|\bAKIA[A-Z0-9]{12,}|\beyJ[\w-]{10,}\.[\w-]{10,}|\b(?:password|passwd|secret|token|api[_-]?key)\s*[=:]\s*\S+",
    ),
    (
        "긴 무작위 값",
        r"\b[A-Fa-f0-9]{32,}\b|\b[A-Za-z0-9+_-]{40,}={0,2}(?:[^\w/]|$)",
    ),
    (
        "접속 주소",
        r"\b(?:postgres(?:ql)?|mysql|redis|mongodb|amqp)(?:\+\w+)?://|\b\w+://[^\s/@]+:[^\s/@]+@",
    ),
    (
        "내부 주소",
        r"\b(?:10\.\d{1,3}\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3}|127\.\d{1,3}\.\d{1,3}\.\d{1,3}|localhost)\b",
    ),
    (
        "파일 경로",
        r#"(?:^|[\s"'(])(?:~|/(?:home|mnt|root|etc|srv|var|opt|tmp|usr|Users))/|\b[A-Za-z]:\\"#,
    ),
    ("이메일", r"[\w.+-]+@[\w-]+\.[\w.-]+"),
];

fn outbound() -> &'static [(&'static str, Regex)] {
    static RULES: OnceLock<Vec<(&str, Regex)>> = OnceLock::new();
    RULES.get_or_init(|| {
        OUTBOUND
            .iter()
            .map(|(name, p)| (*name, Regex::new(&format!("(?i){p}")).expect("bundled rule")))
            .collect()
    })
}

pub(crate) fn rule_hits(rules: Option<&Value>, text: &str) -> Result<Vec<String>> {
    let mut hits = Vec::new();
    for (name, pattern) in rules.and_then(Value::as_object).into_iter().flatten() {
        let pattern = pattern.as_str().ok_or_else(|| format!("rule {name} is not a pattern"))?;
        let re = Regex::new(&format!("(?i){pattern}")).map_err(|e| format!("rule {name}: {e}"))?;
        if re.is_match(text) {
            hits.push(name.clone());
        }
    }
    Ok(hits)
}

/// Why this question must stay inside, or None. `row` is the library's registry row: its save_block and
/// options.web_block add to the built-in rules.
pub fn outbound_block(question: &str, row: &Map<String, Value>) -> Result<Option<String>> {
    let len = question.chars().count();
    if len > MAX_QUESTION {
        return Ok(Some(format!("질문 {len}자 > {MAX_QUESTION}자 — 문서를 붙인 질문으로 본다")));
    }
    let mut hits: Vec<String> = outbound()
        .iter()
        .filter(|(_, re)| re.is_match(question))
        .map(|(name, _)| name.to_string())
        .collect();
    hits.extend(rule_hits(row.get("save_block"), question)?);
    hits.extend(rule_hits(row.get("options").and_then(|o| o.get("web_block")), question)?);
    Ok((!hits.is_empty()).then(|| format!("감지: {}", hits.join("|"))))
}

/// A source URL may be long, but it must not carry what the built-in rules or the library's save rules refuse.
pub fn url_block(url: &str, row: &Map<String, Value>) -> Result<Option<String>> {
    if outbound().iter().any(|(_, re)| re.is_match(url)) {
        return Ok(Some("source URL contains private information".into()));
    }
    if !rule_hits(row.get("save_block"), url)?.is_empty() {
        return Ok(Some("source URL blocked by destination rules".into()));
    }
    Ok(None)
}

/// Whether an address may be opened from inside: globally routable unicast only.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_unspecified()
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || a == 0
                || (a == 100 && (64..128).contains(&b)) // shared address space
                || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
                || (a == 198 && (b == 18 || b == 19)) // benchmarking
                || a >= 240) // reserved
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let s = v6.segments();
            !(v6.is_unspecified()
                || v6.is_loopback()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64
                || (s[0] == 0x2002)) // 6to4 can carry any IPv4
        }
    }
}

/// The checked public addresses of a URL, or why it must not be opened.
pub fn public_endpoints(url: &url::Url) -> std::result::Result<Vec<SocketAddr>, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("http(s) 주소 아님".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("주소에 계정이 있음".into());
    }
    let host = match url.host() {
        Some(url::Host::Domain(d)) => d.to_string(),
        Some(url::Host::Ipv4(ip)) => ip.to_string(),
        Some(url::Host::Ipv6(ip)) => ip.to_string(),
        None => return Err("http(s) 주소 아님".into()),
    };
    let port = url.port_or_known_default().ok_or("http(s) 주소 아님")?;
    let addrs: Vec<SocketAddr> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .collect();
    if addrs.is_empty() {
        return Err("no public endpoint".into());
    }
    if addrs.iter().any(|a| !public_ip(a.ip())) {
        return Err("내부 주소 또는 비공개 대상".into());
    }
    Ok(addrs)
}

/// Why this address must not be opened, or None. Addresses come from outside and the fetch runs inside.
#[cfg(test)]
pub fn why_not_fetch(url: &str) -> Option<String> {
    match url::Url::parse(url) {
        Err(e) => Some(format!("주소 해석 실패: {e}")),
        Ok(u) => public_endpoints(&u).err(),
    }
}

/// How the fetch may open an address: the public check (production) or a test's own rule with plain resolution.
pub type Guard = dyn Fn(&url::Url) -> std::result::Result<Vec<SocketAddr>, String> + Send + Sync;

/// The guard the commands use: the public check. Debug builds (the test binaries) also honour
/// BENEDICT_TEST_WEB_HOST=<name>=<ip:port>: that one name opens the fixture server and every other address is
/// refused, so tests run offline while the URL and question rules still see an ordinary public name.
/// Release builds never compile that branch.
pub fn guard() -> Box<Guard> {
    #[cfg(debug_assertions)]
    if let Some((name, addr)) = std::env::var("BENEDICT_TEST_WEB_HOST")
        .ok()
        .and_then(|v| v.split_once('=').map(|(n, a)| (n.to_string(), a.parse::<SocketAddr>().ok())))
        .and_then(|(n, a)| a.map(|a| (n, a)))
    {
        return Box::new(move |u: &url::Url| {
            if u.host_str() != Some(name.as_str()) || u.port_or_known_default() != Some(addr.port()) {
                return Err("outside fixture".into());
            }
            Ok(vec![addr])
        });
    }
    Box::new(public_endpoints)
}

pub struct Received {
    pub status: u16,
    pub final_url: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// One whole body, following redirects by hand. Every hop is checked by `guard` and pinned to the addresses it
/// approved, without proxies.
/// It is given up past the time originals took here (`waits`).
pub fn receive(url: &str, guard: &Guard) -> Result<Received> {
    const KIND: &str = "web original";
    let (limit, began) = (crate::waits::plan(KIND), Instant::now());
    let got = receive_within(url, guard, limit.map(|l| began + l));
    let cut = got.is_err() && limit.is_some_and(|l| began.elapsed() >= l);
    if got.is_ok() || cut {
        crate::waits::keep(KIND, began.elapsed(), cut);
    }
    if cut { Err(format!("{}초 넘음", began.elapsed().as_secs())) } else { got }
}

fn receive_within(url: &str, guard: &Guard, deadline: Option<Instant>) -> Result<Received> {
    let mut current = url::Url::parse(url).map_err(|e| format!("주소 해석 실패: {e}"))?;
    for _ in 0..=MAX_REDIRECTS {
        let addrs = guard(&current)?;
        let host = current.host_str().ok_or("http(s) 주소 아님")?.to_string();
        let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        if left.is_some_and(|l| l.is_zero()) {
            return Err("시간 넘음".into());
        }
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&host, &addrs)
            .connect_timeout(CONNECT_WAIT)
            .timeout(left)
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| e.to_string())?;
        let response = client
            .get(current.clone())
            .header("Accept", "*/*")
            .send()
            .map_err(|e| e.without_url().to_string())?;
        let status = response.status();
        if status.is_redirection() {
            let next = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| format!("HTTP {} 넘겨주기에 주소 없음", status.as_u16()))?;
            let next = current.join(next).map_err(|e| format!("넘겨준 주소 막음: {e}"))?;
            if let Err(why) = guard(&next) {
                return Err(format!("넘겨준 주소 막음: {why}"));
            }
            current = next;
            continue;
        }
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let final_url = response.url().to_string();
        let mut body = Vec::new();
        response
            .take(MAX_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        if body.len() as u64 > MAX_BYTES {
            return Err(format!("{MAX_BYTES}B 넘음"));
        }
        return Ok(Received { status: status.as_u16(), final_url, content_type, body });
    }
    Err(format!("넘겨주기 {MAX_REDIRECTS}번 넘음"))
}

/// Shelf file extension by media type.
fn extension(kind: &str) -> &'static str {
    match kind {
        "text/html" | "application/xhtml+xml" => ".html",
        "application/pdf" => ".pdf",
        "text/plain" => ".txt",
        "text/markdown" => ".md",
        "text/csv" => ".csv",
        "application/json" => ".json",
        "application/xml" | "text/xml" => ".xml",
        _ => ".bin",
    }
}

/// The page's text in its declared charset (header first, then the page's own meta), UTF-8 otherwise.
pub fn decode(data: &[u8], content_type: &str) -> String {
    static HEADER: OnceLock<Regex> = OnceLock::new();
    static META: OnceLock<Regex> = OnceLock::new();
    let header = HEADER.get_or_init(|| Regex::new(r"(?i)charset=([\w-]+)").unwrap());
    let meta = META.get_or_init(|| Regex::new(r#"(?i)charset=["']?([\w-]+)"#).unwrap());
    let head: String = data.iter().take(4096).map(|&b| b as char).collect(); // latin-1 view, like the old reader
    let label = header
        .captures(content_type)
        .or_else(|| meta.captures(&head))
        .map(|c| c[1].to_string());
    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode_without_bom_handling(data).0.into_owned()
}

const SKIP: [&str; 5] = ["script", "style", "noscript", "template", "svg"];
const BLOCK: [&str; 23] = [
    "p", "div", "br", "li", "tr", "td", "th", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "title",
    "header", "footer", "pre", "blockquote", "ul", "ol", "table",
];

/// Decode the few character references a reading copy needs; anything else stays as written.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    static REF: OnceLock<Regex> = OnceLock::new();
    let re = REF.get_or_init(|| Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z]+);").unwrap());
    re.replace_all(text, |c: &regex::Captures| {
        let name = &c[1];
        let ch = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = name.strip_prefix('#') {
            dec.parse().ok().and_then(char::from_u32)
        } else {
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => None,
            }
        };
        ch.map(String::from).unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

/// The text of an HTML page: script, style and similar bodies dropped, block tags as line breaks, runs of spaces
/// folded, blank lines removed.
pub fn page_text(data: &[u8], content_type: &str) -> String {
    let html = decode(data, content_type);
    let mut parts = String::new();
    let mut skipping = 0usize;
    let mut rest = html.as_str();
    while let Some(lt) = rest.find('<') {
        if skipping == 0 {
            parts.push_str(&unescape(&rest[..lt]));
        }
        rest = &rest[lt..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map(|e| &rest[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(gt) = rest.find('>') else {
            if skipping == 0 {
                parts.push_str(rest);
            }
            rest = "";
            break;
        };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if SKIP.contains(&name.as_str()) {
            if closing {
                skipping = skipping.saturating_sub(1);
            } else if !tag.ends_with('/') {
                skipping += 1;
            }
        }
        if BLOCK.contains(&name.as_str()) {
            parts.push('\n');
        }
    }
    if skipping == 0 {
        parts.push_str(&unescape(rest));
    }
    static SPACES: OnceLock<Regex> = OnceLock::new();
    let spaces = SPACES.get_or_init(|| Regex::new(r"[ \t\r\x0c\x0b]+").unwrap());
    let mut out = String::new();
    for line in parts.split('\n') {
        let line = spaces.replace_all(line, " ");
        let line = line.trim();
        if !line.is_empty() {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out.is_empty() {
        out.push('\n');
    }
    out
}

/// Write once: a file with this hash already holds these bytes, and shelf files are not replaced.
fn keep(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    match fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut f) => f.write_all(data).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.to_string()),
    }
    let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size != data.len() as u64 {
        return Err(format!("서가 파일 크기 불일치: {}", path.display()));
    }
    Ok(())
}

/// One URL -> its shelf record. A URL not received says why instead of having a hash.
pub fn shelve(url: &str, note: &str, folder: &Path, guard: &Guard, fetched_at: &str) -> Value {
    let mut rec = json!({"url": url, "note": note, "fetched_at": fetched_at});
    let got = match receive(url, guard) {
        Ok(got) => got,
        Err(why) => {
            if let Some(code) = why.strip_prefix("HTTP ").and_then(|c| c.parse::<u16>().ok()) {
                rec["status"] = json!(code);
            }
            rec["error"] = json!(why.chars().take(200).collect::<String>());
            return rec;
        }
    };
    if got.body.is_empty() {
        rec["status"] = json!(got.status);
        rec["error"] = json!("빈 본문");
        return rec;
    }
    let digest = format!("{:x}", Sha256::digest(&got.body));
    let kind = got.content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ext = extension(&kind);
    let path = folder.join(format!("{digest}{ext}"));
    if let Err(why) = keep(&path, &got.body) {
        rec["error"] = json!(why);
        return rec;
    }
    let (mut text_path, mut thin) = (Value::Null, false);
    if ext == ".html" {
        let text = page_text(&got.body, &got.content_type);
        let tp = folder.join(format!("{digest}.txt"));
        if let Err(why) = keep(&tp, text.as_bytes()) {
            rec["error"] = json!(why);
            return rec;
        }
        thin = text.chars().count() < THIN_TEXT;
        text_path = json!(tp.display().to_string());
    } else if kind.starts_with("text/") || kind == "application/json" || kind == "application/xml" {
        text_path = json!(path.display().to_string());
    }
    let obj = rec.as_object_mut().unwrap();
    obj.insert("final_url".into(), json!(got.final_url));
    obj.insert("status".into(), json!(got.status));
    obj.insert("content_type".into(), json!(got.content_type));
    obj.insert("bytes".into(), json!(got.body.len()));
    obj.insert("sha256".into(), json!(digest));
    obj.insert("path".into(), json!(path.display().to_string()));
    obj.insert("text_path".into(), text_path);
    obj.insert("thin".into(), json!(thin));
    rec
}

/// Apply the outbound policy and stage an agent-selected original.
pub fn agent_original(row: &Map<String, Value>, query: &str, url: &str, stage: &Path, guard: &Guard) -> Result<Value> {
    let query = query.trim();
    if query.is_empty() {
        return Err("provide the public search question".into());
    }
    if let Some(why) = outbound_block(query, row)? {
        return Err(why);
    }
    if let Some(why) = url_block(url, row)? {
        return Err(why);
    }
    let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let record = shelve(url, "", stage, guard, &now);
    if record.get("sha256").is_none() {
        return Err(format!(
            "could not archive the original: {}",
            record["error"].as_str().unwrap_or("unknown")
        ));
    }
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn outbound_rules_refuse_private_words_and_long_questions() {
        let r = row(json!({"save_block": {"reserved": "unreleased"}, "options": {"web_block": {"local draft": "unpublished"}}}));
        for q in [
            "unpublished exhibit",
            "unreleased schedule",
            "sample@example.invalid",
            "password=fixture-value",
            "open ~/sample-notes",
            "reference to localhost",
            "postgresql://example.invalid/fixture",
            &"a".repeat(32),
            &"x".repeat(301),
        ] {
            assert!(outbound_block(q, &r).unwrap().is_some(), "{q}");
        }
        assert!(outbound_block("When do the exhibition doors open?", &r).unwrap().is_none());
        assert!(outbound_block("전시 행사 꽃 주문 사이트 비용", &r).unwrap().is_none());
    }

    #[test]
    fn only_public_addresses_open() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.0.1", "169.254.1.1", "100.64.0.1", "0.0.0.0",
                   "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "2001:db8::1"] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            assert!(public_ip(ip.parse().unwrap()), "{ip}");
        }
        for url in ["file:demo.txt", "http://localhost/", "https://demo@example.org/private", "http://127.0.0.1/"] {
            assert!(why_not_fetch(url).is_some(), "{url}");
        }
    }

    #[test]
    fn reading_copy_drops_scripts_and_keeps_text_in_its_charset() {
        let html = b"<html><head><style>invisible-style</style><title>Exhibition</title></head><body><script>invisible-script</script><p>The exhibition opens at nine &amp; ends.</p><!-- hidden --></body></html>";
        let text = page_text(html, "text/html");
        assert!(text.contains("Exhibition") && text.contains("opens at nine & ends."));
        assert!(!text.contains("invisible") && !text.contains("hidden"));
        assert!(page_text(b"<meta charset='iso-8859-1'><p>caf\xe9</p>", "text/html").contains("café"));
        let euc_kr = [0xc8u8, 0xad, 0xc8, 0xaf]; // 화환
        assert!(page_text(&euc_kr, "text/html; charset=euc-kr").contains("화환"));
    }
}
