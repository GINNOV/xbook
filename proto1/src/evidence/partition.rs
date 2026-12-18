use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

static CLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[?(?:(\d{1,3}):)?(\d{1,2}):([0-5]\d)\]?\s").unwrap());
static TOPIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:#{2,6} |chapter\s|part \d|topic:|section \d|capitolo |next topic:)")
        .unwrap()
});

pub fn stamp(line: &str) -> Option<&str> {
    if !line.starts_with('[') {
        return None;
    }
    Some(CLOCK.find(line)?.as_str().trim())
}

pub fn clock(line: &str) -> Option<u64> {
    let c = CLOCK.captures(line)?;
    let hours = c.get(1).map_or("0", |m| m.as_str()).parse::<u64>().ok()?;
    let minutes = c[2].parse::<u64>().ok()?;
    if c.get(1).is_some() && minutes >= 60 {
        return None;
    }
    Some(hours * 3600 + minutes * 60 + c[3].parse::<u64>().ok()?)
}

// Use only ordered, labelled chapter lists beginning at zero. These can
// split observed transcript rows but cannot add text or times to them.
pub fn timeline(text: &str, last: u64) -> Vec<u64> {
    let mut cues = vec![];
    for line in text.lines().map(str::trim) {
        let Some(time) = clock(line) else { continue };
        if time > last || cues.last().is_some_and(|&prev| time <= prev) {
            return vec![];
        }
        cues.push(time);
    }
    if cues.len() < 2 || cues[0] != 0 {
        return vec![];
    }
    cues
}

pub fn chapters(description: &str) -> Vec<u64> {
    let mut cues: Vec<_> = description
        .lines()
        .filter_map(|s| clock(s.trim()))
        .collect();
    cues.sort_unstable();
    cues.dedup();
    cues
}

// Start chapters only on observed rows. Long pauses split context but do
// not establish that speech occurred or captions were lost.
pub fn sections(text: &str, transcript: bool, chapters: &[u64]) -> Vec<Range<usize>> {
    let mut start = 0;
    let mut offset = 0;
    let mut previous = None;
    let mut groups = Vec::new();
    for line in text.split_inclusive('\n') {
        let body = line.trim();
        let mut split = TOPIC.is_match(body);
        if transcript && let Some(time) = clock(body) {
            let topic = CLOCK.replace(body, "");
            split |= TOPIC.is_match(&topic);
            if let Some(last) = previous {
                split |= time < last
                    || time - last >= 120
                    || chapters.partition_point(|&c| c <= time)
                        != chapters.partition_point(|&c| c <= last);
            }
            previous = Some(time);
        }
        if split && offset > start {
            groups.push(start..offset);
            start = offset;
        }
        offset += line.len();
    }
    if start < text.len() {
        groups.push(start..text.len());
    }
    groups
}

pub fn cut(text: &str, limit: usize) -> usize {
    if text.len() <= limit {
        return text.len();
    }
    let head = &text[..text.floor_char_boundary(limit)];
    for separator in ["\n\n", "\n", ". ", "。", "? ", "! ", " "] {
        if let Some(i) = head.rfind(separator)
            && i >= head.len() / 2
        {
            return i + separator.len();
        }
    }
    head.len()
}

// Keep the capture's attribution when an article or post spans sections.
pub fn attribution(source: &str, body: &str) -> Option<String> {
    let mut lines = body.lines().filter(|l| !l.is_empty());
    let title = lines.next()?;
    let next = lines.next().unwrap_or_default();
    let label = match source {
        "thread" | "comments" if next.starts_with("[@") => next,
        "linked_resources" if next.starts_with("- **URL:**") => next,
        "comments" | "ocr" => title,
        _ => return None,
    };
    Some(crate::fetch::truncate_str(label, 256))
}
