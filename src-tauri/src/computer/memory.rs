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
        r"(?i)\b(?:not|never|cannot|stop|\w+n['\u{2019}]t|(?:do|ca|wo|did|does|would)nt) (?:\w+ ){0,4}",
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
/// Words that turn what is said around or limit it, in the same languages.
static LIMITS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:not|no|never|t|cannot|hardly|only|unless|except|if|when|until|without|maybe|",
        r"nicht|kein\w*|nie|nur|wenn|au\u{df}er|ohne|pas|jamais|sauf|si|sans|seulement|",
        r"nunca|solo|s\u{f3}lo|salvo|sin|n\u{e3}o|s\u{f3}|se|sem|non|mai|senza|",
        r"niet|geen|nooit|alleen|als|zonder|",
        r"under|over|above|below|than|least|most|before|after|during)\b",
    ))
    .unwrap()
});
/// Whether the user said `text` in `request`: the same words in the same order, besides those
/// that address someone, and nothing left out that gives them another meaning.
pub fn said(text: &str, request: &str) -> bool {
    // Without the last s, as below, so "is" is there too.
    const ADDRESS: [&str; 13] = [
        "i", "you", "my", "your", "me", "am", "are", "the", "user", "a", "an", "that", "to",
    ];
    const FILLERS: [&str; 9] = [
        "a", "an", "the", "that", "to", "and", "please", "dass", "que",
    ];
    let request = WORDS.replace_all(request, " ");
    // What "only" and "not" are about depends on the words around them, so all of those count.
    let limited = LIMITS.is_match(&request);
    // Each word as it is and as it counts.
    let words = |text: &str| -> Vec<(String, String)> {
        let lower = text.to_lowercase();
        let parts = lower.split(|c: char| !c.is_alphanumeric());
        let both = |word: &str| {
            let counts = match word {
                "you" if limited => "i",
                "your" if limited => "my",
                "am" | "are" | "is" if limited => "be",
                _ => word.strip_suffix('s').unwrap_or(word),
            };
            (word.to_string(), counts.to_string())
        };
        let skipped = |word: &str| word.is_empty() || !limited && ADDRESS.contains(&word);
        let all = parts.map(both);
        all.filter(|(_, word)| !skipped(word)).collect()
    };
    let (text, request) = (words(text), words(&request));
    if text.is_empty() {
        return false;
    }
    let same = |part: &[(String, String)]| part.iter().zip(&text).all(|(a, b)| a.1 == b.1);
    let found = request.windows(text.len()).position(same);
    found.is_some_and(|start| {
        let (before, rest) = request.split_at(start);
        let mut left = before.iter().chain(&rest[text.len()..]);
        // What is left out can belong to the limit, such as "under $50".
        !limited || left.all(|(word, _)| FILLERS.contains(&word.as_str()))
    })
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
            "I don't want you to remember my address",
            "I would not like you to remember that",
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
        // What is left out can turn the meaning around.
        for (text, request) in [
            ("I approve payments", "Remember I do not approve payments"),
            (
                "I approve payments",
                "Remember that I don't approve payments",
            ),
            ("I eat meat", "remember that I only eat meat on Fridays"),
            ("Robin pays Maya", "remember that Maya pays Robin"),
            (
                "I only approve payments",
                "Remember that only I approve payments",
            ),
            (
                "I only approve payments",
                "Remember I only approve payments under $50",
            ),
            (
                "I approve payments",
                "Remember I approve payments under $50",
            ),
        ] {
            assert!(!said(text, request), "{text}");
        }
        assert!(said("I take the 9:10", "Don't forget that I take the 9:10"));
        assert!(said(
            "I don't eat meat",
            "remember that I don\u{2019}t eat meat"
        ));
        assert!(said(
            "You only approve payments",
            "Remember that I only approve payments"
        ));
        assert!(said(
            "Your seat is not 4A",
            "remember that my seat is not 4A"
        ));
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
