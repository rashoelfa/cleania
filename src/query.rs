use regex::{Regex, RegexBuilder};

const DAY_MS: i64 = 86_400_000;

/// Metadata for a single file or directory evaluated against a [`Query`].
pub(crate) struct Candidate<'a> {
    pub name: &'a str,
    pub is_dir: bool,
    pub size: u64,
    pub allocated: u64,
    pub modified: i64,
}

/// Precompiled file-search query.
pub(crate) struct Query {
    terms: Vec<Term>,
}

struct Term {
    alts: Vec<Alt>,
}

struct Alt {
    negated: bool,
    matcher: Matcher,
}

enum Matcher {
    Text { needle: Needle, on_path: bool },
    Wildcard { pattern: Wildcard, on_path: bool },
    NoExtension,
    Regex { regex: Regex, on_path: bool },
    Size { op: Op, value: u64, allocated: bool },
    Date { op: Op, start_ms: i64, end_ms: i64 },
    Kind { is_dir: bool },
}

enum Needle {
    Ascii(Vec<u8>),
    Unicode(String),
}

enum Wildcard {
    Ascii(Vec<u8>),
    Unicode(Vec<char>),
}

#[derive(Clone, Copy)]
enum Op {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Query {
    /// Parse `input` into a precompiled matcher.
    /// `tz_offset_min` follows JS `Date.getTimezoneOffset()`: UTC minus local, in minutes (UTC+7 = -420).
    pub(crate) fn parse(input: &str, now_ms: i64, tz_offset_min: i32) -> Result<Query, String> {
        let mut terms = Vec::new();
        let mut chars = input.char_indices().peekable();

        while let Some(&(start, ch)) = chars.peek() {
            if ch.is_whitespace() {
                chars.next();
                continue;
            }
            let term = parse_term(input, &mut chars, start, now_ms, tz_offset_min)?;
            terms.push(term);
        }

        terms.sort_by_key(Term::cost);
        Ok(Query { terms })
    }

    /// Return true if `c` matches this query.
    /// `path` is called at most once, and only if a path term must be evaluated.
    pub(crate) fn matches(&self, c: &Candidate<'_>, path: impl FnOnce() -> String) -> bool {
        if self.terms.is_empty() {
            return false;
        }
        let mut cached_path: Option<String> = None;
        let mut path_fn = Some(path);

        for term in &self.terms {
            let matched = term.alts.iter().any(|alt| {
                let hit = alt.matcher.matches(c, &mut cached_path, &mut path_fn);
                if alt.negated { !hit } else { hit }
            });
            if !matched {
                return false;
            }
        }
        true
    }
}

impl Term {
    fn cost(&self) -> u8 {
        self.alts
            .iter()
            .map(|a| a.matcher.cost())
            .max()
            .unwrap_or(0)
    }
}

impl Matcher {
    fn cost(&self) -> u8 {
        match self {
            Matcher::Kind { .. } | Matcher::Size { .. } | Matcher::Date { .. } => 0,
            Matcher::Text { on_path: false, .. }
            | Matcher::Wildcard { on_path: false, .. }
            | Matcher::NoExtension => 1,
            Matcher::Regex { on_path: false, .. } => 2,
            Matcher::Text { on_path: true, .. } | Matcher::Wildcard { on_path: true, .. } => 3,
            Matcher::Regex { on_path: true, .. } => 4,
        }
    }

