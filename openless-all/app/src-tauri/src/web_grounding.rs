//! Lightweight Grounded Web Search for `✦ AI` Voice Commands (`web_grounding.rs`).
//!
//! Pure leaf module (depends ONLY on `crate::types`):
//! - Detects when an unselected `✦ AI` voice command asks for live/external facts;
//! - Queries fast public endpoints concurrently (`<= 2.6s` hard timeout, zero API key)
//!   with domestic + international fallback and silent empty degradation when offline;
//! - Formats clean reference context so LLM output stays factual while `[≡→ 净文填入]`
//!   inserts citation-free prose into the user's active document.

use std::collections::HashSet;
use std::time::Duration;

use crate::types::WebCitation;

const SEARCH_TIMEOUT_MS: u64 = 2_600;
const MAX_CITATIONS: usize = 4;

/// Detects whether a spoken `✦ AI` command (with no text selection) is asking to
/// look up real-world / live / external facts, returning a cleaned search query.
pub fn detect_web_search_query(instruction: &str) -> Option<String> {
    let trimmed = instruction.trim();
    if trimmed.chars().count() < 4 {
        return None;
    }
    let lower = trimmed.to_lowercase();

    // Pure creative/drafting commands without explicit lookup intent should not wait on search.
    let pure_drafting = [
        "写一封", "写一段", "起草", "拟一封", "帮我回复", "翻译成", "改写成", "润色",
        "draft a ", "write a ", "translate ",
    ];
    let explicit_lookup = [
        "查一下", "搜一下", "搜索", "帮我查", "帮我搜", "联网", "查询", "查查",
        "找一下", "查一查", "搜一搜", "search for ", "look up ", "find out ",
    ];
    let factual_signals = [
        "最新", "今天", "明天", "这周末", "周末", "今年", "2025", "2026", "天气",
        "股价", "汇率", "价格", "多少钱", "新闻", "发布", "周边", "推荐几", "推荐三",
        "有哪些好去处", "怎么去", "营业时间", "门票", "区别是什么", "是什么",
        "latest ", "weather ", "price of ", "news about ", "what is ",
    ];

    let has_explicit = explicit_lookup.iter().any(|kw| lower.contains(kw));
    let has_factual = factual_signals.iter().any(|kw| lower.contains(kw));
    let is_draft = pure_drafting.iter().any(|kw| lower.contains(kw));

    if !has_explicit && (!has_factual || is_draft) {
        return None;
    }

    let cleaned = strip_search_prefixes(trimmed);
    if cleaned.chars().count() < 2 {
        Some(trimmed.to_string())
    } else {
        Some(cleaned)
    }
}

fn strip_search_prefixes(raw: &str) -> String {
    let prefixes = [
        "请帮我联网查一下",
        "帮我联网查一下",
        "帮我联网搜索一下",
        "请帮我查一下",
        "帮我查一下",
        "帮我搜一下",
        "帮我搜索一下",
        "帮我查查",
        "帮我找一下",
        "联网查一下",
        "联网搜索",
        "查一下",
        "搜一下",
        "搜索一下",
        "查询一下",
        "请问",
    ];
    let mut s = raw.trim();
    for p in prefixes {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '，' | ',' | '：' | ':')
            });
            break;
        }
    }
    s.trim().to_string()
}

