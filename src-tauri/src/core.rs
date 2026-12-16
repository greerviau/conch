use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Mapping {
    pub phrase: String,
    pub replacement: String,
    pub repository: Option<String>,
    pub enabled: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Vocabulary {
    pub text: String,
    pub repository: String,
    pub file: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cleanup {
    /// Hesitation tokens by recognition language code. A saved plain list loads as
    /// the English list. Auto-detect uses none.
    #[serde(deserialize_with = "fillers_by_language")]
    pub fillers: std::collections::BTreeMap<String, Vec<String>>,
    pub excluded: Vec<String>,
    /// The chat-completions endpoint that local Enhanced cleanup uses.
    pub endpoint: String,
    pub model: String,
    /// The model that Claude Code cleanup uses, from `assistant::CLAUDE_MODELS`.
    pub claude_model: String,
}
fn fillers_by_language<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        List(Vec<String>),
        ByLanguage(std::collections::BTreeMap<String, Vec<String>>),
    }
    Ok(match Saved::deserialize(deserializer)? {
        Saved::List(list) => [("en".to_owned(), list)].into(),
        Saved::ByLanguage(map) => map,
    })
}
impl Default for Cleanup {
    fn default() -> Self {
        Self {
            fillers: [("en".to_owned(), vec!["um".to_owned(), "uh".to_owned()])].into(),
            excluded: vec![],
            endpoint: String::new(),
            model: String::new(),
            claude_model: crate::assistant::CLAUDE_MODELS[0].id.into(),
        }
    }
}
/// The indexed terms of a context snapshot. They do not change once the snapshot is taken,
/// so its clones share them and the lookup tables derived from them. The tables are built
/// on first use, or ahead of it by `warm`.
#[derive(Clone, Default)]
pub struct Terms(std::sync::Arc<TermTables>);
#[derive(Default)]
struct TermTables {
    entries: Vec<Vocabulary>,
    /// For each entry, the words a recognizer writes for it, when they differ from the entry.
    phrases: std::sync::OnceLock<Vec<Option<Box<str>>>>,
    /// The identifiers the recognition hint lists, in its order.
    identifiers: std::sync::OnceLock<Vec<usize>>,
    /// The sound keys with English letter names and without.
    sounds: [std::sync::OnceLock<crate::spoken::Index>; 2],
}
impl Terms {
    /// Adds an entry. The tables are derived again on their next use.
    pub fn push(&mut self, entry: Vocabulary) {
        let mut entries = self.0.entries.clone();
        entries.push(entry);
        *self = entries.into();
    }
    /// Builds every table a recording in `language` reads, so the first result does not wait.
    pub fn warm(&self, language: &str) {
        self.phrases();
        self.identifiers();
        self.sounds(language);
    }
    fn phrases(&self) -> &[Option<Box<str>>] {
        self.0.phrases.get_or_init(|| {
            self.iter()
                .map(|v| {
                    let phrase = spoken(&v.text);
                    (phrase != crate::fold::fold(&v.text)).then(|| phrase.into())
                })
                .collect()
        })
    }
    /// Indexes of the distinct identifiers, those that more entries declare first and
    /// then in alphabetical order.
    fn identifiers(&self) -> &[usize] {
        self.0.identifiers.get_or_init(|| {
            let mut declared = std::collections::BTreeMap::<&str, (usize, usize)>::new();
            for (at, v) in self.iter().enumerate() {
                if crate::spoken::is_identifier(&v.text) {
                    declared.entry(v.text.as_str()).or_insert((0, at)).0 += 1;
                }
            }
            let mut ranked: Vec<_> = declared.into_iter().collect();
            ranked.sort_by_key(|&(text, (count, _))| (std::cmp::Reverse(count), text));
            ranked.into_iter().map(|(_, (_, at))| at).collect()
        })
    }
    fn sounds(&self, language: &str) -> &crate::spoken::Index {
        let english = crate::spoken::names_letters(language);
        self.0.sounds[usize::from(english)]
            .get_or_init(|| crate::spoken::Index::build(self, language))
    }
}
impl std::ops::Deref for Terms {
    type Target = [Vocabulary];
    fn deref(&self) -> &[Vocabulary] {
        &self.0.entries
    }
}
impl From<Vec<Vocabulary>> for Terms {
    fn from(entries: Vec<Vocabulary>) -> Self {
        Self(std::sync::Arc::new(TermTables {
            entries,
            ..Default::default()
        }))
    }
}
impl FromIterator<Vocabulary> for Terms {
    fn from_iter<I: IntoIterator<Item = Vocabulary>>(entries: I) -> Self {
        entries.into_iter().collect::<Vec<_>>().into()
    }
}
impl std::fmt::Debug for Terms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.entries.fmt(f)
    }
}
impl Serialize for Terms {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.entries.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Terms {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<Vocabulary>::deserialize(deserializer).map(Self::from)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub mappings: Vec<Mapping>,
    pub vocabulary: Terms,
    pub cleanup: Cleanup,
    /// Enhanced cleanup: `disabled`, `managed`, `claude`, `codex`, or `local`.
    pub enhanced: String,
    /// Apply repository suggestions that have one candidate without review.
    pub auto_accept: bool,
    /// ISO code of the recognition language, or `auto`.
    pub language: String,
    /// Id of the recognition model the recording uses.
    pub recognizer: String,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            mappings: vec![],
            vocabulary: Terms::default(),
            cleanup: Cleanup::default(),
            enhanced: "disabled".into(),
            auto_accept: false,
            language: "en".into(),
            recognizer: "small.en".into(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub start: usize,
    pub end: usize,
    pub original: String,
    pub candidates: Vec<Vocabulary>,
    pub conflict: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppliedEdit {
    pub start: usize,
    pub end: usize,
    pub original: String,
    pub replacement: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResultText {
    pub raw: String,
    pub text: String,
    pub basic: String,
    pub suggestions: Vec<Suggestion>,
    pub status: String,
    pub edits: Vec<AppliedEdit>,
}
/// Whether two mapping phrases are the same words, ignoring case and spacing by the rule
/// `phrase_regex` matches with.
pub fn same_phrase(a: &str, b: &str) -> bool {
    let words =
        |text: &str| crate::fold::fold(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    words(a) == words(b)
}
fn phrase_regex(phrase: &str) -> Option<regex::Regex> {
    if phrase.trim().is_empty() {
        return None;
    }
    regex::Regex::new(&format!(
        r"(?i){}",
        phrase
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"\s+")
    ))
    .ok()
}
fn boundary(text: &str, start: usize, end: usize) -> bool {
    let word = crate::fold::is_word;
    !text[..start].chars().next_back().is_some_and(word)
        && !text[end..].chars().next().is_some_and(word)
}
#[derive(Default)]
pub struct Masked {
    pub text: String,
    pub literals: Vec<String>,
    pub ranges: Vec<(usize, usize)>,
}
impl Masked {
    fn token(&mut self, literal: &str) -> String {
        let token = format!("CONCHPROTECTED{}X", self.literals.len());
        self.literals.push(literal.into());
        token
    }
    pub fn restore(&self, text: &str) -> Option<String> {
        let pattern = regex::Regex::new(r"CONCHPROTECTED\d+X").unwrap();
        let expected: Vec<_> = (0..self.literals.len())
            .map(|i| format!("CONCHPROTECTED{i}X"))
            .collect();
        let actual: Vec<_> = pattern.find_iter(text).map(|m| m.as_str()).collect();
        if actual != expected {
            return None;
        }
        let mut out = text.to_owned();
        for (token, literal) in expected.iter().zip(&self.literals) {
            out = out.replacen(token, literal, 1);
        }
        Some(out)
    }
}
/// Spans of `"..."`, `` `...` `` and `'...'` on one line. A single quote opens
/// only after a non-word character and closes only before one, so the
/// apostrophes in "don't ... it's" do not pair up.
fn quote_spans(text: &str) -> Vec<(usize, usize)> {
    let word = crate::fold::is_word;
    let starts_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut spans = vec![];
    let mut at = 0;
    while let Some(offset) = text[at..].find(['"', '\'', '`']) {
        let start = at + offset;
        let mark = text.as_bytes()[start] as char;
        at = start + 1;
        if mark == '\'' && text[..start].chars().next_back().is_some_and(word) {
            continue;
        }
        let line_end = text[at..].find('\n').map_or(text.len(), |n| at + n);
        let close = text[at..line_end].match_indices(mark).find(|(i, _)| {
            // A mark right after the quote attaches to the quote, not to a following word.
            mark != '\'' || !text[at + i + 1..].chars().next().is_some_and(starts_word)
        });
        if let Some((i, _)) = close {
            let end = at + i + 1;
            spans.push((start, end));
            at = end;
        }
    }
    spans
}
pub fn mask(raw: &str, snapshot: &Snapshot) -> Masked {
    mask_with(
        raw,
        &snapshot.mappings,
        &snapshot.vocabulary,
        &[],
        &snapshot.cleanup.excluded,
    )
}
/// Whether each byte value occurs in `text`. Text that lacks a byte of a term cannot
/// contain the term, which rules out most of a large vocabulary without searching for it.
fn bytes_present(text: &str) -> [bool; 256] {
    let mut present = [false; 256];
    for byte in text.bytes() {
        present[byte as usize] = true;
    }
    present
}
/// Masks `raw` as `mask` does, with the mappings, the terms kept as written (`vocabulary`
/// and `literals`), and the excluded terms given apart.
fn mask_with(
    raw: &str,
    mappings: &[Mapping],
    vocabulary: &[Vocabulary],
    literals: &[&str],
    excluded: &[String],
) -> Masked {
    let mut spans: Vec<(usize, usize, String)> = vec![];
    let mut groups = std::collections::BTreeMap::<String, Vec<&Mapping>>::new();
    for m in mappings
        .iter()
        .filter(|m| m.enabled && !m.phrase.trim().is_empty())
    {
        groups
            .entry(crate::fold::fold(
                &m.phrase.split_whitespace().collect::<Vec<_>>().join(" "),
            ))
            .or_default()
            .push(m);
    }
    for (phrase, choices) in groups {
        let local: Vec<_> = choices.iter().filter(|m| m.repository.is_some()).collect();
        let options: Vec<_> = if local.is_empty() {
            choices.iter().collect()
        } else {
            local
        };
        let replacements: std::collections::BTreeSet<_> =
            options.iter().map(|m| m.replacement.as_str()).collect();
        if let Some(re) = phrase_regex(&phrase) {
            for m in re
                .find_iter(raw)
                .filter(|m| boundary(raw, m.start(), m.end()))
            {
                let replacement = if replacements.len() == 1 {
                    *replacements.first().unwrap()
                } else {
                    m.as_str()
                };
                spans.push((m.start(), m.end(), replacement.into()));
            }
        }
    }
    spans.sort_by_key(|(s, e, _)| (std::cmp::Reverse(e - s), *s));
    let mut chosen: Vec<(usize, usize, String)> = vec![];
    for span in spans {
        if !chosen.iter().any(|s| span.0 < s.1 && s.0 < span.1) {
            chosen.push(span);
        }
    }
    let quotes = quote_spans(raw);
    for &(quote_start, quote_end) in &quotes {
        let crossing = chosen.iter().any(|(start, end, _)| {
            *start < quote_end
                && quote_start < *end
                && !(*start >= quote_start && *end <= quote_end)
        });
        if crossing {
            continue;
        }
        let mut inside: Vec<_> = chosen
            .iter()
            .filter(|(start, end, _)| *start >= quote_start && *end <= quote_end)
            .cloned()
            .collect();
        inside.sort_by_key(|span| std::cmp::Reverse(span.0));
        let mut literal = raw[quote_start..quote_end].to_owned();
        for (start, end, replacement) in inside {
            literal.replace_range(start - quote_start..end - quote_start, &replacement);
        }
        chosen.retain(|(start, end, _)| !(*start >= quote_start && *end <= quote_end));
        chosen.push((quote_start, quote_end, literal));
    }
    let mut protected: Vec<_> = quotes
        .iter()
        .map(|&(start, end)| (start, end, raw[start..end].to_owned()))
        .collect();
    let present = bytes_present(raw);
    for term in vocabulary
        .iter()
        .map(|v| v.text.as_str())
        .chain(literals.iter().copied())
    {
        if term.is_empty() || !term.bytes().all(|byte| present[byte as usize]) {
            continue;
        }
        for (start, literal) in raw.match_indices(term) {
            if boundary(raw, start, start + literal.len()) {
                protected.push((start, start + literal.len(), literal.into()));
            }
        }
    }
    for term in excluded {
        if let Some(re) = phrase_regex(term) {
            protected.extend(
                re.find_iter(raw)
                    .filter(|m| boundary(raw, m.start(), m.end()))
                    .map(|m| (m.start(), m.end(), m.as_str().into())),
            );
        }
    }
    protected.sort_by_key(|(s, e, _)| (std::cmp::Reverse(e - s), *s));
    for span in protected {
        if !chosen.iter().any(|s| span.0 < s.1 && s.0 < span.1) {
            chosen.push(span);
        }
    }
    chosen.sort_by_key(|s| s.0);
    let mut out = Masked::default();
    let mut at = 0;
    for (start, end, literal) in chosen {
        out.text.push_str(&raw[at..start]);
        out.ranges.push((start, end));
        let token = out.token(&literal);
        out.text.push_str(&token);
        at = end;
    }
    out.text.push_str(&raw[at..]);
    out
}
pub fn basic(masked: &str, cleanup: &Cleanup, language: &str) -> String {
    let fillers: &[String] = match cleanup.fillers.get(language) {
        Some(list) if language != crate::languages::AUTO => list,
        _ => &[],
    };
    if fillers.iter().all(|filler| filler.trim().is_empty()) {
        return masked.into();
    }
    let mut text = masked.to_owned();
    for filler in fillers {
        if let Some(re) = phrase_regex(filler) {
            let spans: Vec<_> = re
                .find_iter(&text)
                .filter(|m| {
                    boundary(&text, m.start(), m.end())
                        && !text[..m.start()].ends_with(['/', '.', '\\', '-'])
                        && !text[m.end()..].starts_with(['/', '.', '\\', '-'])
                })
                .map(|m| (m.start(), m.end()))
                .collect();
            for (start, mut end) in spans.into_iter().rev() {
                if text[end..].starts_with(',') {
                    end += 1;
                }
                text.replace_range(start..end, "");
            }
        }
    }
    let spaces = regex::Regex::new(r"[ \t]{2,}").unwrap();
    let punctuation = regex::Regex::new(r"\s+([,.;:!?])").unwrap();
    text = spaces.replace_all(&text, " ").into_owned();
    text = punctuation.replace_all(&text, "$1").into_owned();
    text.trim_matches(|c: char| c.is_whitespace() || c == ',')
        .to_owned()
}
fn spoken(text: &str) -> String {
    static CAMEL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let camel = CAMEL.get_or_init(|| regex::Regex::new(r"([\p{Ll}\p{N}\p{M}])(\p{Lu})").unwrap());
    camel
        .replace_all(text, "$1 $2")
        .split(|c: char| !(c.is_alphanumeric() || crate::fold::is_mark(c)))
        .filter(|w| !w.is_empty())
        .map(crate::fold::fold)
        .collect::<Vec<_>>()
        .join(" ")
}
/// Adds suggestions for words the recognizer spelled differently from an
/// indexed term. Where two spans overlap, the closer match wins, then the
/// longer span, and an exact word-sequence match from `suggestions` wins over
/// both.
fn add_sound_alikes(
    text: &str,
    snapshot: &Snapshot,
    protected: &[(usize, usize)],
    groups: &mut std::collections::BTreeMap<(usize, usize, bool), Vec<Vocabulary>>,
) {
    let found = crate::spoken::find_in(
        text,
        snapshot.vocabulary.sounds(&snapshot.language),
        &snapshot.vocabulary,
        protected,
    );
    let mut best = std::collections::BTreeMap::<(usize, usize), usize>::new();
    for m in &found {
        best.entry((m.start, m.end))
            .and_modify(|d| *d = (*d).min(m.distance))
            .or_insert(m.distance);
    }
    let mut order: Vec<_> = best.into_iter().collect();
    order
        .sort_by_key(|&((start, end), distance)| (distance, std::cmp::Reverse(end - start), start));
    let mut kept: Vec<(usize, usize)> = vec![];
    for ((start, end), distance) in order {
        if distance > 0 && groups.contains_key(&(start, end, false)) {
            continue;
        }
        let overlaps = |&(s, e): &(usize, usize)| start < e && s < end && (s, e) != (start, end);
        if kept.iter().any(overlaps) || groups.keys().any(|&(s, e, _)| overlaps(&(s, e))) {
            continue;
        }
        kept.push((start, end));
        for m in found
            .iter()
            .filter(|m| (m.start, m.end) == (start, end) && m.distance == distance)
        {
            let term = &snapshot.vocabulary[m.term];
            let candidates = groups.entry((start, end, false)).or_default();
            if !candidates.iter().any(|c| {
                c.text == term.text && c.repository == term.repository && c.file == term.file
            }) {
                candidates.push(term.clone());
            }
        }
    }
}
pub fn suggestions(text: &str, snapshot: &Snapshot) -> Vec<Suggestion> {
    let mut groups = std::collections::BTreeMap::<(usize, usize, bool), Vec<Vocabulary>>::new();
    // Indexed terms and mapped replacements already in the text are not suggested over.
    let replacements: Vec<&str> = snapshot
        .mappings
        .iter()
        .filter(|m| m.enabled)
        .map(|m| m.replacement.as_str())
        .collect();
    let protected = mask_with(
        text,
        &[],
        &snapshot.vocabulary,
        &replacements,
        &snapshot.cleanup.excluded,
    );
    let normalized = spoken(text);
    let present = bytes_present(&normalized);
    for (v, phrase) in snapshot
        .vocabulary
        .iter()
        .zip(snapshot.vocabulary.phrases())
    {
        let Some(phrase) = phrase.as_deref() else {
            continue;
        };
        if !phrase.bytes().all(|byte| present[byte as usize]) || !normalized.contains(phrase) {
            continue;
        }
        if let Some(re) = phrase_regex(phrase) {
            for m in re.find_iter(text).filter(|m| {
                boundary(text, m.start(), m.end())
                    && !protected
                        .ranges
                        .iter()
                        .any(|(start, end)| m.start() < *end && *start < m.end())
            }) {
                groups
                    .entry((m.start(), m.end(), false))
                    .or_default()
                    .push(v.clone());
            }
        }
    }
    add_sound_alikes(text, snapshot, &protected.ranges, &mut groups);
    for m in snapshot
        .mappings
        .iter()
        .filter(|m| m.enabled && m.repository.is_some())
    {
        let alternatives: Vec<_> = snapshot
            .mappings
            .iter()
            .filter(|a| a.enabled && a.repository.is_some() && same_phrase(&a.phrase, &m.phrase))
            .collect();
        if !alternatives.iter().any(|a| a.replacement != m.replacement) {
            continue;
        }
        if let Some(re) = phrase_regex(&m.phrase) {
            for found in re
                .find_iter(text)
                .filter(|m| boundary(text, m.start(), m.end()))
            {
                let candidates = groups
                    .entry((found.start(), found.end(), true))
                    .or_default();
                if !candidates.iter().any(|v| {
                    v.text == m.replacement && v.repository == *m.repository.as_ref().unwrap()
                }) {
                    candidates.push(Vocabulary {
                        text: m.replacement.clone(),
                        repository: m.repository.clone().unwrap(),
                        file: "explicit mapping".into(),
                    });
                }
            }
        }
    }
    groups
        .into_iter()
        .map(|((start, end, conflict), candidates)| Suggestion {
            start,
            end,
            original: text[start..end].into(),
            candidates,
            conflict,
        })
        .collect()
}
/// Opens every recognition hint; `strip_hint_echo` reads the terms after it.
pub(crate) const HINT_PREFIX: &str = "Vocabulary: ";
/// Largest hint sent to the recognizer. whisper.cpp keeps at most 224 prompt
/// tokens, and an identifier costs about three.
pub const RECOGNITION_HINT_BYTES: usize = 400;
/// Longest mapping replacement worth spending hint space on.
const HINT_TERM_BYTES: usize = 40;
/// Enabled mapping replacements come first, then indexed identifiers by
/// number of declarations and spelling. English limits the replacements to
/// compound identifiers.
pub fn recognition_hint(snapshot: &Snapshot) -> String {
    let mut terms: Vec<&str> = snapshot
        .mappings
        .iter()
        .filter(|m| m.enabled)
        .map(|m| m.replacement.trim())
        // A list of ordinary replacements biases every chunk toward title case
        // and sentence completions. Mappings still run on the recognized words.
        .filter(|t| !t.is_empty() && t.len() <= HINT_TERM_BYTES && !t.contains('\n'))
        .filter(|t| snapshot.language != "en" || crate::spoken::is_compound_identifier(t))
        .collect();
    terms.extend(
        snapshot
            .vocabulary
            .identifiers()
            .iter()
            .map(|&at| snapshot.vocabulary[at].text.as_str()),
    );
    let mut chosen: Vec<&str> = vec![];
    let mut seen = std::collections::HashSet::new();
    // The prefix and the closing period.
    let mut size = HINT_PREFIX.len() + 1;
    for term in terms {
        let separator = if chosen.is_empty() { 0 } else { 2 };
        // `strip_hint_echo` reads the terms back by splitting at commas.
        if term.contains(',')
            || size + separator + term.len() > RECOGNITION_HINT_BYTES
            || !seen.insert(term)
        {
            continue;
        }
        size += separator + term.len();
        chosen.push(term);
    }
    if chosen.is_empty() {
        return String::new();
    }
    format!("{HINT_PREFIX}{}.", chosen.join(", "))
}
/// Removes sentences in which the recognizer repeated `hint` (from
/// `recognition_hint`) in place of speech. Given a pause, whisper sometimes
/// answers with its prompt as a comma-separated list of the hint's terms. A
/// sentence is dropped when it is a comma-separated list in which at least two
/// items are hint terms, in hint order and ignoring case, and at most one item
/// is not, because the recognizer can misspell one term ("C2" for "C#"). A
/// dictated sentence of that form is dropped too.
pub fn strip_hint_echo(text: &str, hint: &str) -> String {
    let Some(list) = hint
        .strip_prefix(HINT_PREFIX)
        .and_then(|list| list.strip_suffix('.'))
    else {
        return text.into();
    };
    let terms: Vec<String> = list.split(", ").map(crate::fold::fold).collect();
    let parts = sentences(text);
    let kept: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|sentence| !echoes_hint(sentence, &terms))
        .collect();
    if kept.len() == parts.len() {
        return text.into();
    }
    kept.concat().trim_end().to_owned()
}
/// Splits `text` after each run of `.`, `?`, or `!` that is followed by
/// whitespace or the end, keeping that whitespace with the sentence before it.
/// A period inside a word ("config.rs") or after an abbreviation ("e.g.") does
/// not end a sentence.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let ends = matches!(c, '.' | '?' | '!')
            && chars.peek().is_none_or(|&(_, next)| next.is_whitespace())
            && !(c == '.' && abbreviation(&text[start..at]));
        if !ends {
            continue;
        }
        let mut end = at + c.len_utf8();
        while let Some(&(at, space)) = chars.peek().filter(|(_, next)| next.is_whitespace()) {
            end = at + space.len_utf8();
            chars.next();
        }
        out.push(&text[start..end]);
        start = end;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}
/// Whether the last word of `before`, which a period follows, is an
/// abbreviation: single letters joined by periods ("e.g", "U.S") or a short
/// title or Latin form.
fn abbreviation(before: &str) -> bool {
    const SHORT: [&str; 9] = ["cf", "dr", "etc", "mr", "mrs", "ms", "st", "viz", "vs"];
    let word = before
        .rsplit(char::is_whitespace)
        .next()
        .unwrap_or_default();
    let letters: Vec<&str> = word.split('.').collect();
    (letters.len() > 1
        && letters
            .iter()
            .all(|part| part.chars().count() == 1 && part.chars().all(char::is_alphabetic)))
        || SHORT.contains(&crate::fold::fold(word).as_str())
}
/// Whether `sentence` lists hint `terms` as `strip_hint_echo` describes. The
/// one item that is not a term has at most as many words as the longest term,
/// as a misspelled term would, so a clause such as "and the build logs" is
/// never taken for one.
fn echoes_hint(sentence: &str, terms: &[String]) -> bool {
    let body = sentence.trim();
    let label = HINT_PREFIX.trim_end();
    let body = body
        .get(..label.len())
        .filter(|start| start.eq_ignore_ascii_case(label))
        .map_or(body, |_| &body[label.len()..]);
    let items: Vec<&str> = body.split(',').map(str::trim).collect();
    let longest = terms
        .iter()
        .map(|term| term.split_whitespace().count())
        .max()
        .unwrap_or(0);
    // A term may end in its own period ("Inc."), so an item matches as written,
    // without the sentence's closing mark ("Inc.." is "Inc." and a period), or
    // without any closing punctuation.
    let forms = |item: &str| {
        let closing = ['.', '?', '!'];
        [
            item,
            item.strip_suffix(closing).unwrap_or(item),
            item.trim_end_matches(closing),
        ]
        .map(crate::fold::fold)
    };
    let mut next = 0;
    let mut matched = 0;
    let mut other = 0;
    for item in &items {
        let forms = forms(item);
        if let Some(at) = terms[next..].iter().position(|term| forms.contains(term)) {
            next += at + 1;
            matched += 1;
        } else if terms[..next].iter().any(|term| forms.contains(term)) {
            // A term before the last match: out of hint order.
            return false;
        } else {
            other += 1;
            if other > 1 || item.split_whitespace().count() > longest {
                return false;
            }
        }
    }
    matched >= 2
}
/// Use the words Whisper heard on both sides of a cut. A cleaner sees each
/// part alone and can capitalize the start of an unfinished sentence.
pub(crate) fn connect_parts(
    parts: &mut [String],
    mut cleaned: Option<&mut [String]>,
    snapshot: &Snapshot,
) {
    if snapshot.language != "en" {
        return;
    }
    let mut last_clean: Option<usize> = None;
    for at in 0..parts.len() {
        if let Some(ref mut output) = cleaned
            && !output[at].is_empty()
        {
            if let Some(last) = last_clean {
                let (left, right) = output.split_at_mut(at);
                connect(
                    &mut left[last],
                    &mut right[0],
                    Some((&parts[last], &parts[at])),
                    snapshot,
                );
            }
            last_clean = Some(at);
        }
        if at > 0 {
            let (left, right) = parts.split_at_mut(at);
            connect(&mut left[at - 1], &mut right[0], None, snapshot);
        }
    }
}

fn connect(
    left: &mut String,
    right: &mut str,
    original: Option<(&str, &str)>,
    snapshot: &Snapshot,
) {
    let (before, after) = original.unwrap_or((left.as_str(), right));
    fn last(text: &str) -> Option<&str> {
        text.trim_end_matches('.').split_whitespace().next_back()
    }
    let unfinished = matches!(
        last(before),
        Some("a" | "an" | "the" | "my" | "your" | "our" | "their" | "because" | "whether" | "if")
    );
    let open = left.ends_with([',', ';']) || left.ends_with(char::is_alphanumeric);
    let added_stop =
        before.ends_with(char::is_alphanumeric) && after.starts_with(char::is_lowercase);
    let interrupted =
        (unfinished || added_stop) && left.ends_with('.') && last(before) == last(left);
    if !open && !interrupted {
        return;
    }
    // Only undo a cleaner's change of the initial, or a capital on a common
    // function word after a dangling article, possessive or conjunction.
    let first = after.split_whitespace().next().unwrap_or_default();
    let word = right.split_whitespace().next().unwrap_or_default();
    if !first.eq_ignore_ascii_case(word)
        || !first.bytes().all(|c| c.is_ascii_alphabetic())
        || !(first.starts_with(char::is_lowercase)
            || (unfinished && matches!(first, "We" | "It" | "They" | "You" | "The" | "He" | "She")))
    {
        return;
    }
    let lower = word.starts_with(|c: char| c.is_ascii_uppercase())
        && word[1..] == first[1..]
        && !mask(after, snapshot)
            .ranges
            .iter()
            .any(|&(start, _)| start == 0);
    if !open {
        if mask(before, snapshot)
            .ranges
            .iter()
            .any(|&(_, end)| end >= before.trim_end_matches('.').len())
        {
            return;
        }
        left.truncate(left.trim_end_matches('.').len());
    }
    if lower {
        right[..1].make_ascii_lowercase();
    }
}

/// Whether masking each part protects the same literals as masking the whole
/// text. A mapping or a quotation that spans two parts is protected in the
/// whole text and in neither part.
pub fn parts_mask_like_whole(parts: &[String], snapshot: &Snapshot) -> bool {
    if parts.len() < 2 {
        return true;
    }
    let whole = mask(&parts.join(" "), snapshot).literals;
    let split: Vec<String> = parts
        .iter()
        .flat_map(|part| mask(part, snapshot).literals)
        .collect();
    whole == split
}
pub fn prepare(raw: &str, snapshot: &Snapshot) -> ResultText {
    let masked = mask(raw, snapshot);
    let text = masked
        .restore(&basic(&masked.text, &snapshot.cleanup, &snapshot.language))
        .unwrap_or_else(|| raw.into());
    let mut result = ResultText {
        raw: raw.into(),
        basic: text.clone(),
        suggestions: suggestions(&text, snapshot),
        text,
        edits: vec![],
        status: "Prepared locally".into(),
    };
    auto_accept(&mut result, snapshot);
    result
}
/// Accepts every repository suggestion whose candidates all spell the same
/// replacement when the snapshot opts in. Each acceptance is recorded as an
/// edit, so Undo restores the heard words. A suggestion that conflicts with
/// mappings, names several different replacements, or overlaps another
/// suggestion stays for review.
pub fn auto_accept(result: &mut ResultText, snapshot: &Snapshot) {
    if !snapshot.auto_accept {
        return;
    }
    let eligible = |at: usize, suggestion: &Suggestion, all: &[Suggestion]| {
        !suggestion.conflict
            && suggestion
                .candidates
                .windows(2)
                .all(|pair| pair[0].text == pair[1].text)
            && !suggestion.candidates.is_empty()
            && !all.iter().enumerate().any(|(other, s)| {
                other != at && suggestion.start < s.end && s.start < suggestion.end
            })
    };
    while let Some(index) = result
        .suggestions
        .iter()
        .enumerate()
        .position(|(at, s)| eligible(at, s, &result.suggestions))
    {
        if accept_suggestion(result, index, 0).is_err() {
            result.suggestions.remove(index);
        }
    }
}

pub fn validate_enhanced(before: &str, after: &str, masked: &Masked) -> Option<String> {
    if before.contains("CONCHPROTECTED") && masked.literals.is_empty() {
        return None;
    }
    if after.trim().is_empty() && !before.trim().is_empty() {
        return None;
    }
    let constraints = regex::Regex::new(
        r"(?i)\b(?:not|no|never|without|must|only|before|after|at least|at most|don't|can't|cannot|won't|shouldn't|mustn't|\d+(?:\.\d+)?)\b",
    )
    .unwrap();
    let extract = |s: &str| {
        constraints
            .find_iter(&straight_apostrophes(s))
            .map(|m| m.as_str().to_lowercase())
            .collect::<Vec<_>>()
    };
    if extract(before) != extract(after) {
        return None;
    }
    masked.restore(after)
}

/// Whether `after` is `before` cleaned: at least half of the words are left, in their order, and
/// at most one word in four is new. One new word is always allowed, for a corrected word in a
/// short text. A repeated word counts once, and a character of a script written without spaces
/// counts as a word.
pub fn keeps_the_words(before: &str, after: &str) -> bool {
    static WORD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        let unspaced = r"\p{Han}\p{Hiragana}\p{Katakana}\p{Thai}\p{Lao}\p{Khmer}\p{Myanmar}";
        regex::Regex::new(&format!(r"[{unspaced}]|[\p{{L}}\p{{N}}_'&&[^{unspaced}]]+")).unwrap()
    });
    let words = |text: &str| -> Vec<String> {
        let text = straight_apostrophes(text).to_lowercase();
        let mut words: Vec<_> = WORD.find_iter(&text).map(|m| m.as_str().into()).collect();
        words.dedup();
        words
    };
    let (before, after) = (words(before), words(after));
    // The length of the longest common subsequence, one row at a time.
    let mut kept = vec![0; after.len() + 1];
    for word in &before {
        let mut diagonal = 0;
        for (i, other) in after.iter().enumerate() {
            let above = kept[i + 1];
            kept[i + 1] = if word == other {
                diagonal + 1
            } else {
                above.max(kept[i])
            };
            diagonal = above;
        }
    }
    let kept = kept[after.len()];
    kept * 2 >= before.len() && after.len() - kept <= (after.len() / 4).max(1)
}
/// Models often write a curly apostrophe where the transcript has a straight one.
fn straight_apostrophes(text: &str) -> String {
    text.replace('\u{2019}', "'")
}
pub fn edit_result(result: &mut ResultText, text: String) {
    result.edits.retain_mut(|edit| {
        let positions: Vec<_> = text
            .match_indices(&edit.replacement)
            .map(|(at, _)| at)
            .collect();
        if positions.len() != 1 {
            return false;
        }
        edit.start = positions[0];
        edit.end = edit.start + edit.replacement.len();
        true
    });
    result.suggestions.retain_mut(|suggestion| {
        let positions: Vec<_> = text
            .match_indices(&suggestion.original)
            .map(|(at, _)| at)
            .collect();
        if positions.len() != 1 {
            return false;
        }
        suggestion.start = positions[0];
        suggestion.end = suggestion.start + suggestion.original.len();
        true
    });
    result.text = text;
}
fn replace_known(result: &mut ResultText, start: usize, end: usize, replacement: &str) {
    let shift = replacement.len() as isize - (end - start) as isize;
    result.text.replace_range(start..end, replacement);
    result.edits.retain_mut(|edit| {
        if edit.start < end && start < edit.end {
            return false;
        }
        if edit.start >= end {
            edit.start = (edit.start as isize + shift) as usize;
            edit.end = (edit.end as isize + shift) as usize;
        }
        true
    });
    result.suggestions.retain_mut(|suggestion| {
        if suggestion.start < end && start < suggestion.end {
            return false;
        }
        if suggestion.start >= end {
            suggestion.start = (suggestion.start as isize + shift) as usize;
            suggestion.end = (suggestion.end as isize + shift) as usize;
        }
        true
    });
}
/// The place of an item that the window names whole, because its list can be older than the
/// result.
pub fn place<T: PartialEq>(items: &[T], item: &T) -> Result<usize, String> {
    items
        .iter()
        .position(|other| other == item)
        .ok_or_else(|| "The result changed. Choose again.".into())
}
pub fn accept_suggestion(
    result: &mut ResultText,
    index: usize,
    candidate: usize,
) -> Result<(), String> {
    let suggestion = result
        .suggestions
        .get(index)
        .ok_or("Suggestion is unavailable")?
        .clone();
    let replacement = suggestion
        .candidates
        .get(candidate)
        .ok_or("Candidate is unavailable")?
        .text
        .clone();
    if result.text.get(suggestion.start..suggestion.end) != Some(&suggestion.original) {
        return Err("Suggestion is stale".into());
    }
    result.suggestions.remove(index);
    replace_known(result, suggestion.start, suggestion.end, &replacement);
    result.edits.push(AppliedEdit {
        start: suggestion.start,
        end: suggestion.start + replacement.len(),
        original: suggestion.original,
        replacement,
    });
    Ok(())
}
/// The explicit mapping that makes a repository suggestion apply by itself on
/// later recordings: the phrase as heard, replaced by the chosen candidate.
/// The mapping is scoped to the candidate's repository.
pub fn mapping_for(result: &ResultText, index: usize, candidate: usize) -> Result<Mapping, String> {
    let suggestion = result
        .suggestions
        .get(index)
        .ok_or("Suggestion is unavailable")?;
    if suggestion.conflict {
        return Err("Resolve the mapping conflict on Mappings in Vocabulary".into());
    }
    let candidate = suggestion
        .candidates
        .get(candidate)
        .ok_or("Candidate is unavailable")?;
    Ok(Mapping {
        phrase: crate::fold::fold(
            &suggestion
                .original
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ),
        replacement: candidate.text.clone(),
        repository: Some(candidate.repository.clone()).filter(|id| !id.is_empty()),
        enabled: true,
    })
}
pub fn undo_edit(result: &mut ResultText, index: usize) -> Result<(), String> {
    let edit = result
        .edits
        .get(index)
        .ok_or("Edit is unavailable")?
        .clone();
    if result.text.get(edit.start..edit.end) != Some(&edit.replacement) {
        return Err("Edited span changed; undo manually".into());
    }
    result.edits.remove(index);
    replace_known(result, edit.start, edit.end, &edit.original);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mapping(phrase: &str, replacement: &str, repository: Option<&str>) -> Mapping {
        Mapping {
            phrase: phrase.into(),
            replacement: replacement.into(),
            repository: repository.map(str::to_owned),
            enabled: true,
        }
    }
    fn parts(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).into()).collect()
    }
    #[test]
    fn an_item_is_found_whole_after_the_list_changed() {
        let suggestion = |start: usize, text: &str, conflict| Suggestion {
            start,
            end: start + 9,
            original: "max group".into(),
            candidates: vec![Vocabulary {
                text: text.into(),
                ..Default::default()
            }],
            conflict,
        };
        // A mapping conflict and a repository suggestion can cover the same words.
        let conflict = suggestion(6, "maxGroup", true);
        let repository = suggestion(6, "maxGroups", false);
        let later = suggestion(20, "maxGroups", false);
        let mut items = vec![repository.clone(), conflict.clone(), later.clone()];
        assert_eq!(place(&items, &conflict), Ok(1));
        items.remove(0);
        assert_eq!(place(&items, &later), Ok(1));
        let gone = Err("The result changed. Choose again.".to_string());
        assert_eq!(place(&items, &repository), gone);
        assert_eq!(place(&items, &suggestion(20, "MaxGroups", false)), gone);
    }
    #[test]
    fn parts_that_contain_every_protected_span_mask_like_the_whole_text() {
        let snapshot = Snapshot {
            mappings: vec![mapping("alpha beta", "Widget", None)],
            ..Default::default()
        };
        assert!(parts_mask_like_whole(
            &parts(&["say alpha beta.", "then \"quote\" it."]),
            &snapshot
        ));
        assert!(parts_mask_like_whole(&parts(&["only one part"]), &snapshot));
        assert!(parts_mask_like_whole(&[], &snapshot));
    }
    #[test]
    fn a_mapping_that_spans_two_parts_does_not_mask_like_the_whole_text() {
        let snapshot = Snapshot {
            mappings: vec![mapping("alpha beta", "Widget", None)],
            ..Default::default()
        };
        assert!(!parts_mask_like_whole(
            &parts(&["say alpha", "beta."]),
            &snapshot
        ));
    }
    #[test]
    fn a_quotation_that_spans_two_parts_does_not_mask_like_the_whole_text() {
        let snapshot = Snapshot::default();
        assert!(!parts_mask_like_whole(
            &parts(&["say \"um", "hello\""]),
            &snapshot
        ));
    }
    #[test]
    fn repeated_accepted_replacements_keep_independent_undo() {
        let snapshot = Snapshot {
            vocabulary: vec![Vocabulary {
                text: "maxGroups".into(),
                ..Default::default()
            }]
            .into(),
            ..Default::default()
        };
        let mut result = prepare("max groups and max groups", &snapshot);
        accept_suggestion(&mut result, 0, 0).unwrap();
        accept_suggestion(&mut result, 0, 0).unwrap();
        assert_eq!(result.edits.len(), 2);
        undo_edit(&mut result, 0).unwrap();
        assert_eq!(result.text, "max groups and maxGroups");
    }
    #[test]
    fn quoted_occurrence_does_not_suppress_unquoted_suggestion() {
        let snapshot = Snapshot {
            vocabulary: vec![Vocabulary {
                text: "maxGroups".into(),
                ..Default::default()
            }]
            .into(),
            ..Default::default()
        };
        let result = prepare("'max groups' and max groups", &snapshot);
        assert_eq!(result.suggestions.len(), 1);
        assert_eq!(result.suggestions[0].start, 17);
    }
    #[test]
    fn basic_leaves_apostrophes_in_contractions_alone() {
        let text = "I don't know what it's doing and we can't tell";
        assert_eq!(prepare(text, &Snapshot::default()).text, text);
    }
    #[test]
    fn contractions_are_not_masked_as_quotes() {
        let text = "I don't know what it's doing";
        let masked = mask(text, &Snapshot::default());
        assert_eq!(masked.text, text);
        assert!(masked.literals.is_empty());
    }
    #[test]
    fn single_quotes_after_contractions_still_mask_as_quotes() {
        let text = "I don't know 'max groups' and it's 'fine'";
        let masked = mask(text, &Snapshot::default());
        assert_eq!(masked.literals, ["'max groups'", "'fine'"]);
        assert_eq!(
            masked.text,
            "I don't know CONCHPROTECTED0X and it's CONCHPROTECTED1X"
        );
    }
    #[test]
    fn apostrophes_inside_single_quotes_stay_in_the_quote() {
        let masked = mask("say 'it's fine' now", &Snapshot::default());
        assert_eq!(masked.literals, ["'it's fine'"]);
    }
    #[test]
    fn enhanced_output_keeps_contractions_intact() {
        let text = "I don't know what it's doing";
        let masked = mask(text, &Snapshot::default());
        assert_eq!(
            validate_enhanced(&masked.text, "I don't know what it's doing", &masked).unwrap(),
            text
        );
    }
    #[test]
    fn mapped_words_inside_quotes_preserve_other_quoted_fillers() {
        let snapshot = Snapshot {
            mappings: vec![mapping("foo", "BAR", None)],
            ..Default::default()
        };
        assert_eq!(prepare("say 'um foo' uh", &snapshot).text, "say 'um BAR'");
    }
    #[test]
    fn accepted_suggestion_can_be_undone_without_losing_manual_edits() {
        let mut s = Snapshot::default();
        s.vocabulary.push(Vocabulary {
            text: "maxGroups".into(),
            ..Default::default()
        });
        let mut result = prepare("use max groups here", &s);
        accept_suggestion(&mut result, 0, 0).unwrap();
        assert_eq!(result.text, "use maxGroups here");
        edit_result(&mut result, "Please use maxGroups here today".into());
        undo_edit(&mut result, 0).unwrap();
        assert_eq!(result.text, "Please use max groups here today");
    }
    #[test]
    fn maps_original_longest_spans_once_and_preserves_exact_output() {
        let s = Snapshot {
            mappings: vec![
                mapping("pod", "POD", None),
                mapping("pod gee see", "podGC", None),
                mapping("podGC", "wrong", None),
            ],
            ..Default::default()
        };
        assert_eq!(
            prepare("POD gee see and pod, tripod", &s).text,
            "podGC and POD, tripod"
        );
    }
    #[test]
    fn auto_accept_applies_sound_alike_suggestions_as_undoable_edits() {
        let mut s = indexed(&["maxGroups", "podGC"]);
        assert_eq!(
            prepare("raise max group and pod gee see", &s).text,
            "raise max group and pod gee see"
        );
        s.auto_accept = true;
        let mut result = prepare("raise max group and pod gee see", &s);
        assert_eq!(result.text, "raise maxGroups and podGC");
        assert!(result.suggestions.is_empty());
        assert_eq!(result.edits.len(), 2);
        assert_eq!(result.basic, "raise max group and pod gee see");
        undo_edit(&mut result, 0).unwrap();
        assert_eq!(result.text, "raise max group and podGC");
    }
    #[test]
    fn auto_accept_leaves_ambiguous_and_conflicting_suggestions_for_review() {
        let mut s = indexed(&["maxGroups", "max_groups"]);
        s.auto_accept = true;
        let result = prepare("raise max groups", &s);
        assert_eq!(result.text, "raise max groups");
        assert_eq!(result.suggestions[0].candidates.len(), 2);
        let mut s = Snapshot {
            mappings: vec![
                mapping("foo", "Repo", Some("a")),
                mapping("foo", "Other", Some("b")),
            ],
            auto_accept: true,
            ..Default::default()
        };
        let result = prepare("foo", &s);
        assert_eq!(result.text, "foo");
        assert!(result.suggestions[0].conflict);
        s.mappings.clear();
        assert!(prepare("foo", &s).edits.is_empty());
    }
    #[test]
    fn auto_accept_applies_an_identifier_declared_in_several_files() {
        let mut s = indexed(&["maxGroups"]);
        s.vocabulary.push(Vocabulary {
            text: "maxGroups".into(),
            repository: "other".into(),
            file: "b.ts".into(),
        });
        s.auto_accept = true;
        let result = prepare("raise max groups", &s);
        assert_eq!(result.text, "raise maxGroups");
        assert_eq!(result.edits.len(), 1);
    }
    #[test]
    fn auto_accept_leaves_overlapping_suggestions_for_review() {
        let mut s = indexed(&["fooBar"]);
        s.mappings = vec![
            mapping("foo bar", "Repo", Some("a")),
            mapping("foo bar", "Other", Some("b")),
        ];
        s.auto_accept = true;
        let result = prepare("use foo bar", &s);
        assert_eq!(result.text, "use foo bar");
        assert!(result.suggestions.iter().any(|s| s.conflict));
        let mut s = indexed(&["maxGroups", "maxGroupsLimit"]);
        s.auto_accept = true;
        let result = prepare("set max groups limit", &s);
        assert_eq!(result.text, "set max groups limit");
        assert_eq!(result.suggestions.len(), 2);
    }
    #[test]
    fn repository_override_and_conflicts_stay_reviewable() {
        let mut s = Snapshot {
            mappings: vec![
                mapping("foo", "global", None),
                mapping("foo", "Repo", Some("a")),
            ],
            ..Default::default()
        };
        assert_eq!(prepare("foo", &s).text, "Repo");
        s.mappings.push(mapping("foo", "Other", Some("b")));
        let r = prepare("foo", &s);
        assert_eq!(r.text, "foo");
        assert!(r.suggestions[0].conflict);
        assert_eq!(r.suggestions[0].candidates.len(), 2);
    }
    #[test]
    fn basic_preserves_quotes_literals_negation_and_repetition() {
        let mut s = Snapshot {
            mappings: vec![mapping("you em", "um", None)],
            ..Default::default()
        };
        s.vocabulary.push(Vocabulary {
            text: "uh.py".into(),
            ..Default::default()
        });
        assert_eq!(
            prepare(
                "um, do not change 12 uh.py or 'uh' or you em uh, repeat repeat",
                &s
            )
            .text,
            "do not change 12 uh.py or 'uh' or um repeat repeat"
        );
        assert_eq!(prepare("um uh", &s).text, "");
        s.cleanup.fillers.clear();
        assert_eq!(prepare("um uh", &s).text, "um uh");
    }
    fn cleaned(text: &str, language: &str) -> String {
        let snapshot = Snapshot {
            language: language.into(),
            ..Default::default()
        };
        prepare(text, &snapshot).text
    }
    #[test]
    fn a_saved_hesitation_list_loads_as_the_english_list() {
        let legacy: Cleanup = serde_json::from_str(r#"{"fillers":["um","uh","er"]}"#).unwrap();
        assert_eq!(legacy.fillers.len(), 1);
        assert_eq!(legacy.fillers["en"], ["um", "uh", "er"]);
        let per_language: Cleanup =
            serde_json::from_str(r#"{"fillers":{"en":["um"],"pt":["tipo"]}}"#).unwrap();
        assert_eq!(per_language.fillers["en"], ["um"]);
        assert_eq!(per_language.fillers["pt"], ["tipo"]);
        let untouched: Cleanup = serde_json::from_str(r#"{"enhanced":"local"}"#).unwrap();
        assert_eq!(untouched.fillers["en"], ["um", "uh"]);
        let round_trip: Cleanup =
            serde_json::from_str(&serde_json::to_string(&per_language).unwrap()).unwrap();
        assert_eq!(round_trip.fillers, per_language.fillers);
    }
    #[test]
    fn english_starts_with_um_and_uh_and_every_other_language_with_none() {
        let cleanup = Cleanup::default();
        assert_eq!(cleanup.fillers["en"], ["um", "uh"]);
        assert_eq!(cleanup.fillers.len(), 1);
        assert_eq!(cleaned("so um I uh agree", "en"), "so I agree");
    }
    #[test]
    fn portuguese_and_german_keep_um_because_their_token_lists_are_empty() {
        assert_eq!(cleaned("o um carro", "pt"), "o um carro");
        assert_eq!(cleaned("um zwölf Uhr uh", "de"), "um zwölf Uhr uh");
        assert_eq!(cleaned("um carro", "fr"), "um carro");
    }
    #[test]
    fn auto_detect_removes_no_hesitation_token_even_when_english_has_some() {
        assert_eq!(cleaned("so um I uh agree", "auto"), "so um I uh agree");
        let mut snapshot = Snapshot {
            language: "auto".into(),
            ..Default::default()
        };
        snapshot
            .cleanup
            .fillers
            .insert("auto".into(), vec!["um".into()]);
        assert_eq!(prepare("so um I agree", &snapshot).text, "so um I agree");
    }
    #[test]
    fn hesitation_tokens_are_edited_per_language() {
        let mut snapshot = Snapshot {
            language: "pt".into(),
            ..Default::default()
        };
        snapshot
            .cleanup
            .fillers
            .insert("pt".into(), vec!["tipo".into()]);
        assert_eq!(
            prepare("é tipo muito bom, um carro", &snapshot).text,
            "é muito bom, um carro"
        );
        snapshot.language = "en".into();
        assert_eq!(
            prepare("é tipo muito bom, um carro", &snapshot).text,
            "é tipo muito bom, carro"
        );
        assert_eq!(prepare("um uh tipo", &snapshot).text, "tipo");
    }
    #[test]
    fn a_hesitation_token_with_non_ascii_letters_matches_regardless_of_case() {
        let mut snapshot = Snapshot {
            language: "de".into(),
            ..Default::default()
        };
        snapshot
            .cleanup
            .fillers
            .insert("de".into(), vec!["äh".into()]);
        assert_eq!(prepare("also ÄH ja äh gut", &snapshot).text, "also ja gut");
    }
    #[test]
    fn the_spoken_form_of_an_identifier_splits_camel_case_at_any_uppercase_letter() {
        assert_eq!(spoken("podGC"), "pod gc");
        assert_eq!(spoken("grünÄpfel"), "grün äpfel");
        assert_eq!(spoken("straßeÖl2Ärger"), "straße öl2 ärger");
    }
    #[test]
    fn mapping_phrases_compare_equal_when_only_their_non_ascii_case_differs() {
        assert!(same_phrase("Äpfel", "äpfel"));
        assert!(same_phrase("pod GC", "POD gc"));
        assert!(!same_phrase("Äpfel", "Apfel"));
    }
    fn in_language(language: &str) -> Snapshot {
        Snapshot {
            language: language.into(),
            ..Default::default()
        }
    }
    fn term_in(text: &str) -> Vocabulary {
        Vocabulary {
            text: text.into(),
            repository: "r".into(),
            file: "a.go".into(),
        }
    }
    /// Behavior table row "Mapping and identifier matching": Unicode case folding.
    fn mapping_folds_case(language: &str) {
        let mut snapshot = in_language(language);
        snapshot.mappings = vec![mapping("\u{E4}pfel und \u{F6}l", "Apfel\u{F6}l", None)];
        assert_eq!(
            prepare("zwei \u{C4}PFEL UND \u{D6}L bitte", &snapshot).text,
            "zwei Apfel\u{F6}l bitte"
        );
    }
    fn identifiers_fold_case(language: &str) {
        let mut snapshot = in_language(language);
        snapshot.vocabulary = vec![
            term_in("gr\u{FC}n\u{C4}pfel"),
            term_in("Stra\u{DF}e\u{D6}l"),
        ]
        .into();
        let exact = suggestions("zwei GR\u{DC}N \u{C4}PFEL bitte", &snapshot);
        assert_eq!(exact.len(), 1, "{language}");
        assert_eq!(exact[0].candidates[0].text, "gr\u{FC}n\u{C4}pfel");
        let sound = suggestions("die STRASSE \u{D6}L", &snapshot);
        assert_eq!(sound.len(), 1, "{language}");
        assert_eq!(sound[0].candidates[0].text, "Stra\u{DF}e\u{D6}l");
    }
    #[test]
    fn mapping_matching_folds_non_ascii_case_in_english() {
        mapping_folds_case("en");
    }
    #[test]
    fn mapping_matching_folds_non_ascii_case_in_another_language() {
        mapping_folds_case("de");
    }
    #[test]
    fn mapping_matching_folds_non_ascii_case_in_auto_detect() {
        mapping_folds_case("auto");
    }
    #[test]
    fn identifier_matching_folds_non_ascii_case_in_english() {
        identifiers_fold_case("en");
    }
    #[test]
    fn identifier_matching_folds_non_ascii_case_in_another_language() {
        identifiers_fold_case("de");
    }
    #[test]
    fn identifier_matching_folds_non_ascii_case_in_auto_detect() {
        identifiers_fold_case("auto");
    }
    #[test]
    fn conflicting_mappings_that_differ_only_in_greek_sigma_case_are_reported_not_applied() {
        assert!(same_phrase("\u{3A3}", "\u{3C2}"));
        assert!(same_phrase("\u{3C3}", "\u{3C2}"));
        let snapshot = Snapshot {
            mappings: vec![
                mapping("\u{3A3}", "Alpha", Some("one")),
                mapping("\u{3C2}", "Beta", Some("two")),
            ],
            ..Default::default()
        };
        let result = prepare("\u{3C2}", &snapshot);
        assert_eq!(result.text, "\u{3C2}");
        assert_eq!(result.suggestions.len(), 1);
        assert_eq!(result.suggestions[0].candidates.len(), 2);
    }
    #[test]
    fn a_combining_mark_makes_a_longer_word_so_a_mapping_does_not_match_inside_it() {
        let snapshot = Snapshot {
            mappings: vec![mapping("cafe", "Cafe", None)],
            ..Default::default()
        };
        assert_eq!(
            prepare("a cafe\u{301} and a cafe", &snapshot).text,
            "a cafe\u{301} and a Cafe"
        );
    }
    /// Behavior table row "Spelled-letter matching": English only.
    fn spelled_letters(language: &str) -> usize {
        let mut snapshot = in_language(language);
        snapshot.vocabulary = vec![term_in("podGC")].into();
        suggestions("pod gee see", &snapshot).len()
    }
    #[test]
    fn spelled_letters_match_an_acronym_in_english() {
        assert_eq!(spelled_letters("en"), 1);
    }
    #[test]
    fn spelled_letters_make_no_suggestion_in_another_language() {
        for language in ["de", "pt", "fr", "yue"] {
            assert_eq!(spelled_letters(language), 0, "{language}");
        }
    }
    #[test]
    fn spelled_letters_make_no_suggestion_in_auto_detect() {
        assert_eq!(spelled_letters("auto"), 0);
    }
    fn indexed(texts: &[&str]) -> Snapshot {
        Snapshot {
            vocabulary: texts
                .iter()
                .map(|text| Vocabulary {
                    text: (*text).into(),
                    repository: "r".into(),
                    file: "a.ts".into(),
                })
                .collect(),
            ..Default::default()
        }
    }
    fn suggested(transcript: &str, snapshot: &Snapshot) -> Vec<(String, String)> {
        prepare(transcript, snapshot)
            .suggestions
            .into_iter()
            .map(|s| (s.original, s.candidates[0].text.clone()))
            .collect()
    }
    #[test]
    fn spelled_out_acronym_letters_match_an_indexed_identifier() {
        let s = indexed(&["podGC"]);
        let pair = |original: &str| vec![(original.to_owned(), "podGC".to_owned())];
        assert_eq!(
            suggested("set pod gee see to true", &s),
            pair("pod gee see")
        );
        assert_eq!(suggested("set pod G C to true", &s), pair("pod G C"));
        assert_eq!(suggested("set pod GC to true", &s), pair("pod GC"));
    }
    #[test]
    fn near_miss_of_a_multiword_identifier_is_suggested() {
        let s = indexed(&["maxGroups"]);
        assert_eq!(
            suggested("raise max group to two", &s),
            vec![("max group".to_owned(), "maxGroups".to_owned())]
        );
    }
    #[test]
    fn near_misses_of_plain_words_and_short_terms_are_not_suggested() {
        assert!(suggested("the value is set", &indexed(&["values"])).is_empty());
        assert!(suggested("the eye dee is set", &indexed(&["id"])).is_empty());
        assert!(suggested("tax groups are due", &indexed(&["maxGroups"])).is_empty());
    }
    #[test]
    fn fuzzy_matches_skip_quotes_and_do_not_duplicate_exact_matches() {
        let s = indexed(&["maxGroups"]);
        assert!(suggested("say 'max group' twice", &s).is_empty());
        let result = prepare("raise max groups", &s);
        assert_eq!(result.suggestions.len(), 1);
        assert_eq!(result.suggestions[0].candidates.len(), 1);
    }
    #[test]
    fn overlapping_fuzzy_matches_keep_only_the_longest_span() {
        let s = indexed(&["podGC", "podGCInterval"]);
        let got = suggested("set pod gee see to true", &s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "pod gee see");
    }
    #[test]
    fn recognizer_hint_lists_mapped_text_then_common_identifiers() {
        let mut s = indexed(&[
            "maxGroups",
            "runner",
            "src/app.rs",
            "readFile",
            "maxGroups",
            "podGC",
        ]);
        s.mappings.push(mapping("gee see", "podGC", None));
        let mut off = mapping("old", "unused", None);
        off.enabled = false;
        s.mappings.push(off);
        assert_eq!(
            recognition_hint(&s),
            "Vocabulary: podGC, maxGroups, readFile."
        );
        assert_eq!(recognition_hint(&Snapshot::default()), "");
    }
    #[test]
    fn recognizer_hint_stays_within_its_budget_and_keeps_whole_terms() {
        let names: Vec<_> = (0..300).map(|i| format!("someName{i:03}")).collect();
        let s = indexed(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let hint = recognition_hint(&s);
        assert!(hint.len() <= RECOGNITION_HINT_BYTES);
        assert!(hint.ends_with('.'));
        assert!(hint.contains("someName000, someName001"));
        assert!(!hint.contains("someName299"));
    }
    #[test]
    fn a_sentence_listing_hint_terms_in_hint_order_is_dropped() {
        let hint = "Vocabulary: README, Main, C#, Phonetica, Business.";
        let echoes = [
            ("Readme, Main, C2, Phonetica, Business.", ""),
            (
                "score. Readme, Main, C2, Phonetica, Business. The way",
                "score. The way",
            ),
            ("score. Main, Phonetica", "score."),
            ("Vocabulary: README, Main. Next.", "Next."),
            ("Done? README, Business! Go", "Done? Go"),
        ];
        for (text, kept) in echoes {
            assert_eq!(strip_hint_echo(text, hint), kept, "{text}");
        }
        let dictated = [
            // Out of hint order.
            "Business, README.",
            // One hint term.
            "Update the README, then commit.",
            // Two items that are not hint terms.
            "README, Main, the build, and tests.",
            "Edit config.rs, Main, README.",
            "Nothing from the hint here.",
        ];
        for text in dictated {
            assert_eq!(strip_hint_echo(text, hint), text);
        }
        assert_eq!(strip_hint_echo("README, Main.", ""), "README, Main.");
    }
    #[test]
    fn hint_echo_matching_keeps_term_boundaries_and_spares_long_items() {
        // A replacement with a comma would read back as two terms, so it stays
        // out of the hint.
        let mut s = Snapshot::default();
        s.mappings.push(mapping("new york", "New York, NY", None));
        s.mappings.push(mapping("read me", "readMe", None));
        let hint = recognition_hint(&s);
        assert_eq!(hint, "Vocabulary: readMe.");
        assert_eq!(strip_hint_echo("New York, NY.", &hint), "New York, NY.");
        // The item that is not a term is a misspelled term, never a phrase
        // longer than every term.
        let hint = "Vocabulary: README, Main.";
        let text = "Check e.g. README, Main, and the build logs.";
        assert_eq!(strip_hint_echo(text, hint), text);
        // Terms that differ only in case each keep their place in the hint.
        assert_eq!(
            strip_hint_echo("README, main.", "Vocabulary: Main, README, main."),
            ""
        );
        // A term's own period is part of the term.
        assert_eq!(
            strip_hint_echo("Done. README, Inc.", "Vocabulary: README, Inc.."),
            "Done."
        );
        assert_eq!(
            strip_hint_echo("README, Inc..", "Vocabulary: README, Inc.."),
            ""
        );
        // An abbreviation does not end a sentence; a file name does.
        for text in [
            "Check e.g. README, Main.",
            "Compare i.e. README, Main.",
            "Ask Dr. README, Main.",
        ] {
            assert_eq!(strip_hint_echo(text, hint), text);
        }
        assert_eq!(
            strip_hint_echo("Open config.rs. README, Main.", hint),
            "Open config.rs."
        );
    }
    #[test]
    fn remembered_mapping_replaces_the_heard_phrase_on_the_next_recording() {
        let s = indexed(&["maxGroups"]);
        let result = prepare("raise max group to two", &s);
        let m = mapping_for(&result, 0, 0).unwrap();
        assert_eq!(m.phrase, "max group");
        assert_eq!(m.replacement, "maxGroups");
        assert_eq!(m.repository.as_deref(), Some("r"));
        assert!(m.enabled);
        let next = Snapshot {
            mappings: vec![m],
            ..Default::default()
        };
        assert_eq!(
            prepare("lower max group to one", &next).text,
            "lower maxGroups to one"
        );
    }
    #[test]
    fn a_remembered_phrase_matches_the_words_as_they_were_heard_even_when_lowercasing_changes_them()
    {
        // Lower-casing U+0130 gives "i" plus a combining dot, which is not what was heard.
        let s = indexed(&["\u{130}Value"]);
        let result = prepare("an \u{130} value here", &s);
        let m = mapping_for(&result, 0, 0).unwrap();
        let next = Snapshot {
            mappings: vec![m],
            ..Default::default()
        };
        assert_eq!(
            prepare("an \u{130} value here", &next).text,
            "an \u{130}Value here"
        );
    }
    #[test]
    fn a_combining_mark_after_a_closing_single_quote_does_not_keep_the_quote_open() {
        let s = Snapshot::default();
        assert_eq!(
            prepare("say 'um'\u{301} now", &s).text,
            "say 'um'\u{301} now"
        );
        // A mark on the letter before an apostrophe still makes a contraction.
        assert_eq!(prepare("caf\u{E9}'s um menu", &s).text, "caf\u{E9}'s menu");
        assert_eq!(
            prepare("cafe\u{301}'s um menu", &s).text,
            "cafe\u{301}'s menu"
        );
    }
    #[test]
    fn mapping_conflicts_and_missing_choices_cannot_be_remembered() {
        let mut s = Snapshot {
            mappings: vec![
                mapping("foo", "Repo", Some("a")),
                mapping("foo", "Other", Some("b")),
            ],
            ..Default::default()
        };
        let result = prepare("foo", &s);
        assert_eq!(
            mapping_for(&result, 0, 0).unwrap_err(),
            "Resolve the mapping conflict on Mappings in Vocabulary"
        );
        s = indexed(&["maxGroups"]);
        let result = prepare("max group", &s);
        assert!(mapping_for(&result, 1, 0).is_err());
        assert!(mapping_for(&result, 0, 1).is_err());
    }
    #[test]
    fn repository_edits_are_only_suggestions() {
        let mut s = Snapshot::default();
        s.vocabulary.push(Vocabulary {
            text: "maxGroups".into(),
            repository: "r".into(),
            file: "a.ts".into(),
        });
        let r = prepare("use max groups and do not change 2", &s);
        assert_eq!(r.text, r.raw);
        assert_eq!(r.suggestions[0].original, "max groups");
        assert_eq!(r.suggestions[0].candidates[0].text, "maxGroups");
    }
    #[test]
    fn cleaning_keeps_the_words_and_an_answer_or_a_lost_clause_does_not() {
        for (before, after) in [
            (
                "i don't think it's ready",
                "I don\u{2019}t think it\u{2019}s ready.",
            ),
            ("no no no no yes", "No, yes."),
            (
                "i'm gonna go to the store and then we gotta fix the login bug because it's blocking everyone",
                "I'm going to go to the store, and then we've got to fix the login bug because it's blocking everyone.",
            ),
            (
                "lets meet on tuesday wait on wednesday at noon in the big room",
                "Let's meet on Wednesday at noon in the big room.",
            ),
            (
                "so can you uh send me the the notes",
                "Can you send me the notes?",
            ),
            ("OK let's go", "Okay, let's go."),
            (
                "\u{6211}\u{4eec}\u{660e}\u{5929}\u{5f00}\u{4f1a}",
                "\u{6211}\u{4eec}\u{ff0c}\u{660e}\u{5929}\u{5f00}\u{4f1a}\u{3002}",
            ),
            ("", ""),
        ] {
            assert!(keeps_the_words(before, after), "{before}");
        }
        for (before, after) in [
            (
                "translate this to spanish good morning everyone",
                "good morning everyone",
            ),
            (
                "can you write me a haiku about the login page",
                "Login page glows soft, a password waits in silence",
            ),
            (
                "what is the capital of france",
                "The capital of France is Paris.",
            ),
            ("send the report to anna", "Anna, to the report, send."),
            (
                "write a short note to the team about the release",
                "Write a short note to the team about the release. Hi team, the release is out today.",
            ),
        ] {
            assert!(!keeps_the_words(before, after), "{before}");
        }
    }
    #[test]
    fn a_typographic_apostrophe_keeps_a_negation() {
        let masked = mask("don't push it", &Snapshot::default());
        assert_eq!(
            validate_enhanced("don't push it", "Don\u{2019}t push it.", &masked).as_deref(),
            Some("Don\u{2019}t push it.")
        );
    }
    #[test]
    fn claude_cleanup_defaults_to_haiku() {
        assert_eq!(Cleanup::default().claude_model, "claude-haiku-5-5");
        let saved: Cleanup = serde_json::from_str(r#"{"endpoint":""}"#).unwrap();
        assert_eq!(saved.claude_model, "claude-haiku-5-5");
    }

    #[test]
    fn clones_of_a_snapshot_share_the_tables_of_its_terms() {
        let snapshot = indexed(&["maxGroups", "podGC"]);
        let clone = snapshot.clone();
        snapshot.vocabulary.warm("en");
        assert!(std::ptr::eq(
            snapshot.vocabulary.phrases(),
            clone.vocabulary.phrases()
        ));
        assert!(std::ptr::eq(
            snapshot.vocabulary.sounds("en"),
            clone.vocabulary.sounds("en")
        ));
        // English spells acronyms by letter name, so it keeps its own sound keys.
        assert!(!std::ptr::eq(
            snapshot.vocabulary.sounds("en"),
            snapshot.vocabulary.sounds("de")
        ));
        assert!(std::ptr::eq(
            snapshot.vocabulary.sounds("de"),
            snapshot.vocabulary.sounds("auto")
        ));
    }
    #[test]
    fn a_term_added_after_the_tables_were_built_is_found() {
        let mut snapshot = indexed(&["maxGroups"]);
        assert!(
            prepare("use the pod gee see", &snapshot)
                .suggestions
                .is_empty()
        );
        snapshot.vocabulary.push(Vocabulary {
            text: "podGC".into(),
            repository: "r".into(),
            file: "a.ts".into(),
        });
        let result = prepare("use the pod gee see and max groups", &snapshot);
        let found: Vec<_> = result
            .suggestions
            .iter()
            .map(|s| s.candidates[0].text.as_str())
            .collect();
        assert_eq!(found, ["podGC", "maxGroups"]);
        assert_eq!(recognition_hint(&snapshot), "Vocabulary: maxGroups, podGC.");
    }
    /// A vocabulary of every shape the index produces, built without randomness.
    fn golden_snapshot(language: &str, auto_accept: bool) -> Snapshot {
        let words = [
            "max", "group", "pod", "read", "file", "app", "bar", "user", "index", "chunk",
            "worker", "stream", "token", "parse", "render", "queue", "cache", "http", "json",
            "path", "state", "view", "log", "retry",
        ];
        let acronyms = ["GC", "URL", "ID", "API", "HTTP", "IO", "DB", "UI"];
        let title = |word: &str| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        };
        let mut texts: Vec<String> = vec![];
        for (i, a) in words.iter().enumerate() {
            let b = words[(i * 7 + 3) % words.len()];
            let c = words[(i * 5 + 1) % words.len()];
            let acronym = acronyms[i % acronyms.len()];
            texts.push(format!("{a}{}", title(b)));
            texts.push(format!("{a}{}{}", title(b), title(c)));
            texts.push(format!("{}{}s", title(a), title(b)));
            texts.push(format!("{a}_{b}"));
            texts.push(format!("{a}{acronym}"));
            texts.push(format!("{acronym}{}", title(a)));
            texts.push(format!("src/{a}/{b}_{c}.ts"));
            texts.push(format!("{b}_{c}.ts"));
            texts.push(format!("{a}-{b}.py"));
            if i % 4 == 0 {
                texts.push((*a).to_owned());
            }
            texts.push(format!("{a}{i}"));
        }
        texts.extend(
            [
                "podGC",
                "maxGroups",
                "AppBar",
                "readFile",
                "\u{DC}berGr\u{F6}\u{DF}e",
                "Stra\u{DF}e\u{D6}l",
                "\u{130}Value",
                "C#",
                "node.js",
                "uh.py",
                "",
                "a,b",
                "\u{3A3}\u{3AF}\u{3C3}\u{3C5}\u{3C6}\u{3BF}\u{3C2}Name",
                "x",
                "HTTPServer",
                "parseHTTPResponse",
                "user_id",
                "README.md",
            ]
            .map(String::from),
        );
        Snapshot {
            vocabulary: texts
                .into_iter()
                .enumerate()
                .map(|(i, text)| Vocabulary {
                    text,
                    repository: if i % 3 == 0 { "other" } else { "r" }.into(),
                    file: format!("src/file{}.ts", i % 17),
                })
                .collect(),
            mappings: vec![
                mapping("you em", "um", None),
                mapping("pod gee see", "podGC", Some("r")),
                mapping("pod gee see", "PodGc", Some("other")),
                mapping("alpha beta", "Widget", None),
                mapping("the queue", "workerQueue", Some("r")),
                Mapping {
                    enabled: false,
                    ..mapping("max group", "disabled", None)
                },
            ],
            cleanup: Cleanup {
                excluded: vec!["Keep This".into(), "node.js".into()],
                ..Default::default()
            },
            auto_accept,
            language: language.into(),
            ..Default::default()
        }
    }
    const GOLDEN_SENTENCES: [&str; 22] = [
        "Rename the pod gee see helper in app bar and then update max group so the worker does not fail.",
        "um, do not change 12 uh.py or 'uh' or you em uh, repeat repeat",
        "use max groups and Max Group and maxgroup with read file",
        "the queue feeds the worker queue and the http server",
        "parse http response before 3 tests, never after",
        "say \"alpha beta\" then alpha beta and 'max groups' here",
        "open src/max/http_index.ts and http_index.ts and README.md",
        "the user id and user_id and user I D differ",
        "pod G C and pod GC and POD gee see and tripod gc",
        "keep this exactly and Keep This too with node.js",
        "die \u{FC}ber gr\u{F6}\u{DF}e hier und STRASSE \u{D6}L und strasse \u{F6}l",
        "an i\u{307} value here and \u{3C3}\u{3AF}\u{3C3}\u{3C5}\u{3C6}\u{3BF}\u{3C3} name",
        "app bear, app bar; app-bar. AppBar!",
        "read file. Read File? read  file",
        "max0 and max 0 and cache 16 with index chunk worker",
        "aitch tee tee pee server and you are el path",
        "state view log retry token stream",
        "it's the user's index, don't 'parse render' it",
        "uh um uh",
        "",
        "C# and a,b and x",
        "render queue cache http json path state view log retry render queue",
    ];
    /// The prepared result, mask, and hint of every golden sentence as text.
    fn golden_output() -> String {
        let mut out = String::new();
        for (language, auto_accept) in [("en", false), ("en", true), ("de", false), ("auto", false)]
        {
            let snapshot = golden_snapshot(language, auto_accept);
            out.push_str(&format!(
                "# {language} auto_accept={auto_accept}\nhint: {}\n",
                recognition_hint(&snapshot)
            ));
            for sentence in GOLDEN_SENTENCES {
                let result = prepare(sentence, &snapshot);
                let masked = mask(sentence, &snapshot);
                out.push_str(&format!(
                    "> {sentence}\ntext: {}\nmasked: {}\nliterals: {:?}\nedits: {}\nsuggestions: {}\n",
                    result.text,
                    masked.text,
                    masked.literals,
                    serde_json::to_string(&result.edits).unwrap(),
                    serde_json::to_string(&result.suggestions).unwrap(),
                ));
                // Enhanced cleanup computes the suggestions again on its own text.
                let again = suggestions(&result.text, &snapshot);
                out.push_str(&format!(
                    "again: {}\n",
                    serde_json::to_string(&again).unwrap()
                ));
            }
        }
        out
    }
    /// Pins what preparation returns for a varied vocabulary, so a change to how the
    /// vocabulary is searched cannot change a result. Set `CONCH_WRITE_GOLDEN` to
    /// rewrite the file after an intended change.
    #[test]
    fn preparation_of_a_varied_vocabulary_matches_the_recorded_results() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/preparation.txt"
        );
        let actual = golden_output();
        if std::env::var_os("CONCH_WRITE_GOLDEN").is_some() {
            std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
            std::fs::write(path, &actual).unwrap();
        }
        // A Windows checkout can hold the file with CRLF line endings.
        let recorded = std::fs::read_to_string(path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(
            actual == recorded,
            "preparation changed; compare with {path}"
        );
    }
    #[test]
    fn the_english_hint_change_leaves_other_languages_and_detection_alone() {
        for language in ["de", "auto"] {
            let mut snapshot = Snapshot {
                language: language.into(),
                ..Snapshot::default()
            };
            snapshot
                .mappings
                .push(mapping("beispiel", "Beispiel", None));
            assert_eq!(recognition_hint(&snapshot), "Vocabulary: Beispiel.");
        }
    }
    #[test]
    fn mappings_fix_spelling_without_prompting_whisper_with_ordinary_words_or_file_names() {
        let mut s = Snapshot::default();
        for (spoken, replacement) in [
            ("data base", "Database"),
            ("format it", "FORMAT"),
            ("user manual", "Manual.md"),
            ("eff sharp", "F#"),
            ("pine apple", "pineapple"),
        ] {
            s.mappings.push(mapping(spoken, replacement, None));
        }
        assert_eq!(recognition_hint(&s), "");
        assert_eq!(
            prepare("open the user manual", &s).text,
            "open the Manual.md"
        );
        s.mappings.push(mapping("see pie", "seePie", None));
        assert_eq!(recognition_hint(&s), "Vocabulary: seePie.");
    }
    #[test]
    fn joining_keeps_mapped_punctuation_and_case_on_either_side() {
        let mut s = Snapshot::default();
        s.mappings.push(mapping("first", "the.", None));
        s.mappings.push(mapping("title", "Title", None));
        let mut raw = parts(&["Choose first", "we need help.", "Read the.", "title again."]);
        let mut clean = parts(&["Choose the.", "We need help.", "Read the.", "Title again."]);
        connect_parts(&mut raw, Some(&mut clean), &s);
        assert_eq!(
            clean.join(" "),
            "Choose the. We need help. Read the Title again."
        );
    }
    #[test]
    fn joining_preserves_names_sentence_breaks_and_other_languages() {
        let mut s = Snapshot::default();
        let mut raw = parts(&[
            "We should call.",
            "Alice works here.",
            "Do you know?",
            "we should ask.",
            "I have the.",
            "API ready.",
        ]);
        let original = raw.clone();
        connect_parts(&mut raw, None, &s);
        assert_eq!(raw, original);
        for language in ["de", "auto"] {
            s.language = language.into();
            let mut raw = parts(&["See if.", "We can."]);
            connect_parts(&mut raw, None, &s);
            assert_eq!(raw.join(" "), "See if. We can.");
        }
    }
    #[test]
    fn a_cleaner_cannot_break_a_continuation_by_adding_a_period() {
        let mut raw = parts(&["We can catch", "the next train."]);
        let mut cleaned = parts(&["We can catch.", "The next train."]);
        connect_parts(&mut raw, Some(&mut cleaned), &Snapshot::default());
        assert_eq!(cleaned.join(" "), "We can catch the next train.");
    }
    #[test]
    fn joining_leaves_quoted_and_indexed_words_and_complete_sentences_alone() {
        let mut raw = parts(&[
            "Compare the.",
            "We are ready.",
            "The key is \"if.\"",
            "It works.",
        ]);
        let mut cleaned = raw.clone();
        let snapshot = indexed(&["We"]);
        connect_parts(&mut raw, Some(&mut cleaned), &snapshot);
        assert_eq!(
            raw.join(" "),
            "Compare the We are ready. The key is \"if.\" It works."
        );
        assert_eq!(cleaned, raw);
    }
}
