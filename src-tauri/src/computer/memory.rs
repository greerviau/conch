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

/// Whether the user's words ask to remember something. The assistant also reads windows, and
/// words in one must never be saved as if the user had said so.
pub fn wanted(request: &str) -> bool {
    WORDS.is_match(request)
}
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Adds `text` to `kept` unless it is there. Returns it as it is kept.
pub fn add(kept: &mut Vec<String>, text: &str) -> Result<String, String> {
    let text = plain(text);
    if text.is_empty() {
        return Err("there is nothing to remember".into());
    }
    if text.chars().count() > LONGEST {
        return Err(format!("it is longer than {LONGEST} characters"));
    }
    let same = |other: &&String| other.to_lowercase() == text.to_lowercase();
    if let Some(known) = kept.iter().find(same) {
        return Ok(known.clone());
    }
    if kept.len() >= MOST {
        return Err(format!(
            "Conch remembers {MOST} things already. The user can remove some in the settings"
        ));
    }
    kept.push(text.clone());
    Ok(text)
}
/// Keeps of each thing and of the list only what fits.
pub fn tidy(kept: &mut Vec<String>) {
    for text in std::mem::take(kept) {
        let _ = add(kept, &text);
    }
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
        ] {
            assert!(wanted(request), "{request}");
        }
        for request in [
            "what does this window say",
            "reply to Robin",
            "open my notes",
            "summarize the member list",
        ] {
            assert!(!wanted(request), "{request}");
        }
    }
    #[test]
    fn a_thing_is_kept_once_and_has_a_limit() {
        let mut kept = vec![];
        add(&mut kept, "  I take the\n 9:10 ").unwrap();
        add(&mut kept, "i take the 9:10").unwrap();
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
        assert_eq!(kept.len(), MOST);
        assert_eq!(kept[0], "a");
        assert_eq!(kept[1], "0");
    }
}