/// Fetches up to `MAX_CITATIONS` verified web sources within `SEARCH_TIMEOUT_MS`.
/// Never errors: returns an empty `Vec` on timeout, captive portal, or offline state.
pub async fn fetch_grounded_citations(query: &str) -> Vec<WebCitation> {
    let clean_query = query.trim();
    if clean_query.is_empty() {
        return Vec::new();
    }

    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_millis(SEARCH_TIMEOUT_MS))
        .connect_timeout(Duration::from_millis(1_400))
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36")
        .build()
    else {
        return Vec::new();
    };

    let (ddg_res, wiki_res) = tokio::join!(
        fetch_duckduckgo_html(&client, clean_query),
        fetch_wikipedia_api(&client, clean_query),
    );

    let mut combined = Vec::new();
    let mut seen_domains_titles = HashSet::new();

    for item in ddg_res.into_iter().chain(wiki_res.into_iter()) {
        let key = format!("{}:{}", item.domain, item.title);
        if !item.title.is_empty() && seen_domains_titles.insert(key) {
            combined.push(item);
            if combined.len() >= MAX_CITATIONS {
                return combined;
            }
        }
    }

    if combined.is_empty() {
        for item in fetch_baidu_snippets(&client, clean_query).await {
            let key = format!("{}:{}", item.domain, item.title);
            if !item.title.is_empty() && seen_domains_titles.insert(key) {
                combined.push(item);
                if combined.len() >= MAX_CITATIONS {
                    break;
                }
            }
        }
    }

    combined
}

pub fn format_citations_for_prompt(citations: &[WebCitation]) -> String {
    if citations.is_empty() {
        return String::new();
    }
    let mut lines = Vec::with_capacity(citations.len() + 2);
    lines.push(
        "【实时联网检索参考资料（请优先依据以下真实信息整理回答；正文中请保持干净自然排版，不要输出 [1] 角标或裸 URL）】"
            .to_string(),
    );
    for (idx, c) in citations.iter().enumerate() {
        lines.push(format!(
            "{}. [{}] {} — {}",
            idx + 1,
            c.domain,
            c.title,
            c.snippet
        ));
    }
    lines.join("\n")
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push_str(&format!("%{other:02X}"));
            }
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_domain(url: &str) -> String {
    let without_scheme = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))
        .unwrap_or(url.trim());
    without_scheme
        .split('/')
        .next()
        .unwrap_or("web")
        .trim_start_matches("www.")
        .to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max_chars).collect();
        t.push('…');
        t
    }
}

async fn fetch_duckduckgo_html(client: &reqwest::Client, query: &str) -> Vec<WebCitation> {
    let url = format!(
        "https://html.duckduckgo.com/html/?q={}",
        percent_encode_query(query)
    );
    let Ok(resp) = client.get(&url).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(html) = resp.text().await else {
        return Vec::new();
    };
    parse_duckduckgo_results(&html)
}

pub fn parse_duckduckgo_results(html: &str) -> Vec<WebCitation> {
    let mut items = Vec::new();
    for block in html.split("result__body").skip(1).take(6) {
        let title_and_href = block.split("result__a").nth(1).unwrap_or("");
        let raw_href = extract_attr(title_and_href, "href=\"").unwrap_or_default();
        let resolved_url = resolve_ddg_href(&raw_href);
        if resolved_url.is_empty() || !resolved_url.starts_with("http") {
            continue;
        }
        let title_inner = title_and_href
            .find('>')
            .and_then(|start| {
                let after = &title_and_href[start + 1..];
                after.find("</a>").map(|end| &after[..end])
            })
            .unwrap_or("");
        let title = truncate_chars(&strip_html_tags(title_inner), 72);
        let snippet_raw = block
            .split("result__snippet")
            .nth(1)
            .and_then(|s| {
                let start = s.find('>')? + 1;
                let rest = &s[start..];
                let end = rest.find("</a>").or_else(|| rest.find("</div>"))?;
                Some(&rest[..end])
            })
            .unwrap_or("");
        let snippet = truncate_chars(&strip_html_tags(snippet_raw), 160);
        if title.is_empty() || snippet.is_empty() {
            continue;
        }
        items.push(WebCitation {
            domain: extract_domain(&resolved_url),
            title,
            url: resolved_url,
            snippet,
        });
        if items.len() >= MAX_CITATIONS {
            break;
        }
    }
    items
}

