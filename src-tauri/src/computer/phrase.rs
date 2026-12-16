//! Finds a wake word at the start of what was said, and the few words that control listening.
//! The recognizer writes a name it does not know as another word, so the wake word is compared
//! by sound.

use serde::{Deserialize, Serialize};

/// The words of `text` before this one can hold the start of a wake word, for "Um, hey Jarvis".
const STARTS: usize = 3;
/// How far what was heard can be from a wake word for a second look, in the unit of
/// `Sensitivity::tolerance`.
const NEAR: f32 = 0.7;

/// How far what was heard can be from a wake word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Low,
    #[default]
    Balanced,
    High,
}
impl Sensitivity {
    /// The most that may differ, as a part of the longest word in the phrase.
    fn tolerance(self) -> f32 {
        match self {
            Self::Low => 0.13,
            Self::Balanced => 0.24,
            Self::High => 0.38,
        }
    }
    /// The least score of a wake word model.
    pub fn score(self) -> f32 {
        match self {
            Self::Low => 0.7,
            Self::Balanced => 0.5,
            Self::High => 0.3,
        }
    }
}

/// What a letter sounds like, so letters that a recognizer mixes up become one.
fn sound(letter: char) -> char {
    match letter {
        'c' | 'k' | 'q' | 'g' => 'k',
        'z' => 's',
        'd' => 't',
        'b' => 'p',
        'v' => 'f',
        'y' => 'i',
        other => other,
    }
}
fn vowel(sound: char) -> bool {
    matches!(sound, 'a' | 'e' | 'i' | 'o' | 'u')
}
/// The sounds of one word. Other scripts than Latin keep their characters.
fn sounds(word: &str) -> Vec<char> {
    let word: String = crate::fold::fold(word)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    if word == "ok" {
        return sounds("okay");
    }
    let word = word.replace("ch", "j").replace("ck", "k");
    // A final e after a consonant is silent: "conge".
    let silent = word.len() > 3 && word.ends_with('e') && !word.ends_with("ee");
    let word = if silent {
        &word[..word.len() - 1]
    } else {
        &word
    };
    let mut sounds: Vec<char> = word.chars().map(sound).collect();
    sounds.dedup();
    sounds
}
/// The cost of hearing `a` as `b`.
fn change(a: char, b: char) -> f32 {
    let near = |x, y| (a, b) == (x, y) || (b, a) == (x, y);
    if a == b {
        0.0
    } else if vowel(a) && vowel(b) || near('j', 'k') || near('m', 'n') {
        0.5
    } else {
        1.0
    }
}
fn gap(sound: char) -> f32 {
    if vowel(sound) { 0.5 } else { 1.0 }
}
/// How different two sequences of sounds are.
fn distance(a: &[char], b: &[char]) -> f32 {
    let mut row: Vec<f32> = std::iter::once(0.0)
        .chain(b.iter().scan(0.0, |sum, sound| {
            *sum += gap(*sound);
            Some(*sum)
        }))
        .collect();
    for x in a {
        let mut corner = row[0];
        row[0] += gap(*x);
        for (j, y) in b.iter().enumerate() {
            let changed = corner + change(*x, *y);
            corner = row[j + 1];
            row[j + 1] = changed.min(row[j] + gap(*y)).min(corner + gap(*x));
        }
    }
    row[b.len()]
}