    fn matches<F: FnOnce() -> String>(
        &self,
        c: &Candidate<'_>,
        cached_path: &mut Option<String>,
        path_fn: &mut Option<F>,
    ) -> bool {
        match self {
            Matcher::Text { needle, on_path } => {
                let hay = target(c.name, *on_path, cached_path, path_fn);
                needle.matches(hay)
            }
            Matcher::Wildcard { pattern, on_path } => {
                let hay = target(c.name, *on_path, cached_path, path_fn);
                pattern.matches(hay)
            }
            Matcher::NoExtension => !c.is_dir && !c.name.contains('.'),
            Matcher::Regex { regex, on_path } => {
                let hay = target(c.name, *on_path, cached_path, path_fn);
                regex.is_match(hay)
            }
            Matcher::Size {
                op,
                value,
                allocated,
            } => {
                let actual = if *allocated { c.allocated } else { c.size };
                cmp_u64(actual, *op, *value)
            }
            Matcher::Date {
                op,
                start_ms,
                end_ms,
            } => match op {
                Op::Eq => c.modified >= *start_ms && c.modified < *end_ms,
                Op::Lt => c.modified < *start_ms,
                Op::Le => c.modified < *end_ms,
                Op::Gt => c.modified >= *end_ms,
                Op::Ge => c.modified >= *start_ms,
            },
            Matcher::Kind { is_dir } => c.is_dir == *is_dir,
        }
    }
}

fn target<'a, F: FnOnce() -> String>(
    name: &'a str,
    on_path: bool,
    cached_path: &'a mut Option<String>,
    path_fn: &mut Option<F>,
) -> &'a str {
    if !on_path {
        return name;
    }
    cached_path
        .get_or_insert_with(|| match path_fn.take() {
            Some(f) => f(),
            None => String::new(),
        })
        .as_str()
}

fn cmp_u64(actual: u64, op: Op, value: u64) -> bool {
    match op {
        Op::Eq => actual == value,
        Op::Lt => actual < value,
        Op::Le => actual <= value,
        Op::Gt => actual > value,
        Op::Ge => actual >= value,
    }
}

impl Needle {
    fn compile(text: &str) -> Self {
        if text.is_ascii() {
            Needle::Ascii(text.bytes().map(|b| b.to_ascii_lowercase()).collect())
        } else {
            Needle::Unicode(text.to_lowercase())
        }
    }

    fn matches(&self, haystack: &str) -> bool {
        match self {
            Needle::Ascii(needle) => contains_ascii_icase(haystack.as_bytes(), needle),
            Needle::Unicode(needle) => haystack.to_lowercase().contains(needle.as_str()),
        }
    }
}

fn contains_ascii_icase(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > hay.len() {
        return false;
    }
    let first = needle[0];
    for i in 0..=(hay.len() - needle.len()) {
        if hay[i].to_ascii_lowercase() == first
            && hay[i..i + needle.len()]
                .iter()
                .zip(needle.iter())
                .all(|(h, n)| h.to_ascii_lowercase() == *n)
        {
            return true;
        }
    }
    false
}

impl Wildcard {
    fn compile(pat: &str) -> Self {
        if pat.is_ascii() {
            Wildcard::Ascii(pat.bytes().map(|b| b.to_ascii_lowercase()).collect())
        } else {
            Wildcard::Unicode(pat.to_lowercase().chars().collect())
        }
    }

    fn matches(&self, haystack: &str) -> bool {
        match self {
            // `?` is one character, which can be several bytes.
            Wildcard::Ascii(pat) if !haystack.is_ascii() && pat.contains(&b'?') => {
                let pat: Vec<char> = pat.iter().map(|&b| char::from(b)).collect();
                Wildcard::Unicode(pat).matches(haystack)
            }
            Wildcard::Ascii(pat) => {
                wildcard_match(pat, haystack.as_bytes(), &b'*', &b'?', |p, h| {
                    *p == h.to_ascii_lowercase()
                })
            }
            Wildcard::Unicode(pat) => {
                let hay: Vec<char> = haystack.to_lowercase().chars().collect();
                wildcard_match(pat, &hay, &'*', &'?', |p, h| p == h)
            }
        }
    }
}