fn extract_attr<'a>(s: &'a str, marker: &str) -> Option<&'a str> {
    let start = s.find(marker)? + marker.len();
    let rest = &s[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn resolve_ddg_href(href: &str) -> String {
    if let Some(idx) = href.find("uddg=") {
        let encoded = &href[idx + 5..];
        let clean = encoded.split('&').next().unwrap_or(encoded);
        return percent_decode(clean);
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    href.to_string()
}

async fn fetch_wikipedia_api(client: &reqwest::Client, query: &str) -> Vec<WebCitation> {
    let has_cjk = query.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    let host = if has_cjk {
        "zh.wikipedia.org"
    } else {
        "en.wikipedia.org"
    };
    let url = format!(
        "https://{host}/w/api.php?action=query&list=search&srsearch={}&utf8=1&format=json&srlimit=2",
        percent_encode_query(query)
    );
    let Ok(resp) = client.get(&url).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(json) = resp.json::<serde_json::Value>().await else {
        return Vec::new();
    };
    let Some(arr) = json
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(|s| s.as_array())
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|entry| {
            let title = entry.get("title")?.as_str()?.trim();
            let snippet_html = entry.get("snippet")?.as_str().unwrap_or("");
            let snippet = truncate_chars(&strip_html_tags(snippet_html), 160);
            if title.is_empty() || snippet.is_empty() {
                return None;
            }
            Some(WebCitation {
                title: title.to_string(),
                domain: host.to_string(),
                url: format!("https://{host}/wiki/{}", percent_encode_query(title)),
                snippet,
            })
        })
        .collect()
}

async fn fetch_baidu_snippets(client: &reqwest::Client, query: &str) -> Vec<WebCitation> {
    let url = format!(
        "https://www.baidu.com/s?wd={}&rn=4",
        percent_encode_query(query)
    );
    let Ok(resp) = client.get(&url).send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(html) = resp.text().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for block in html.split("c-container").skip(1).take(5) {
        let Some(h3_pos) = block.find("<h3") else {
            continue;
        };
        let after_h3 = &block[h3_pos..];
        let Some(end_h3) = after_h3.find("</h3>") else {
            continue;
        };
        let h3_block = &after_h3[..end_h3];
        let href = extract_attr(h3_block, "href=\"").unwrap_or("https://www.baidu.com");
        let title = truncate_chars(&strip_html_tags(h3_block), 72);
        let rest = &after_h3[end_h3..];
        let snippet_raw = rest
            .split("content-right")
            .nth(1)
            .or_else(|| rest.split("c-abstract").nth(1))
            .and_then(|s| {
                let st = s.find('>')? + 1;
                let r = &s[st..];
                let en = r.find("</span>").or_else(|| r.find("</div>"))?;
                Some(&r[..en])
            })
            .unwrap_or("");
        let snippet = truncate_chars(&strip_html_tags(snippet_raw), 160);
        if !title.is_empty() && !snippet.is_empty() {
            out.push(WebCitation {
                title,
                domain: "baidu.com".into(),
                url: href.to_string(),
                snippet,
            });
        }
        if out.len() >= 3 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_lookup_queries_while_skipping_pure_drafting() {
        assert_eq!(
            detect_web_search_query("帮我查一下这周末深圳周边亲子游推荐三处").as_deref(),
            Some("这周末深圳周边亲子游推荐三处")
        );
        assert!(detect_web_search_query("今天东京天气怎么样").is_some());
        assert!(detect_web_search_query("写一封委婉拒绝聚餐的商务邮件").is_none());
        assert!(detect_web_search_query("把这段话翻译成英文").is_none());
    }

    #[test]
    fn parses_duckduckgo_html_result_blocks_cleanly() {
        let sample = r##"
        <div class="result__body">
          <h2 class="result__title">
            <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fedition-guide%2F&amp;rut=123">Rust <b>2024</b> Edition Guide</a>
          </h2>
          <a class="result__snippet" href="#">Learn about async closures &amp; edition features.</a>
        </div>
        "##;
        let parsed = parse_duckduckgo_results(sample);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].domain, "doc.rust-lang.org");
        assert_eq!(parsed[0].title, "Rust 2024 Edition Guide");
        assert_eq!(
            parsed[0].url,
            "https://doc.rust-lang.org/edition-guide/"
        );
        assert_eq!(
            parsed[0].snippet,
            "Learn about async closures & edition features."
        );
    }
}