/// A wake word in the form it is compared in.
#[derive(Clone, Debug, PartialEq)]
pub struct Phrase {
    sounds: Vec<char>,
    /// The length of its longest word, which tells it apart from other phrases.
    longest: usize,
}
impl Phrase {
    pub fn new(text: &str) -> Option<Self> {
        let words: Vec<_> = text.split_whitespace().map(sounds).collect();
        let longest = words.iter().map(Vec::len).max()?;
        let sounds: Vec<char> = words.concat();
        (!sounds.is_empty()).then_some(Self { sounds, longest })
    }
    /// What follows the phrase in `text`, when `text` starts with something that differs from
    /// it by at most `tolerance`.
    fn after<'a>(&self, text: &'a str, tolerance: f32) -> Option<(f32, &'a str)> {
        let most = self.longest as f32 * tolerance;
        let words = words(text);
        let mut best: Option<(f32, usize)> = None;
        for start in 0..words.len().min(STARTS) {
            let mut heard = vec![];
            for (end, word) in &words[start..] {
                heard.extend(sounds(word));
                let found = distance(&self.sounds, &heard);
                if found <= most && best.is_none_or(|(least, _)| found < least) {
                    best = Some((found, *end));
                }
                if heard.len() > self.sounds.len() + 4 {
                    break;
                }
            }
        }
        best.map(|(found, end)| {
            let rest = text[end..].trim_start_matches(|c: char| !c.is_alphanumeric());
            (found, rest)
        })
    }
}
/// The words of `text`, each with the offset of its end. Chinese and Japanese have no spaces, so
/// each of their characters is a word.
fn words(text: &str) -> Vec<(usize, &str)> {
    let alone = |c: char| ('\u{2E80}'..'\u{A000}').contains(&c) && c.is_alphanumeric();
    let mut words = vec![];
    let mut start = None;
    for (at, c) in text.char_indices() {
        let inside = (c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}')) && !alone(c);
        if !inside && let Some(from) = start.take() {
            words.push((at, &text[from..at]));
        }
        if inside {
            start.get_or_insert(at);
        } else if alone(c) {
            let end = at + c.len_utf8();
            words.push((end, &text[at..end]));
        }
    }
    if let Some(from) = start {
        words.push((text.len(), &text[from..]));
    }
    words
}

/// What follows the wake word in `text`, or nothing when `text` does not start with one.
pub fn woken<'a>(text: &'a str, phrases: &[Phrase], sensitivity: Sensitivity) -> Option<&'a str> {
    let found = phrases
        .iter()
        .filter_map(|p| p.after(text, sensitivity.tolerance()));
    // Of two that fit equally, the longer one was said.
    found
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.len().cmp(&b.1.len())))
        .map(|(_, rest)| rest)
}

/// Whether the start of `text` sounds so much like a wake word that a second look is worth it.
pub fn near(text: &str, phrases: &[Phrase]) -> bool {
    phrases.iter().any(|p| p.after(text, NEAR).is_some())
}