fn wildcard_match<T: PartialEq>(
    pat: &[T],
    hay: &[T],
    star: &T,
    qmark: &T,
    eq: impl Fn(&T, &T) -> bool,
) -> bool {
    let (mut pi, mut hi) = (0usize, 0usize);
    let mut last_star: Option<usize> = None;
    let mut star_hi = 0usize;

    while hi < hay.len() {
        if pi < pat.len() && pat[pi] == *star {
            last_star = Some(pi);
            star_hi = hi;
            pi += 1;
        } else if pi < pat.len() && (pat[pi] == *qmark || eq(&pat[pi], &hay[hi])) {
            pi += 1;
            hi += 1;
        } else if let Some(s) = last_star {
            pi = s + 1;
            star_hi += 1;
            hi = star_hi;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == *star {
        pi += 1;
    }
    pi == pat.len()
}

fn parse_term(
    input: &str,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    term_start: usize,
    now_ms: i64,
    tz_offset_min: i32,
) -> Result<Term, String> {
    let mut alts = Vec::new();
    loop {
        let negated = if let Some(&(_, '!')) = chars.peek() {
            chars.next();
            true
        } else {
            false
        };

        let matcher = match chars.peek().copied() {
            None => return Err(missing_text(&input[term_start..])),
            Some((i, ch)) if ch == '|' || ch.is_whitespace() => {
                return Err(missing_text(&input[term_start..i + ch.len_utf8()]));
            }
            Some((_, '"')) => {
                let text = read_quoted(input, chars);
                let on_path = text.contains('\\');
                Matcher::Text {
                    needle: Needle::compile(&text),
                    on_path,
                }
            }
            Some((_, '/')) => parse_regex(input, chars)?,
            Some((alt_start, _)) => {
                let alt_end = consume_until_pipe_or_ws(input, chars);
                let raw = &input[alt_start..alt_end];
                parse_unquoted_alt(raw, now_ms, tz_offset_min)?
            }
        };

        alts.push(Alt { negated, matcher });

        match chars.peek().copied() {
            Some((_, '|')) => {
                chars.next();
                if chars.peek().is_none_or(|&(_, ch)| ch.is_whitespace()) {
                    let end = chars.peek().map_or(input.len(), |&(i, _)| i);
                    return Err(missing_text(&input[term_start..end]));
                }
            }
            _ => break,
        }
    }

    Ok(Term { alts })
}

fn missing_text(raw: &str) -> String {
    format!(
        "Can't read \"{}\". Add search text next to the \"|\" or \"!\", or put it in quotes.",
        raw.trim_end()
    )
}

/// Parse `/pattern`, which owns everything up to the next whitespace, `|` included.
fn parse_regex(
    input: &str,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> Result<Matcher, String> {
    // consume '/'
    chars.next();

    let pat = if let Some(&(_, '"')) = chars.peek() {
        let s = read_quoted(input, chars);
        // Consume any trailing non-whitespace characters belonging to this token if present.
        let _ = consume_until_ws(input, chars);
        s
    } else {
        let start = chars.peek().map(|&(i, _)| i).unwrap_or(input.len());
        let end = consume_until_ws(input, chars);
        input[start..end].to_string()
    };

    if pat.is_empty() {
        return Err("The regular expression \"\" isn't valid.".to_string());
    }

    let on_path = pat.contains("\\\\");
    let regex = RegexBuilder::new(&pat)
        .case_insensitive(true)
        .build()
        .map_err(|_| format!("The regular expression \"{pat}\" isn't valid."))?;

    Ok(Matcher::Regex { regex, on_path })
}

fn read_quoted(input: &str, chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>) -> String {
    // consume opening '"'
    chars.next();
    let start = chars.peek().map(|&(i, _)| i).unwrap_or(input.len());
    let mut end = input.len();
    for (i, ch) in chars.by_ref() {
        if ch == '"' {
            end = i;
            break;
        }
    }
    input[start..end].to_string()
}

fn consume_until_pipe_or_ws(
    input: &str,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> usize {
    while let Some(&(i, ch)) = chars.peek() {
        if ch == '|' || ch.is_whitespace() {
            return i;
        }
        chars.next();
    }
    input.len()
}

fn consume_until_ws(
    input: &str,
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
) -> usize {
    while let Some(&(i, ch)) = chars.peek() {
        if ch.is_whitespace() {
            return i;
        }
        chars.next();
    }
    input.len()
}

fn parse_unquoted_alt(raw: &str, now_ms: i64, tz_offset_min: i32) -> Result<Matcher, String> {
    if let Some((allocated, op, rest)) = strip_operator(raw) {
        if !allocated && matches!(op, Op::Eq) {
            if rest.eq_ignore_ascii_case("file") {
                return Ok(Matcher::Kind { is_dir: false });
            }
            if rest.eq_ignore_ascii_case("folder") {
                return Ok(Matcher::Kind { is_dir: true });
            }
        }
        if let Some(value) = parse_size(rest) {
            return Ok(Matcher::Size {
                op,
                value,
                allocated,
            });
        }
        if !allocated
            && let Some((start_ms, end_ms)) = parse_date_range(rest, now_ms, tz_offset_min)
        {
            return Ok(Matcher::Date {
                op,
                start_ms,
                end_ms,
            });
        }
        return Err(format!(
            "Can't read \"{raw}\". Use a size like >500m, a date like >2026/01/31, or put it in quotes to search for the text."
        ));
    }

    if raw == "*." {
        return Ok(Matcher::NoExtension);
    }

    let on_path = raw.contains('\\');
    if raw.contains('*') || raw.contains('?') {
        Ok(Matcher::Wildcard {
            pattern: Wildcard::compile(raw),
            on_path,
        })
    } else {
        Ok(Matcher::Text {
            needle: Needle::compile(raw),
            on_path,
        })
    }
}

fn strip_operator(raw: &str) -> Option<(bool, Op, &str)> {
    let (allocated, s) = if let Some(rest) = raw.strip_prefix('a') {
        if starts_with_op(rest) {
            (true, rest)
        } else {
            (false, raw)
        }
    } else {
        (false, raw)
    };

    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (Op::Ge, r)
    } else if let Some(r) = s.strip_prefix("<=") {
        (Op::Le, r)
    } else if let Some(r) = s.strip_prefix('>') {
        (Op::Gt, r)
    } else if let Some(r) = s.strip_prefix('<') {
        (Op::Lt, r)
    } else {
        (Op::Eq, s.strip_prefix('=')?)
    };

    Some((allocated, op, rest))
}

fn starts_with_op(s: &str) -> bool {
    s.starts_with('=') || s.starts_with('>') || s.starts_with('<')
}

fn parse_size(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let (num_str, suffix) = s.split_at(split);
    if num_str.is_empty() || num_str == "." {
        return None;
    }
    let num: f64 = num_str.parse().ok()?;
    if !num.is_finite() || num < 0.0 {
        return None;
    }
    let mult: u64 = match suffix.to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" => 1024,
        "m" | "mb" => 1024_u64.pow(2),
        "g" | "gb" => 1024_u64.pow(3),
        "t" | "tb" => 1024_u64.pow(4),
        _ => return None,
    };
    let scaled = num * (mult as f64);
    if !scaled.is_finite() {
        return Some(u64::MAX);
    }
    if scaled >= u64::MAX as f64 {
        Some(u64::MAX)
    } else {
        Some(scaled.round() as u64)
    }
}

fn parse_date_range(s: &str, now_ms: i64, tz_offset_min: i32) -> Option<(i64, i64)> {
    let offset_ms = i64::from(tz_offset_min).saturating_mul(60_000);
    let lower = s.to_ascii_lowercase();

    let day_index = if lower == "today" {
        local_day_index(now_ms, offset_ms)
    } else if let Some(n_str) = lower.strip_prefix("today-") {
        let n: i64 = n_str.parse().ok()?;
        local_day_index(now_ms, offset_ms).saturating_sub(n)
    } else if let Some(n_str) = lower.strip_prefix("today+") {
        let n: i64 = n_str.parse().ok()?;
        local_day_index(now_ms, offset_ms).saturating_add(n)
    } else {
        let (y, m, d) = parse_ymd(s)?;
        days_from_civil(y, m, d)
    };

    let start_ms = day_index.saturating_mul(DAY_MS).saturating_add(offset_ms);
    let end_ms = start_ms.saturating_add(DAY_MS);
    Some((start_ms, end_ms))
}

fn local_day_index(now_ms: i64, offset_ms: i64) -> i64 {
    now_ms.saturating_sub(offset_ms).div_euclid(DAY_MS)
}

fn parse_ymd(s: &str) -> Option<(i64, u32, u32)> {
    let sep = if s.contains('/') {
        '/'
    } else if s.contains('-') {
        '-'
    } else {
        return None;
    };
    let mut parts = s.split(sep);
    let y_str = parts.next()?;
    let m_str = parts.next()?;
    let d_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if y_str.len() != 4 || m_str.len() != 2 || d_str.len() != 2 {
        return None;
    }
    if !y_str.bytes().all(|b| b.is_ascii_digit())
        || !m_str.bytes().all(|b| b.is_ascii_digit())
        || !d_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let y: i64 = y_str.parse().ok()?;
    let m: u32 = m_str.parse().ok()?;
    let d: u32 = d_str.parse().ok()?;
    let max_d = days_in_month(y, m);
    if max_d == 0 || d == 0 || d > max_d {
        return None;
    }
    Some((y, m, d))
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Howard Hinnant's algorithm: days since 1970-01-01.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Inverse of [`days_from_civil`]: civil `(year, month, day)` from days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y, m as u32, d as u32)
}

struct LocalMs {
    y: i64,
    m: u32,
    d: u32,
    h: u32,
    min: u32,
    s: u32,
}

impl std::fmt::Display for LocalMs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.y, self.m, self.d, self.h, self.min, self.s
        )
    }
}

