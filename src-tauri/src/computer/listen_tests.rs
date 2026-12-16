use super::super::voice::{State, TAP};
use super::*;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Microphone { capture: u64, on: bool, open: bool },
    Act(Act),
    State(State),
}
/// A room in which recognition answers at once and the microphone closes when it is told to.
#[derive(Clone)]
struct Fake {
    notes: Sender<Note>,
    seen: Arc<Mutex<Vec<Seen>>>,
    now: Arc<Mutex<Situation>>,
    text: &'static str,
}
impl Room for Fake {
    fn situation(&self) -> Situation {
        *self.now.locked()
    }
    fn microphone(&mut self, capture: u64, on: bool, open: bool) {
        let seen = Seen::Microphone { capture, on, open };
        self.seen.locked().push(seen);
        if !on {
            let _ = self.notes.send(Note::Closed(capture, None));
        }
    }
    fn act(&mut self, act: Act) {
        if let Act::Recognize(job) = act {
            let text = Ok(self.text.into());
            let _ = self.notes.send(Note::Recognized(job.number, text));
        } else {
            self.seen.locked().push(Seen::Act(act));
        }
    }
    fn show(&mut self, sight: &Sight) {
        let mut seen = self.seen.locked();
        if seen
            .iter()
            .rev()
            .find(|seen| matches!(seen, Seen::State(_)))
            != Some(&Seen::State(sight.state))
        {
            seen.push(Seen::State(sight.state));
        }
    }
}
fn listening(mode: Listening, text: &'static str) -> Fake {
    let (notes, inbox) = channel();
    let fake = Fake {
        notes,
        seen: Arc::default(),
        now: Arc::default(),
        text,
    };
    let mut room = fake.clone();
    std::thread::spawn(move || serve(&inbox, &mut room));
    fake.send(Note::Configure(Some(Options {
        mode,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        follow_up: true,
        ..Options::default()
    })));
    fake
}
impl Fake {
    fn send(&self, note: Note) {
        self.notes.send(note).unwrap();
    }
    fn speak(&self, capture: u64) {
        let part: Vec<f32> = (0..1600).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect();
        self.send(Note::Audio(capture, vec![0.0; 1600]));
        for _ in 0..15 {
            self.send(Note::Audio(capture, part.clone()));
        }
    }
    fn wait(&self, for_this: &Seen) {
        let start = Instant::now();
        while !self.seen.locked().contains(for_this) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{for_this:?} not in {:?}",
                self.seen.locked()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn submitted(&self) -> usize {
        let seen = self.seen.locked();
        let submit = |seen: &&Seen| matches!(seen, Seen::Act(Act::Submit(_)));
        seen.iter().filter(submit).count()
    }
}
fn microphone(capture: u64, on: bool, open: bool) -> Seen {
    Seen::Microphone { capture, on, open }
}

#[test]
fn a_request_goes_from_the_shortcut_to_the_agent() {
    let fake = listening(Listening::PushToTalk, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&microphone(1, true, false));
    std::thread::sleep(TAP + TICK * 2);
    fake.wait(&Seen::Act(Act::Speaking(true)));
    fake.speak(1);
    fake.send(Note::Key(false));
    fake.wait(&Seen::Act(Act::Submit("Open Mail".into())));
    // Audio of the first capture that arrives in the second one is not part of it.
    fake.send(Note::Key(true));
    fake.wait(&microphone(2, true, false));
    fake.speak(1);
    std::thread::sleep(TAP + TICK * 2);
    fake.send(Note::Key(false));
    fake.wait(&microphone(2, false, false));
    std::thread::sleep(TICK * 3);
    assert_eq!(fake.submitted(), 1);
}
#[test]
fn dictation_ends_listening_and_nothing_is_heard_meanwhile() {
    let fake = listening(Listening::Toggle, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&Seen::State(State::Listening));
    fake.now.locked().dictating = true;
    fake.wait(&microphone(1, false, false));
    fake.wait(&Seen::Act(Act::Speaking(false)));
    // The shortcut opens the widget, and no microphone.
    fake.send(Note::Key(true));
    fake.wait(&Seen::Act(Act::Widget));
    fake.send(Note::Button);
    std::thread::sleep(TICK * 3);
    assert!(!fake.seen.locked().contains(&microphone(2, true, false)));

    let fake = listening(Listening::OpenMic, "Hey Jarvis, open Mail");
    fake.wait(&microphone(1, true, true));
    fake.now.locked().dictating = true;
    fake.speak(1);
    std::thread::sleep(TICK * 5);
    assert!(!fake.seen.locked().contains(&Seen::Act(Act::Speaking(true))));
    fake.now.locked().dictating = false;
    std::thread::sleep(TICK * 2);
    fake.speak(1);
    fake.wait(&Seen::Act(Act::Speaking(true)));
}
#[test]
fn an_open_microphone_is_on_until_computer_use_or_open_mic_is_turned_off() {
    let fake = listening(Listening::OpenMic, "");
    fake.wait(&microphone(1, true, true));
    fake.wait(&Seen::State(State::Waiting));
    fake.send(Note::Configure(None));
    fake.wait(&microphone(1, false, true));
    fake.wait(&Seen::State(State::Off));
    fake.send(Note::Button);
    std::thread::sleep(TICK * 3);
    assert!(!fake.seen.locked().contains(&microphone(2, true, true)));
    let begun = |seen: &Seen| matches!(seen, Seen::Microphone { capture: 2, .. });
    assert!(!fake.seen.locked().iter().any(begun));
}

#[test]
fn an_app_is_opened_early_only_when_the_words_leave_no_doubt() {
    let apps = [
        "Mail",
        "Google Chrome",
        "Google",
        "Visual Studio Code",
        "Notes",
    ];
    let apps = apps.map(str::to_string);
    for (words, app) in [
        ("Open Mail and write to Maya", Some("Mail")),
        (
            "Can you open the Google Chrome window",
            Some("Google Chrome"),
        ),
        ("please, switch to Notes. Then", Some("Notes")),
        ("Go to Visual Studio Code and", Some("Visual Studio Code")),
        // It can still become another name.
        ("Open Mail", None),
        ("Open Mailchimp and", None),
        ("Don't open Mail yet", None),
        ("Open Mail, no wait, open Notes", None),
        ("Tell Maya to open Mail and", None),
        ("If I open Mail and", None),
        ("", None),
    ] {
        assert_eq!(named_app(words, &apps), app, "{words}");
    }
}

#[test]
fn a_wake_word_that_was_nearly_heard_gets_a_second_look_with_its_spelling() {
    let words = ["Hey Jarvis".to_string(), "Okay computer".to_string()];
    let listen = |first: &'static str, second: &'static str| {
        let hints = std::cell::RefCell::new(vec![]);
        let heard = hear_wake(&words, Sensitivity::Balanced, |hint| {
            hints.borrow_mut().push(hint.to_string());
            Ok(if hint.is_empty() { first } else { second }.into())
        });
        (heard.unwrap(), hints.into_inner().len())
    };
    // The model writes a name it does not expect as another one.
    let found = listen(
        "Hey, Joggy, what time is it?",
        "Hey Jarvis, what time is it?",
    );
    assert_eq!(found, ("Hey Jarvis, what time is it?".into(), 2));
    // What sounds different is not asked about, because the model can write the hint by itself.
    assert_eq!(
        listen("The weather is nice.", "Hey Jarvis."),
        ("The weather is nice.".into(), 1)
    );
    assert_eq!(listen("Hey Jarvis.", ""), ("Hey Jarvis.".into(), 1));
    assert_eq!(
        listen("Hey, Joggy.", "Hey, Joe."),
        ("Hey, Joggy.".into(), 2)
    );
}
