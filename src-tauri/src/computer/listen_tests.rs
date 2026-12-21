use super::super::voice::TAP;
use super::*;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Microphone {
        capture: u64,
        on: bool,
        open: bool,
    },
    Act(Act),
    State(State),
    /// Whether the widget says that the microphone also hears what the Mac plays.
    Echoes(bool),
    CalledOff,
    Level(f32),
}
/// A room in which recognition answers at once and the microphone closes when it is told to.
#[derive(Clone)]
struct Fake {
    notes: Sender<Note>,
    seen: Arc<Mutex<Vec<Seen>>>,
    now: Arc<Mutex<Situation>>,
    text: &'static str,
    /// How often the user called something off, and that number when it was last silent.
    withdrawn: Arc<Mutex<(u64, u64)>>,
    /// Whether the user calls it off while the first words are recognized.
    hasty: bool,
    judging: Arc<Mutex<Option<u64>>>,
}
impl Room for Fake {
    fn situation(&self) -> Situation {
        *self.now.locked()
    }
    fn withdrawals(&self) -> u64 {
        self.withdrawn.locked().0
    }
    fn silent(&mut self, withdrawals: u64) {
        self.withdrawn.locked().1 = withdrawals;
    }
    fn judging(&mut self, number: Option<u64>) {
        *self.judging.locked() = number;
    }
    fn microphone(&mut self, capture: u64, on: bool, open: bool) {
        let seen = Seen::Microphone { capture, on, open };
        self.seen.locked().push(seen);
        if !on {
            let _ = self.notes.send(Note::Closed(capture, None));
        }
    }
    fn act(&mut self, act: Act) {
        if let Act::Submit { .. } = act {
            let withdrawn = self.withdrawn.locked();
            if withdrawn.0 != withdrawn.1 {
                return self.seen.locked().push(Seen::CalledOff);
            }
        }
        if let Act::Recognize(job) = act {
            self.withdrawn.locked().0 += u64::from(std::mem::take(&mut self.hasty));
            let text = Ok(self.text.to_string().into());
            let _ = self.notes.send(Note::Recognized(job.number, text));
        } else {
            self.seen.locked().push(Seen::Act(act));
        }
    }
    fn level(&mut self, level: f32) {
        self.seen.locked().push(Seen::Level(level));
    }
    fn show(&mut self, sight: &Sight) {
        let mut seen = self.seen.locked();
        seen.push(Seen::Echoes(sight.echoes));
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
fn listening(keep_open: bool, text: &'static str) -> Fake {
    let options = Options {
        keep_open,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        ..Options::default()
    };
    room(options, text, false)
}
fn room(options: Options, text: &'static str, hasty: bool) -> Fake {
    let (notes, inbox) = channel();
    let fake = Fake {
        notes,
        seen: Arc::default(),
        now: Arc::default(),
        text,
        withdrawn: Arc::default(),
        hasty,
        judging: Arc::default(),
    };
    let mut room = fake.clone();
    std::thread::spawn(move || serve(&inbox, &mut room));
    fake.send(Note::Configure(Some(options)));
    fake
}
impl Fake {
    fn send(&self, note: Note) {
        self.notes.send(note).unwrap();
    }
    fn hear(&self, capture: u64, samples: Vec<f32>) {
        self.hear_all(capture, samples, false);
    }
    fn hear_all(&self, capture: u64, samples: Vec<f32>, echoes: bool) {
        self.send(Note::Audio(
            capture,
            Heard {
                samples,
                until: Instant::now(),
                partial: false,
                echoes,
            },
        ));
    }
    fn echoes(&self) -> Vec<bool> {
        let seen = self.seen.locked();
        let echoes = seen.iter().filter_map(|seen| match seen {
            Seen::Echoes(echoes) => Some(*echoes),
            _ => None,
        });
        let mut echoes: Vec<bool> = echoes.collect();
        echoes.dedup();
        echoes
    }
    fn speak(&self, capture: u64) {
        let part: Vec<f32> = (0..1600).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect();
        self.hear(capture, vec![0.0; 1600]);
        for _ in 0..15 {
            self.hear(capture, part.clone());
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
        let submit = |seen: &&Seen| matches!(seen, Seen::Act(Act::Submit { .. }));
        seen.iter().filter(submit).count()
    }
}
fn microphone(capture: u64, on: bool, open: bool) -> Seen {
    Seen::Microphone { capture, on, open }
}

#[test]
fn a_request_goes_from_the_shortcut_to_the_agent() {
    let fake = listening(false, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&microphone(1, true, false));
    std::thread::sleep(TAP + TICK * 2);
    fake.wait(&Seen::Act(Act::Speaking(true)));
    fake.speak(1);
    fake.send(Note::Key(false));
    fake.wait(&Seen::Act(Act::Submit {
        words: "Open Mail".into(),
        overheard: false,
    }));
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
fn words_that_are_called_off_while_they_are_recognized_are_not_sent() {
    let options = Options {
        wake: true,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        ..Options::default()
    };
    let fake = room(options, "Hey Jarvis, open Mail", true);
    fake.wait(&microphone(1, true, true));
    let say = || {
        fake.speak(1);
        fake.hear(1, vec![0.0; 24_000]);
    };
    say();
    fake.wait(&Seen::CalledOff);
    assert_eq!(fake.submitted(), 0);
    // What the user says afterwards counts again. All of it comes at once here, so it seems to have
    // begun earlier.
    std::thread::sleep(Duration::from_millis(500));
    say();
    fake.wait(&Seen::Act(Act::Submit {
        words: "open Mail".into(),
        overheard: false,
    }));
}
#[test]
fn a_verdict_is_of_no_use_once_the_microphone_is_muted() {
    let options = Options {
        keep_open: true,
        judge: true,
        ..Options::default()
    };
    let fake = room(options, "Open Mail", false);
    fake.send(Note::Key(true));
    fake.send(Note::Key(false));
    fake.wait(&microphone(1, true, true));
    fake.speak(1);
    let until = |wanted: fn(&Option<u64>) -> bool| {
        let start = Instant::now();
        while !wanted(&fake.judging.locked()) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(TICK);
        }
    };
    until(Option::is_some);
    fake.send(Note::Button);
    until(Option::is_none);
}
#[test]
fn dictation_ends_listening_and_nothing_is_heard_meanwhile() {
    let fake = listening(false, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&Seen::State(State::Listening));
    fake.now.locked().dictating = true;
    fake.wait(&microphone(1, false, false));
    fake.wait(&Seen::Act(Act::Speaking(false)));
    // The shortcut opens the widget, and no microphone.
    fake.send(Note::Key(true));
    fake.wait(&Seen::Act(Act::Reveal));
    fake.send(Note::Button);
    std::thread::sleep(TICK * 3);
    assert!(!fake.seen.locked().contains(&microphone(2, true, false)));

    let fake = waiting("Hey Jarvis, open Mail");
    fake.now.locked().dictating = true;
    fake.speak(1);
    std::thread::sleep(TICK * 5);
    assert!(!fake.seen.locked().contains(&Seen::Act(Act::Speaking(true))));
    fake.now.locked().dictating = false;
    std::thread::sleep(TICK * 2);
    fake.hear(1, vec![0.0; 8_000]);
    fake.speak(1);
    fake.wait(&Seen::Act(Act::Speaking(true)));
}
/// A room that waits for the wake word.
fn waiting(text: &'static str) -> Fake {
    let fake = listening(false, text);
    fake.send(Note::Configure(Some(Options {
        wake: true,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        ..Options::default()
    })));
    fake.wait(&microphone(1, true, true));
    fake.wait(&Seen::State(State::Waiting));
    fake
}
#[test]
fn the_microphone_waits_for_the_wake_word_until_computer_use_is_turned_off() {
    let fake = waiting("");
    fake.send(Note::Configure(None));
    fake.wait(&microphone(1, false, true));
    fake.wait(&Seen::State(State::Off));
    fake.send(Note::Button);
    std::thread::sleep(TICK * 3);
    let begun = |seen: &Seen| matches!(seen, Seen::Microphone { capture: 2, .. });
    assert!(!fake.seen.locked().iter().any(begun));
}
#[test]
fn the_widget_learns_how_loud_the_user_is_but_nothing_of_the_wait_for_a_wake_word() {
    let levels = |fake: &Fake| -> Vec<f32> {
        let seen = fake.seen.locked();
        let levels = seen.iter().filter_map(|seen| match seen {
            Seen::Level(level) => Some(*level),
            _ => None,
        });
        levels.collect()
    };
    let fake = waiting("");
    fake.speak(1);
    std::thread::sleep(TICK * 3);
    assert!(levels(&fake).is_empty());
    let fake = listening(true, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&Seen::State(State::Listening));
    // Small parts are put together, so the widget gets no more than 20 levels a second.
    let say = |loud: f32, parts: usize| {
        for _ in 0..parts {
            fake.hear(1, vec![loud; 400]);
        }
    };
    // The noise of the room is no speech.
    say(0.01, 16);
    say(0.1, 2);
    say(1.0, 2);
    fake.wait(&Seen::Level(1.0));
    let levels = levels(&fake);
    assert_eq!(levels, [vec![0.0; 8], vec![0.1 * 6.0, 1.0]].concat());
}
#[test]
fn a_microphone_that_stays_open_is_silent_until_the_shortcut_and_ends_with_the_widget() {
    let fake = listening(true, "Open Mail");
    std::thread::sleep(TICK * 3);
    let begun = |seen: &Seen| matches!(seen, Seen::Microphone { .. });
    assert!(!fake.seen.locked().iter().any(begun));
    fake.send(Note::Key(true));
    fake.send(Note::Key(false));
    fake.wait(&microphone(1, true, true));
    fake.wait(&Seen::State(State::Listening));
    fake.send(Note::Hidden);
    fake.wait(&microphone(1, false, true));
    fake.wait(&Seen::State(State::Off));
}
#[test]
fn another_microphone_replaces_the_one_that_is_on() {
    let fake = waiting("");
    fake.send(Note::Device);
    fake.wait(&microphone(1, false, true));
    fake.wait(&microphone(2, true, true));
}
#[test]
fn only_words_that_two_readings_agree_on_are_settled() {
    for (before, now, words) in [
        ("", "Open the", ""),
        ("Open the no", "Open the notes app", "Open the"),
        // The recognizer changes marks and capitals as more words come.
        ("open the notes.", "Open the Notes, and", "Open the Notes,"),
        ("Open Mail", "Close Mail", ""),
        (
            "Open the notes app",
            "Open the notes app",
            "Open the notes app",
        ),
    ] {
        assert_eq!(settled(before, now), words, "{before} / {now}");
    }
    assert!(!worth("Open the", ""));
    assert!(worth("Open the notes", ""));
    assert!(!worth("Open the notes app", "Open the notes"));
    assert!(worth("Open the notes app and", "Open the notes"));
}

#[test]
fn a_named_app_opens_while_the_user_speaks_also_when_the_assistant_hears_along() {
    let apps = ["Mail".to_string(), "Notes".to_string()];
    let (read, words) = ("Open Mail and", "Open Mail and write to");
    let begin = |early, opened| beginning(early, read, words, "", &apps, opened);
    let both = Start {
        words: Some("Open Mail and".into()),
        app: Some("Mail"),
    };
    assert_eq!(begin(Early::Act, false), both);
    // One request opens one app, which the user can have closed since.
    let words_only = Start {
        app: None,
        ..begin(Early::Act, false)
    };
    assert_eq!(begin(Early::Act, true), words_only);
    let app_only = Start {
        words: None,
        app: Some("Mail"),
    };
    assert_eq!(begin(Early::Prepare, false), app_only);
    let nothing = Start {
        words: None,
        app: None,
    };
    assert_eq!(begin(Early::Nothing, false), nothing);
    assert_eq!(beginning(Early::Act, "", "", "", &apps, false), nothing);
}

#[test]
fn an_app_is_opened_early_only_when_the_words_leave_no_doubt() {
    let apps = [
        "Mail",
        "Google Chrome",
        "Google",
        "Visual Studio Code",
        "Notes",
        "T3 Code (Beta)",
        "Activity Monitor",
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
        // The first words of a name are enough once the sentence goes on without it.
        ("go to T3 and send a message", Some("T3 Code (Beta)")),
        ("Go to T-3, then", Some("T3 Code (Beta)")),
        // Other ways to ask for an app, also after a word or two that begin a sentence.
        ("Going back to T3 and send", Some("T3 Code (Beta)")),
        ("Okay, now go back to Notes and", Some("Notes")),
        ("So let's switch back to Notes and", Some("Notes")),
        ("Bring up Notes and", Some("Notes")),
        ("Head over to Notes and", Some("Notes")),
        ("Take me to Notes and", Some("Notes")),
        // A name with a digit in it is no word of every day, so any word can follow it.
        ("Go to T3, type hello", Some("T3 Code (Beta)")),
        ("Go to Visual Studio today", None),
        ("I'm going to Notes", None),
        ("go to T3", None),
        ("Go to Visual Studio and", Some("Visual Studio Code")),
        // A word of every day can begin a name too.
        ("Go to my activity and show yesterday's workouts", None),
        ("go to T3 Code", None),
    ] {
        assert_eq!(named_app(words, &apps), app, "{words}");
    }
    // Unless they begin more than one name.
    let two = ["T3 Code (Beta)".to_string(), "T3 Studio".to_string()];
    assert_eq!(named_app("go to T3 and send", &two), None);
    assert_eq!(named_app("go to T3 Studio", &two), None);
    assert_eq!(named_app("go to T3 Studio and", &two), Some("T3 Studio"));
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

#[test]
fn the_microphone_opens_when_conch_asks_and_hears_the_yes() {
    let options = Options {
        approval: super::super::voice::Approval::Yes,
        ..Options::default()
    };
    let fake = room(options, "Yes.", false);
    *fake.now.locked() = Situation {
        busy: true,
        asking: Some(3),
        dictating: false,
    };
    fake.send(Note::Asking);
    // It hears while Conch speaks, so it needs the echo cancellation.
    fake.wait(&microphone(1, true, true));
    fake.hear(1, vec![0.0; 8_000]);
    fake.speak(1);
    for _ in 0..15 {
        fake.hear(1, vec![0.0; 1600]);
    }
    fake.wait(&Seen::Act(Act::Answer(3, true)));
    fake.now.locked().asking = None;
    fake.wait(&microphone(1, false, false));
}

/// Sends one second of silence. The speech that begins 0.3 seconds later comes only `late` after
/// the silence, and `meanwhile` runs right before.
fn on_its_way(fake: &Fake, late: Duration, meanwhile: impl FnOnce()) {
    fake.hear(1, vec![0.0; 16_000]);
    std::thread::sleep(late);
    meanwhile();
    std::thread::sleep(TICK * 3);
    let begun = Instant::now() - late - TICK * 3;
    let speech: Vec<f32> = (0..1600).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect();
    for i in 0..25 {
        let part = if (3..13).contains(&i) {
            speech.clone()
        } else {
            vec![0.0; 1600]
        };
        let until = begun + Duration::from_millis(100) * (i + 1);
        let piece = Heard {
            samples: part,
            until,
            partial: false,
            echoes: false,
        };
        fake.send(Note::Audio(1, piece));
    }
}
#[test]
fn a_yes_that_was_said_before_the_question_came_is_no_answer() {
    let options = Options {
        wake: true,
        approval: super::super::voice::Approval::Yes,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        ..Options::default()
    };
    let fake = room(options, "Yes.", false);
    fake.wait(&microphone(1, true, true));
    let now = fake.now.clone();
    on_its_way(&fake, Duration::from_millis(500), || {
        *now.locked() = Situation {
            busy: true,
            asking: Some(3),
            dictating: false,
        };
    });
    std::thread::sleep(TICK * 5);
    let allowed = Seen::Act(Act::Answer(3, true));
    assert!(!fake.seen.locked().contains(&allowed));
    // One that is said afterwards counts.
    fake.speak(1);
    fake.hear(1, vec![0.0; 24_000]);
    fake.wait(&allowed);
}
#[test]
fn a_yes_that_was_heard_while_conch_spoke_is_no_answer() {
    let options = Options {
        wake: true,
        approval: super::super::voice::Approval::Yes,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        ..Options::default()
    };
    let fake = room(options, "Yes.", false);
    fake.wait(&microphone(1, true, true));
    fake.now.locked().asking = Some(3);
    std::thread::sleep(TICK * 3);
    let speech: Vec<f32> = (0..16_000).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect();
    for (partial, samples) in [
        (true, vec![0.0; 8_000]),
        (true, speech),
        (false, vec![0.0; 24_000]),
    ] {
        for part in samples.chunks(1_600) {
            let piece = Heard {
                samples: part.to_vec(),
                until: Instant::now(),
                partial,
                echoes: false,
            };
            fake.send(Note::Audio(1, piece));
        }
    }
    std::thread::sleep(TICK * 5);
    let allowed = Seen::Act(Act::Answer(3, true));
    assert!(!fake.seen.locked().contains(&allowed));
    fake.speak(1);
    fake.hear(1, vec![0.0; 24_000]);
    fake.wait(&allowed);
}
#[test]
fn a_stop_calls_off_words_that_were_said_before_it_and_came_after_it() {
    let fake = waiting("Hey Jarvis, open Mail");
    let withdrawn = fake.withdrawn.clone();
    on_its_way(&fake, Duration::from_millis(500), || {
        withdrawn.locked().0 += 1
    });
    fake.wait(&Seen::CalledOff);
    assert_eq!(fake.submitted(), 0);
}
#[test]
fn a_stop_calls_off_words_that_had_just_begun() {
    let fake = listening(true, "Open Mail");
    fake.send(Note::Key(true));
    fake.send(Note::Key(false));
    fake.wait(&microphone(1, true, true));
    fake.hear(1, vec![0.0; 16_000]);
    fake.send(Note::Cancel);
    fake.wait(&Seen::State(State::Live));
    let begun = Instant::now();
    // The words begin 0.1 seconds after that, and the user stops Conch 0.15 seconds later.
    std::thread::sleep(Duration::from_millis(250));
    fake.withdrawn.locked().0 += 1;
    std::thread::sleep(TICK * 3);
    let speech: Vec<f32> = (0..1600).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect();
    for i in 1..25 {
        let piece = Heard {
            samples: if (2..11).contains(&i) {
                speech.clone()
            } else {
                vec![0.0; 1600]
            },
            until: begun + Duration::from_millis(100) * i,
            partial: false,
            echoes: false,
        };
        fake.send(Note::Audio(1, piece));
    }
    fake.wait(&Seen::CalledOff);
    assert_eq!(fake.submitted(), 0);
}
#[test]
fn a_request_by_shortcut_right_after_a_stop_counts() {
    let fake = waiting("Open Mail");
    fake.hear(1, vec![0.0; 16_000]);
    std::thread::sleep(Duration::from_millis(200));
    fake.withdrawn.locked().0 += 1;
    std::thread::sleep(TICK * 3);
    fake.send(Note::Key(true));
    fake.wait(&Seen::Act(Act::Speaking(true)));
    for _ in 0..4 {
        fake.hear(1, vec![0.0; 1600]);
    }
    fake.speak(1);
    std::thread::sleep(TAP);
    fake.send(Note::Key(false));
    fake.hear(1, vec![0.0; 24_000]);
    fake.wait(&Seen::Act(Act::Submit {
        words: "Open Mail".into(),
        overheard: false,
    }));
}
#[test]
fn the_end_of_a_dictation_is_no_request() {
    let fake = waiting("Hey Jarvis, open Mail");
    fake.now.locked().dictating = true;
    std::thread::sleep(TICK * 3);
    fake.hear(1, vec![0.0; 1600]);
    let begun = Instant::now();
    std::thread::sleep(Duration::from_millis(600));
    fake.now.locked().dictating = false;
    std::thread::sleep(TICK * 3);
    // The last words of the dictation come only now.
    let speech: Vec<f32> = (0..1600).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect();
    for i in 1..25 {
        let piece = Heard {
            samples: if i <= 6 {
                speech.clone()
            } else {
                vec![0.0; 1600]
            },
            until: begun + Duration::from_millis(100) * i,
            partial: false,
            echoes: false,
        };
        fake.send(Note::Audio(1, piece));
    }
    std::thread::sleep(TICK * 5);
    assert!(!fake.seen.locked().contains(&Seen::Act(Act::Speaking(true))));
}
#[test]
fn the_widget_says_that_the_microphone_also_hears_the_mac_only_while_it_is_on_for_the_user() {
    let quiet = || vec![0.0; 1600];
    let fake = listening(true, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&microphone(1, true, true));
    fake.hear_all(1, quiet(), false);
    fake.hear_all(1, quiet(), true);
    fake.wait(&Seen::Echoes(true));
    // What played has ended.
    fake.hear_all(1, quiet(), false);
    // It plays again, and then the microphone goes off.
    fake.hear_all(1, quiet(), true);
    fake.send(Note::Hidden);
    fake.wait(&microphone(1, false, true));
    std::thread::sleep(TICK * 3);
    assert_eq!(fake.echoes(), [false, true, false, true, false]);

    let options = Options {
        wake: true,
        phrases: Phrase::new("Hey Jarvis").into_iter().collect(),
        ..Options::default()
    };
    let waits = room(options, "Open Mail", false);
    waits.wait(&microphone(1, true, true));
    waits.hear_all(1, quiet(), true);
    std::thread::sleep(TICK * 3);
    assert_eq!(waits.echoes(), [false], "it only waits for a wake word");
}
#[test]
fn only_words_count_as_another_reading_of_the_request() {
    let sight = |state, words: &str, early: &str| Sight {
        state,
        words: words.into(),
        early: early.into(),
        ..Sight::default()
    };
    let before = sight(State::Listening, "Open Mail and", "Open Mail");
    let warned = Sight {
        echoes: true,
        notice: "Say it again".into(),
        ..before.clone()
    };
    assert!(!read_again(&before, &warned));
    assert!(read_again(
        &before,
        &sight(State::Listening, "Open Mail and write", "Open Mail")
    ));
    assert!(read_again(
        &before,
        &sight(State::Listening, "Open Mail and", "Open Mail and")
    ));
    assert!(read_again(
        &sight(State::Live, "", ""),
        &sight(State::Listening, "", "")
    ));
    assert!(!read_again(
        &before,
        &sight(State::Finishing, "Open Mail and write", "")
    ));
}
#[test]
fn the_widget_stops_to_say_that_it_hears_the_mac_while_the_user_dictates() {
    let fake = listening(true, "Open Mail");
    fake.send(Note::Key(true));
    fake.wait(&microphone(1, true, true));
    fake.hear_all(1, vec![0.0; 1600], true);
    fake.wait(&Seen::Echoes(true));
    fake.now.locked().dictating = true;
    std::thread::sleep(TICK * 3);
    fake.hear_all(1, vec![0.0; 1600], false);
    std::thread::sleep(TICK * 3);
    assert_eq!(fake.echoes(), [false, true, false]);
}