/// Format a Unix millisecond timestamp as local `yyyy-mm-dd HH:MM:SS` without allocating.
/// `tz_offset_min` follows JS `Date.getTimezoneOffset()`: UTC minus local, in minutes (UTC+7 = -420).
// ponytail: today's UTC offset is used for every date, so days across a DST change are off by an hour.
pub(crate) fn format_local_ms(ms: i64, tz_offset_min: i32) -> impl std::fmt::Display {
    let offset_ms = i64::from(tz_offset_min).saturating_mul(60_000);
    let local_ms = ms.saturating_sub(offset_ms);
    let days = local_ms.div_euclid(DAY_MS);
    let secs = (local_ms.rem_euclid(DAY_MS) / 1000) as u32;
    let (y, m, d) = civil_from_days(days);
    LocalMs {
        y,
        m,
        d,
        h: secs / 3600,
        min: (secs % 3600) / 60,
        s: secs % 60,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn file(name: &str, size: u64, allocated: u64, modified: i64) -> Candidate<'_> {
        Candidate {
            name,
            is_dir: false,
            size,
            allocated,
            modified,
        }
    }

    fn dir(name: &str, size: u64, allocated: u64, modified: i64) -> Candidate<'_> {
        Candidate {
            name,
            is_dir: true,
            size,
            allocated,
            modified,
        }
    }

    fn utc_ms(y: i64, m: u32, d: u32, h: i64, min: i64, s: i64) -> i64 {
        days_from_civil(y, m, d) * DAY_MS + (h * 3600 + min * 60 + s) * 1000
    }

    #[test]
    fn empty_and_blank_match_nothing() {
        for q in ["", "   ", "\t\n"] {
            let parsed = Query::parse(q, 0, 0).unwrap();
            assert!(!parsed.matches(&file("a.txt", 10, 10, 0), || "a.txt".into()));
        }
    }

    #[test]
    fn text_and_unicode() {
        let q = Query::parse("foo", 0, 0).unwrap();
        assert!(q.matches(&file("myFOObar.txt", 0, 0, 0), String::new));
        assert!(!q.matches(&file("bar.txt", 0, 0, 0), String::new));

        let q_uni = Query::parse("café", 0, 0).unwrap();
        assert!(q_uni.matches(&file("CAFÉ.txt", 0, 0, 0), String::new));
    }

    #[test]
    fn wildcards_and_no_extension() {
        let q = Query::parse("*.mp3|*.wav dance", 0, 0).unwrap();
        assert!(q.matches(&file("Dance_Mix.MP3", 0, 0, 0), String::new));
        assert!(q.matches(&file("dance.wav", 0, 0, 0), String::new));
        assert!(!q.matches(&file("dance.flac", 0, 0, 0), String::new));

        let q_q = Query::parse("a?c", 0, 0).unwrap();
        assert!(q_q.matches(&file("abc", 0, 0, 0), String::new));
        assert!(!q_q.matches(&file("abbc", 0, 0, 0), String::new));
        let q_accent = Query::parse("caf?.txt", 0, 0).unwrap();
        assert!(q_accent.matches(&file("Café.txt", 0, 0, 0), String::new));

        let q_noext = Query::parse("*.", 0, 0).unwrap();
        assert!(q_noext.matches(&file("Makefile", 0, 0, 0), String::new));
        assert!(!q_noext.matches(&file("main.rs", 0, 0, 0), String::new));
        assert!(!q_noext.matches(&dir("folder", 0, 0, 0), String::new));
    }

    #[test]
    fn or_negation_and_quotes() {
        let q = Query::parse("music !*.mp3", 0, 0).unwrap();
        assert!(q.matches(&file("music.wav", 0, 0, 0), String::new));
        assert!(!q.matches(&file("music.mp3", 0, 0, 0), String::new));

        let q_quoted = Query::parse(r#""a b|!>1" !"c d""#, 0, 0).unwrap();
        assert!(q_quoted.matches(&file("a b|!>1.txt", 0, 0, 0), String::new));
        assert!(!q_quoted.matches(&file("a b|!>1 c d.txt", 0, 0, 0), String::new));

        let q_unclosed = Query::parse(r#""hello world"#, 0, 0).unwrap();
        assert!(q_unclosed.matches(&file("say hello world!", 0, 0, 0), String::new));
    }

    #[test]
    fn path_matching_and_lazy_call() {
        let calls = Cell::new(0);
        let q = Query::parse("=file src\\main", 0, 0).unwrap();
        // Cheap term fails -> path must not be called.
        assert!(!q.matches(&dir("main.rs", 0, 0, 0), || {
            calls.set(calls.get() + 1);
            "C:\\src\\main.rs".into()
        }));
        assert_eq!(calls.get(), 0);

        // No path term -> path must not be called.
        let q_name = Query::parse("main", 0, 0).unwrap();
        assert!(q_name.matches(&file("main.rs", 0, 0, 0), || {
            calls.set(calls.get() + 1);
            "C:\\src\\main.rs".into()
        }));
        assert_eq!(calls.get(), 0);

        // Multiple path terms -> path called at most once.
        let q_multi = Query::parse("src\\ \\main", 0, 0).unwrap();
        assert!(q_multi.matches(&file("main.rs", 0, 0, 0), || {
            calls.set(calls.get() + 1);
            "C:\\src\\main.rs".into()
        }));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn regex_terms() {
        let q = Query::parse("/foo|bar", 0, 0).unwrap();
        assert!(q.matches(&file("FOO.txt", 0, 0, 0), String::new));
        assert!(q.matches(&file("bar.txt", 0, 0, 0), String::new));
        assert!(!q.matches(&file("baz.txt", 0, 0, 0), String::new));

        let q_or = Query::parse(r"report|!/^\d", 0, 0).unwrap();
        assert!(q_or.matches(&file("1 report", 0, 0, 0), String::new));
        assert!(q_or.matches(&file("notes", 0, 0, 0), String::new));
        assert!(!q_or.matches(&file("1 notes", 0, 0, 0), String::new));

        let q_neg = Query::parse("!/foo", 0, 0).unwrap();
        assert!(!q_neg.matches(&file("foo.txt", 0, 0, 0), String::new));
        assert!(q_neg.matches(&file("bar.txt", 0, 0, 0), String::new));

        let q_space = Query::parse(r#"/"a b""#, 0, 0).unwrap();
        assert!(q_space.matches(&file("x a b y", 0, 0, 0), String::new));

        let q_path = Query::parse(r"/src\\main", 0, 0).unwrap();
        assert!(q_path.matches(&file("main.rs", 0, 0, 0), || "C:\\src\\main.rs".into()));
        assert!(!q_path.matches(&file("main.rs", 0, 0, 0), || "C:\\other\\main.rs".into()));

        assert_eq!(
            Query::parse("/[", 0, 0).err().unwrap(),
            "The regular expression \"[\" isn't valid."
        );
    }

    #[test]
    fn sizes_and_kind() {
        let m = 1024_u64 * 1024;
        let g = m * 1024;
        let q = Query::parse(">=500m <=1g", 0, 0).unwrap();
        assert!(q.matches(&file("a", 500 * m, 0, 0), String::new));
        assert!(q.matches(&dir("d", g, 0, 0), String::new));
        assert!(!q.matches(&file("b", 499 * m, 0, 0), String::new));

        let q_alloc = Query::parse("a=0 >0", 0, 0).unwrap();
        assert!(q_alloc.matches(&file("sparse", 1024, 0, 0), String::new));
        assert!(!q_alloc.matches(&file("normal", 1024, 4096, 0), String::new));

        let q_kind = Query::parse("=folder", 0, 0).unwrap();
        assert!(q_kind.matches(&dir("d", 0, 0, 0), String::new));
        assert!(!q_kind.matches(&file("f", 0, 0, 0), String::new));
    }

    #[test]
    fn dates_and_timezones() {
        // UTC+7 (tz_offset_min = -420): local 2026-01-10 is [2026-01-09 17:00Z, 2026-01-10 17:00Z).
        let q_plus7 = Query::parse("=2026/01/10", 0, -420).unwrap();
        assert!(q_plus7.matches(&file("a", 0, 0, utc_ms(2026, 1, 9, 17, 0, 0)), String::new));
        assert!(q_plus7.matches(
            &file("b", 0, 0, utc_ms(2026, 1, 10, 16, 59, 59)),
            String::new
        ));
        assert!(!q_plus7.matches(
            &file("c", 0, 0, utc_ms(2026, 1, 9, 16, 59, 59)),
            String::new
        ));
        assert!(!q_plus7.matches(&file("d", 0, 0, utc_ms(2026, 1, 10, 17, 0, 0)), String::new));

        // UTC-5 (tz_offset_min = 300): local 2026-01-10 is [2026-01-10 05:00Z, 2026-01-11 05:00Z).
        let q_minus5 = Query::parse("=2026-01-10", 0, 300).unwrap();
        assert!(q_minus5.matches(&file("a", 0, 0, utc_ms(2026, 1, 10, 5, 0, 0)), String::new));
        assert!(q_minus5.matches(
            &file("b", 0, 0, utc_ms(2026, 1, 11, 4, 59, 59)),
            String::new
        ));
        assert!(!q_minus5.matches(
            &file("c", 0, 0, utc_ms(2026, 1, 10, 4, 59, 59)),
            String::new
        ));
        assert!(!q_minus5.matches(&file("d", 0, 0, utc_ms(2026, 1, 11, 5, 0, 0)), String::new));

        let now = utc_ms(2026, 1, 10, 12, 0, 0);
        let q_today = Query::parse("=today-1", now, 0).unwrap();
        assert!(q_today.matches(&file("y", 0, 0, utc_ms(2026, 1, 9, 0, 0, 0)), String::new));
        assert!(!q_today.matches(&file("t", 0, 0, utc_ms(2026, 1, 10, 0, 0, 0)), String::new));

        assert!(Query::parse("=2026/02/30", 0, 0).is_err());
    }

    #[test]
    fn errors_and_no_panics() {
        assert_eq!(
            Query::parse(">abc", 0, 0).err().unwrap(),
            "Can't read \">abc\". Use a size like >500m, a date like >2026/01/31, or put it in quotes to search for the text."
        );
        assert!(Query::parse("a||b", 0, 0).is_err());
        assert!(Query::parse("|a", 0, 0).is_err());
        assert!(Query::parse("!", 0, 0).is_err());

        for weird in [
            "=",
            ">",
            "<",
            ">=",
            "<=",
            "a>",
            "/",
            "!/",
            "\"\"",
            "\"unclosed",
            "today-99999999999",
            "today+99999999999",
            "🦀*🔥?🎉",
            ">999999999999999999999999tb",
        ] {
            let _ = Query::parse(weird, 0, -420);
        }
    }

    #[test]
    fn format_local_ms_cases() {
        // UTC+7 (tz_offset_min = -420) crosses midnight into the next day.
        assert_eq!(
            format_local_ms(utc_ms(2026, 1, 9, 17, 30, 5), -420).to_string(),
            "2026-01-10 00:30:05"
        );
        // Leap day.
        assert_eq!(
            format_local_ms(utc_ms(2024, 2, 29, 23, 59, 59), 0).to_string(),
            "2024-02-29 23:59:59"
        );
        // Pre-1970 negative ms.
        assert_eq!(
            format_local_ms(utc_ms(1969, 12, 31, 23, 59, 59), 0).to_string(),
            "1969-12-31 23:59:59"
        );
        assert_eq!(format_local_ms(-1, 0).to_string(), "1969-12-31 23:59:59");
        // Extreme values must never panic.
        let _ = format_local_ms(i64::MIN, 0).to_string();
        let _ = format_local_ms(i64::MIN, -420).to_string();
        let _ = format_local_ms(i64::MIN, 420).to_string();
        let _ = format_local_ms(i64::MAX, 0).to_string();
        let _ = format_local_ms(i64::MAX, -420).to_string();
        let _ = format_local_ms(i64::MAX, 420).to_string();
    }
}