/// Words that mean something to Conch itself. Each counts only when it is all that was said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Word {
    Stop,
    Mute,
    Unmute,
    /// Turns the microphone off.
    Off,
    /// Closes the widget, which turns the microphone off.
    Close,
    /// The user has nothing to add.
    Enough,
    Yes,
    No,
}
pub fn word(text: &str) -> Option<Word> {
    let said: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase().replace('\u{2019}', "'"))
        .filter(|word| word != "please")
        .collect();
    // "Stop. Stop." is one word said twice.
    let said = match &said[..] {
        [first, rest @ ..] if rest.iter().all(|word| word == first) => first.clone(),
        _ => said.join(" "),
    };
    Some(match said.as_str() {
        "stop" | "stop it" | "stop that" | "stop now" | "cancel" | "cancel that" | "abort" => {
            Word::Stop
        }
        "mute"
        | "mute yourself"
        | "mute the microphone"
        | "mute the mic" => Word::Mute,
        "stop listening" | "go to sleep" | "turn off the microphone" | "turn off the mic"
        | "close the microphone" | "close the mic" => Word::Off,
        "unmute" | "unmute yourself" | "unmute the microphone" | "unmute the mic"
        | "un mute" | "start listening" | "wake up" => Word::Unmute,
        "close" | "close yourself" | "close conch" | "close the widget" | "hide"
        | "hide yourself" | "hide the widget" | "go away" | "dismiss" | "goodbye" | "good bye" => {
            Word::Close
        }
        "thanks" | "thank you" | "ok" | "okay" | "never mind" | "nevermind" | "nothing"
        // Recognizers write this for a noise.
        | "you"
        | "that's all" | "that's it" => Word::Enough,
        "yes" | "yeah" | "yep" | "yes do it" | "do it" | "allow" | "allow once" | "approve"
        | "go ahead" | "send it" | "confirm" => Word::Yes,
        "no" | "nope" | "don't" | "do not" | "don't allow" | "do not allow" | "don't do it"
        | "don't send it" => Word::No,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard<'a>(phrase: &str, text: &'a str, sensitivity: Sensitivity) -> Option<&'a str> {
        woken(text, &[Phrase::new(phrase).unwrap()], sensitivity)
    }
    /// The texts here are what Whisper base.en wrote for recordings of several voices.
    #[test]
    fn a_wake_word_is_found_however_the_recognizer_spells_it() {
        for (phrase, text, rest) in [
            ("Hey Conch", "HeyConge, open.", "open."),
            (
                "Hey Conch",
                "Hey Conj, open my mail and find the menu.",
                "open my mail and find the menu.",
            ),
            (
                "Hey Conch",
                "Hey Kong, what time is it in Boston?",
                "what time is it in Boston?",
            ),
            ("hey conch", "Hey, conge, open my mail.", "open my mail."),
            ("OK Conch", "Okay, conge.", ""),
            ("Okay computer", "OK Computer", ""),
            (
                "Okay computer",
                "Okay, computer, what is on my tablet?",
                "what is on my tablet?",
            ),
            (
                "Hello Friday",
                "Hello Friday. Read me the last message.",
                "Read me the last message.",
            ),
            ("Hey Jarvis", "Um, hey Jarvis. Open Mail.", "Open Mail."),
            ("Hey Jarvis", "Hey Jarvis!", ""),
            ("Ok Müller", "OK Muller, hilf mir", "hilf mir"),
            ("你好小明", "你好小明，打开邮件", "打开邮件"),
        ] {
            let found = heard(phrase, text, Sensitivity::Balanced);
            assert_eq!(found, Some(rest), "{phrase}: {text}");
        }
    }
    #[test]
    fn other_words_are_no_wake_word() {
        let others = [
            "Hey, catch the ball, he can conquer the mountain.",
            "Hey Jard, did you see the conference?",
            "The harvest is early, they could compute her taxes.",
            "Hello, fried eggs please.",
            "On Friday we said hello to the whole team.",
            "I was conscious of the cost.",
            "Hey, come here, the service was okay.",
            "Commuter said, the orchestra played a concert.",
            "A computer is okay for this.",
            "Hey, John, watch this.",
            "Hey, come on, hey, can't you see?",
            "What time is it in Boston?",
            "The city council met on Tuesday to discuss the new bridge.",
            "",
        ];
        let phrases = ["Hey Conch", "Hey Jarvis", "Okay computer", "Hello Friday"];
        for phrase in phrases {
            for text in others {
                assert_eq!(
                    heard(phrase, text, Sensitivity::Balanced),
                    None,
                    "{phrase}: {text}"
                );
            }
        }
    }
    #[test]
    fn a_wake_word_counts_only_at_the_start() {
        let told = "I told my brother about hey Jarvis yesterday.";
        assert_eq!(heard("Hey Jarvis", told, Sensitivity::High), None);
    }
    #[test]
    fn sensitivity_decides_about_a_word_that_sounds_close() {
        let near = "Hey Kong, open Mail.";
        assert_eq!(
            heard("Hey Conch", near, Sensitivity::High),
            Some("open Mail.")
        );
        assert!(heard("Hey Conch", near, Sensitivity::Balanced).is_some());
        let far = "Haconge, open the door.";
        assert!(heard("Hey Conch", far, Sensitivity::High).is_some());
        assert_eq!(heard("Hey Conch", far, Sensitivity::Balanced), None);
        assert_eq!(heard("Hey Jarvis", "Hey service", Sensitivity::Low), None);
    }
    #[test]
    fn the_closest_of_several_wake_words_counts() {
        let phrases = ["Hey Jarvis", "Hey Jarvis home"].map(|text| Phrase::new(text).unwrap());
        let rest = woken("Hey Jarvis home, lights off", &phrases, Sensitivity::High);
        assert_eq!(rest, Some("lights off"));
        assert_eq!(woken("Hey Jarvis", &[], Sensitivity::High), None);
        assert_eq!(Phrase::new(" ... "), None);
    }
    #[test]
    fn a_word_for_conch_is_all_that_was_said() {
        for (text, meaning) in [
            ("Stop.", Some(Word::Stop)),
            ("Stop, stop!", Some(Word::Stop)),
            ("Please stop.", Some(Word::Stop)),
            ("Stop the music", None),
            ("Mute yourself.", Some(Word::Mute)),
            ("Stop listening.", Some(Word::Off)),
            ("Mute Maya in Slack", None),
            ("Unmute.", Some(Word::Unmute)),
            ("Un-mute yourself", None),
            ("Un-mute.", Some(Word::Unmute)),
            ("Close yourself.", Some(Word::Close)),
            ("Close the window", None),
            ("You", Some(Word::Enough)),
            ("That\u{2019}s all.", Some(Word::Enough)),
            ("Yes.", Some(Word::Yes)),
            ("Don't send it", Some(Word::No)),
            ("No, reply to Noah", None),
            ("", None),
        ] {
            assert_eq!(word(text), meaning, "{text}");
        }
    }
}
