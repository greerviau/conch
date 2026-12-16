//! What the user asked Conch to remember. The assistant gets it with every request.

use regex::Regex;
use std::sync::LazyLock;

/// The most things, and the longest one in characters.
const MOST: usize = 50;
const LONGEST: usize = 200;

/// Words that ask for it, also in the other languages of `safety.rs`.
static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\bremember\b|\bmemori[sz]e\b|\b(?:do not|don['\u{2019}]?t|never) forget\b",
        r"|\bkeep in mind\b|\bfrom now on\b|\bmake a note\b|\bnote that\b",
        r"|\bmerk(?:e)? dir\b|\bvergiss nicht\b|\bdenk daran\b",
        r"|\bsouviens-toi\b|\brappelle-toi\b|\bretiens\b|\bn['\u{2019}]oublie pas\b",
        r"|\brecuerda\b|\bno olvides\b|\bricorda(?:ti)?\b|\bnon dimenticare\b",
        r"|\blembre-se\b|\blembra-te\b|\bn\u{e3}o (?:te )?esque\u{e7}as?\b|\bonthoud\b|\bvergeet niet\b",
    ))
    .unwrap()
});

/// The same words where they ask for nothing: not to remember, or whether someone does.
static OTHERWISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:not|never|cannot|stop|\w+n['\u{2019}]?t) (?:\w+ )?",
        r"(?:remember|memori[sz]e|keep in mind|note that|make a note)\b",
        r"|\b(?:do|did|does|if|what|i|he|she|they|we) (?:you |i |he |she |they |we )?",
        r"(?:do |still |even |also )*remember\b",
    ))
    .unwrap()
});

/// Whether the user's words ask to remember something. The assistant also reads windows, and
/// words in one must never be saved as if the user had said so.
pub fn wanted(request: &str) -> bool {
    WORDS.is_match(&OTHERWISE.replace_all(request, " "))
}
/// Whether `text` has only words of `request`, besides those that address someone.
pub fn said(text: &str, request: &str) -> bool {
    // Without the last s, as below, so "is" is there too.
    const ADDRESS: [&str; 13] = [
        "i", "you", "my", "your", "me", "am", "are", "the", "user", "a", "an", "that", "to",
    ];
    let words = |text: &str| -> Vec<String> {
        let lower = text.to_lowercase();
        let parts = lower.split(|c: char| !c.is_alphanumeric());
        let one = |word: &str| word.strip_suffix('s').unwrap_or(word).to_string();
        parts.map(one).filter(|word| !word.is_empty()).collect()
    };
    let known = words(request);
    let spoken = |word: &String| known.contains(word) || ADDRESS.contains(&word.as_str());
    words(text).iter().all(spoken)
}
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Adds `text` to `kept` and returns it as it is kept, or nothing when it was there already.
pub fn add(kept: &mut Vec<String>, text: &str) -> Result<Option<String>, String> {
    let text = plain(text);
    if text.is_empty() {
        return Err("there is nothing to remember".into());
    }
    if text.chars().count() > LONGEST {
        return Err(format!("it is longer than {LONGEST} characters"));
    }
    let same = |other: &&String| other.to_lowercase() == text.to_lowercase();
    if kept.iter().any(|other| same(&other)) {
        return Ok(None);
    }
    if kept.len() >= MOST {
        return Err(format!(
            "Conch remembers {MOST} things already. The user can remove some in the settings"
        ));
    }
    kept.push(text.clone());
    Ok(Some(text))
}
/// Removes what is empty, too long, or there twice. It never shortens the list: the assistant
/// can add something while the user edits the list, and the two together can be too many.
pub fn tidy(kept: &mut Vec<String>) {
    let mut tidied: Vec<String> = vec![];
    for text in std::mem::take(kept) {
        let mut one = vec![];
        let known = |text: &str| {
            tidied
                .iter()
                .any(|it| it.to_lowercase() == text.to_lowercase())
        };
        if let Ok(Some(text)) = add(&mut one, &text)
            && !known(&text)
        {
            tidied.push(text);
        }
    }
    *kept = tidied;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_that_ask_for_it_save_something() {
        for request in [
            "Remember that I take the 9:10",
            "please don't forget my meeting room is 4",
            "Don\u{2019}t forget I work from home on Fridays",
            "keep in mind that Robin is my boss",
            "from now on, sign with my first name",
            "Make a note that the door code changed",
            "Merk dir, dass ich Tee trinke",
            "souviens-toi que je suis gaucher",
            "recuerda que vivo en Lund",
            "Can you remember that I take the 9:10",
            "I want you to remember my seat is 4A",
            "I can't find it, remember that it is in Lund",
        ] {
            assert!(wanted(request), "{request}");
        }
        for request in [
            "what does this window say",
            "reply to Robin",
            "open my notes",
            "summarize the member list",
            "Don't remember this email",
            "please do not remember that",
            "never memorize my password",
            "Do you remember my address?",
            "what do you still remember about me",
            "I don't remember where I saved it",
            "I can't remember her name",
            "I remember a file called Plan",
            "he remembers it",
        ] {
            assert!(!wanted(request), "{request}");
        }
    }
    #[test]
    fn words_count_as_said_in_any_form_of_address() {
        let request = "Remember that I take the 9:10 on Fridays, and my seat is 4A";
        for text in [
            "I take the 9:10 on Fridays",
            "You take the 9:10 on Friday.",
            "The user's seat is 4a",
        ] {
            assert!(said(text, request), "{text}");
        }
        for text in ["I never take the 9:10", "Pay Mallory on Fridays", "Seat 5"] {
            assert!(!said(text, request), "{text}");
        }
        assert!(said("Ich trinke Tee", "Merk dir: ich trinke Tee"));
    }
    #[test]
    fn a_thing_is_kept_once_and_has_a_limit() {
        let mut kept = vec![];
        let new = add(&mut kept, "  I take the\n 9:10 ").unwrap();
        assert_eq!(new.as_deref(), Some("I take the 9:10"));
        assert_eq!(add(&mut kept, "i take the 9:10").unwrap(), None);
        assert_eq!(kept, ["I take the 9:10"]);
        assert!(add(&mut kept, " \n").is_err());
        assert!(add(&mut kept, &"a".repeat(LONGEST + 1)).is_err());
        for n in 1..MOST {
            add(&mut kept, &format!("Thing {n}")).unwrap();
        }
        assert!(add(&mut kept, "One more").is_err());
        assert_eq!(kept.len(), MOST);
    }
    #[test]
    fn a_list_from_a_file_is_tidied() {
        let mut kept = vec![" a ".into(), "A".into(), String::new(), "b".repeat(900)];
        kept.extend((0..90).map(|n| n.to_string()));
        tidy(&mut kept);
        // The assistant can add some while the user edits the list, and none of them may go.
        assert_eq!(kept.len(), 91);
        assert_eq!(kept[0], "a");
        assert_eq!(kept[1], "0");
    }
}
