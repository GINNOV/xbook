pub mod ego;
pub mod image;
pub mod links;
pub mod x;
pub mod youtube;

use crate::model::CandidateUrl;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub fn extract_urls_from_text(text: &str, source_tag: &str) -> Vec<CandidateUrl> {
    let re = Regex::new(r#"https?://[^\s<>"'`\)\]]+"#).expect("valid url regex");
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for line in text.lines() {
        for m in re.find_iter(line) {
            let cleaned = trim_url_trailing(m.as_str());
            if !seen.insert(cleaned.clone()) {
                continue;
            }
            let snippet = truncate_str(line.trim(), 160);
            out.push(CandidateUrl {
                url: cleaned,
                source_tag: source_tag.to_string(),
                context: snippet,
            });
        }
    }
    out
}

pub fn trim_url_trailing(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    while let Some(last) = s.chars().last() {
        if matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '"' | '\''
        ) {
            s.pop();
        } else {
            break;
        }
    }
    s
}

pub fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", collected)
    } else {
        collected
    }
}

pub fn is_noise_url(url: &str) -> Option<&'static str> {
    let lower = url.to_ascii_lowercase();
    let noise_patterns: &[(&str, &str)] = &[
        ("youtube.com/channel/", "creator channel link"),
        ("youtube.com/@", "creator profile link"),
        ("youtube.com/c/", "creator profile link"),
        ("youtube.com/subscribe", "subscribe CTA"),
        ("instagram.com/", "social profile link"),
        ("tiktok.com/", "social profile link"),
        ("facebook.com/", "social profile link"),
        ("patreon.com/", "monetization/sponsor link"),
        ("buymeacoffee.com/", "monetization/sponsor link"),
        ("ko-fi.com/", "monetization/sponsor link"),
        ("merch", "merchandise link"),
        ("nordvpn", "sponsor/affiliate link"),
        ("squarespace", "sponsor/affiliate link"),
        ("audible", "sponsor/affiliate link"),
        ("betterhelp", "sponsor/affiliate link"),
        ("skillshare", "sponsor/affiliate link"),
        ("brilliant.org", "sponsor/affiliate link"),
        ("utm_source=sponsor", "sponsor/affiliate link"),
        ("amzn.to/", "affiliate shortlink"),
        ("amazon.com/dp/", "affiliate/store link"),
    ];

    for (pat, reason) in noise_patterns {
        if lower.contains(pat) {
            return Some(reason);
        }
    }
    None
}

pub fn dedup_candidates(candidates: Vec<CandidateUrl>) -> Vec<CandidateUrl> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for c in candidates {
        let key = c.url.trim_end_matches('/').to_string();
        if seen.insert(key) {
            out.push(c);
        }
    }
    out
}

pub fn sha256_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    Some(digest.iter().map(|b| format!("{:02x}", b)).collect())
}

/// Check if `candidate_path` has identical SHA-256 content to any other image already in `assets_dir`.
pub fn find_duplicate_asset(assets_dir: &Path, candidate_path: &Path) -> Option<String> {
    let target_hash = sha256_file(candidate_path)?;
    let entries = fs::read_dir(assets_dir).ok()?;
    for entry in entries.filter_map(|e| e.ok()) {
        let p = entry.path();
        if !p.is_file() || p == candidate_path {
            continue;
        }
        if let Some(h) = sha256_file(&p)
            && h == target_hash
        {
            return p
                .file_name()
                .map(|n| format!("assets/{}", n.to_string_lossy()));
        }
    }
    None
}
