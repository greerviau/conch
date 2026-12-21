use super::*;

/// Audio that counts as speech, and as silence.
fn speech_for(seconds: f32) -> Vec<f32> {
    let length = (seconds * RATE as f32) as usize;
    (0..length).map(|i| 0.1 * (i as f32 * 0.3).sin()).collect()
}
fn quiet(seconds: f32) -> Vec<f32> {
    vec![0.0; (seconds * RATE as f32) as usize]
}
/// A listener with a recognizer that answers at once with what the test says.
struct Room {
    voice: Voice,
    now: Instant,
    acts: Vec<Act>,
    /// The text of the next recognitions. The last one repeats.
    texts: Vec<&'static str>,
    jobs: Vec<Job>,
    /// Whether the recognizer is slow: it answers only in `answer`.
    slow: bool,
    /// What the judge says of everything, how often it was asked, and the last number.
    verdict: Option<Verdict>,
    judged: Vec<(u64, String)>,
    silent_judge: bool,
    /// Whether the sound can lack words, because Conch itself speaks.
    partial: bool,
}
fn options(keep_open: bool, wake: bool) -> Options {
    Options {
        keep_open,
        wake,
        phrases: vec![Phrase::new("Hey Jarvis").unwrap()],
        name: "Hey Jarvis".into(),
        ..Options::default()
    }
}
/// `HAND` listens only after the shortcut, `WAKE` after a wake word too, and `OPEN` goes on
/// afterwards.
const HAND: (bool, bool) = (false, false);
const WAKE: (bool, bool) = (false, true);
const OPEN: (bool, bool) = (true, false);
fn room((keep_open, wake): (bool, bool), texts: &[&'static str]) -> Room {
    let mut room = Room {
        voice: Voice::default(),
        now: Instant::now(),
        acts: vec![],
        texts: texts.to_vec(),
        jobs: vec![],
        slow: false,
        verdict: None,
        judged: vec![],
        silent_judge: false,
        partial: false,
    };
    let acts = room.voice.configure(options(keep_open, wake));
    room.take(acts);
    room
}
/// A room in which the microphone stays open and nothing was said yet.
fn live(texts: &[&'static str]) -> Room {
    let mut room = room(OPEN, texts);
    room.press(0.1);
    let acts = room.voice.cancel();
    room.take(acts);
    assert_eq!(room.state(), State::Live);
    assert!(room.voice.sight().open);
    room.acts();
    room
}
impl Room {
    fn take(&mut self, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Recognize(job) if self.slow => self.jobs.push(job),
                Act::Recognize(job) => {
                    let text = if self.texts.len() > 1 {
                        self.texts.remove(0)
                    } else {
                        self.texts.first().copied().unwrap_or_default()
                    };
                    self.jobs.push(job);
                    self.answer(text);
                }
                Act::Judge(number, words) => {
                    self.judged.push((number, words));
                    if !self.silent_judge {
                        let acts = self.voice.judged(number, self.verdict);
                        self.take(acts);
                    }
                }
                act => {
                    let stops = act == Act::Microphone(false);
                    self.acts.push(act);
                    // The microphone stops after its last audio.
                    if stops {
                        let acts = self.voice.closed(None);
                        self.take(acts);
                    }
                }
            }
        }
    }
    fn hear(&mut self, audio: Vec<f32>) {
        for part in audio.chunks(RATE / 10) {
            self.now += Duration::from_millis(100);
            let acts = self.voice.feed(part, self.partial);
            self.take(acts);
        }
    }
    fn key(&mut self, down: bool) {
        let acts = self.voice.key(down, self.now);
        self.take(acts);
    }
    /// Holds the shortcut for this many seconds of silence.
    fn press(&mut self, seconds: f32) {
        self.key(true);
        self.hear(quiet(seconds));
        self.key(false);
    }
    /// Ends the latest recognition.
    fn answer(&mut self, text: &str) {
        let number = self.jobs.last().unwrap().number;
        let text = Ok(text.to_string().into());
        let acts = self.voice.recognized(number, text);
        self.take(acts);
    }
    /// Gives the same answer until nothing is left to recognize.
    fn drain(&mut self, text: &str) {
        let mut known = 0;
        while self.jobs.len() > known {
            known = self.jobs.len();
            self.answer(text);
        }
    }
    /// How many seconds of audio the latest recognition got.
    fn length(&self) -> f32 {
        self.jobs.last().unwrap().audio.len() as f32 / RATE as f32
    }
    /// What happened since the last call.
    fn acts(&mut self) -> Vec<Act> {
        std::mem::take(&mut self.acts)
    }
    fn state(&self) -> State {
        self.voice.sight().state
    }
}
fn submit(words: &str, overheard: bool) -> Act {
    let words = words.into();
    Act::Submit { words, overheard }
}
/// A request replaces the one that runs before that one may go on.
fn sent(text: &str) -> Vec<Act> {
    vec![submit(text, false), Act::Speaking(false)]
}
fn begun() -> Vec<Act> {
    vec![Act::Reveal, Act::Speaking(true)]
}
fn submits(acts: &[Act]) -> bool {
    acts.iter().any(|act| matches!(act, Act::Submit { .. }))
}

#[test]
fn one_press_opens_the_widget_and_sends_what_is_said_until_silence() {
    let mut room = room(HAND, &["Open", "Open Mail."]);
    room.key(true);
    assert_eq!(room.acts(), [vec![Act::Microphone(true)], begun()].concat());
    assert_eq!(room.state(), State::Listening);
    room.hear(quiet(0.1));
    room.key(false);
    assert_eq!(room.acts(), [Act::Reveal]);
    room.hear([quiet(3.0), speech_for(0.8)].concat());
    assert_eq!(room.voice.sight().words, "Open");
    room.hear([speech_for(0.6), quiet(0.6)].concat());
    assert_eq!(room.acts(), []);
    room.hear(quiet(0.5));
    assert_eq!(
        room.acts(),
        [sent("Open Mail."), vec![Act::Microphone(false)]].concat()
    );
    assert_eq!(room.state(), State::Off);
    assert!(room.voice.idle());
    // The next press starts again.
    room.key(true);
    assert_eq!(room.state(), State::Listening);
}
#[test]
fn a_held_shortcut_sends_on_release_however_long_the_pauses_are() {
    let mut room = room(HAND, &["Open Mail."]);
    room.key(true);
    room.hear([speech_for(0.8), quiet(5.0), speech_for(0.5), quiet(0.1)].concat());
    assert_eq!(room.state(), State::Listening);
    room.acts();
    room.key(false);
    let acts = room.acts();
    assert_eq!(acts[0], Act::Microphone(false));
    assert_eq!(acts[1..], sent("Open Mail."));
    assert!(room.length() > 6.0);
}
#[test]
fn another_press_sends_at_once_or_closes_when_nothing_was_said() {
    let mut room = room(HAND, &["Open Mail."]);
    room.press(0.1);
    room.hear(speech_for(0.8));
    room.acts();
    room.key(true);
    assert_eq!(
        room.acts(),
        [vec![Act::Microphone(false)], sent("Open Mail.")].concat()
    );
    // The release of that press does nothing.
    room.key(false);
    assert_eq!(room.acts(), []);

    room.press(0.1);
    room.acts();
    room.key(true);
    let closed = [Act::Speaking(false), Act::Microphone(false), Act::Hide];
    assert_eq!(room.acts(), closed);
    room.key(false);
    assert_eq!((room.acts(), room.state()), (vec![], State::Off));
}
#[test]
fn a_press_that_nobody_speaks_after_ends_by_itself() {
    let mut room = room(HAND, &["Open Mail."]);
    room.press(0.1);
    room.acts();
    room.hear(quiet(8.0));
    assert_eq!(room.acts(), [Act::Speaking(false), Act::Microphone(false)]);
    assert!(room.jobs.is_empty());
    assert_eq!(room.voice.sight().notice, UNHEARD);
    room.key(true);
    assert_eq!(room.voice.sight().notice, "");
}
#[test]
fn text_that_already_covers_the_speech_is_used_without_another_recognition() {
    let mut room = room(HAND, &["Open Mail."]);
    room.key(true);
    room.hear([quiet(0.4), speech_for(0.4), quiet(0.6)].concat());
    assert_eq!(room.jobs.len(), 1);
    room.key(false);
    assert_eq!(room.jobs.len(), 1);
    assert!(room.acts().ends_with(&sent("Open Mail.")));
}
#[test]
fn audio_that_arrives_after_the_release_still_counts() {
    let mut voice = Voice::default();
    voice.button();
    for part in [quiet(0.4), speech_for(0.4)].concat().chunks(1600) {
        voice.feed(part, false);
    }
    assert_eq!(voice.button(), [Act::Microphone(false)]);
    assert_eq!(voice.sight().state, State::Finishing);
    voice.feed(&speech_for(0.1), false);
    let acts = voice.closed(None);
    let [Act::Recognize(job)] = &acts[..] else {
        panic!("{acts:?}");
    };
    assert_eq!(job.audio.len(), (0.9 * RATE as f32) as usize);
    let acts = voice.recognized(job.number, Ok("Open Mail".to_string().into()));
    assert_eq!(acts, sent("Open Mail"));

    // A microphone that stays on is not stopped for that.
    let mut room = room(WAKE, &["Open Mail."]);
    room.key(true);
    room.hear(speech_for(0.5));
    room.acts();
    room.key(false);
    assert_eq!((room.acts(), room.state()), (vec![], State::Finishing));
    room.hear(speech_for(0.2));
    assert_eq!(room.acts(), sent("Open Mail."));
    assert!((0.6..0.7).contains(&room.length()), "{}", room.length());
}
#[test]
fn a_long_request_is_put_together_from_its_parts() {
    let mut room = room(HAND, &[""]);
    room.key(true);
    room.texts = vec!["One."];
    room.hear([quiet(0.4), speech_for(9.0), quiet(1.2)].concat());
    room.texts = vec!["Two."];
    room.hear([speech_for(1.0), quiet(0.4)].concat());
    assert_eq!(room.voice.sight().words, "One. Two.");
    room.key(false);
    assert!(room.acts().ends_with(&sent("One. Two.")));
    // The second part was recognized without the first.
    assert!(room.length() < 5.0);
}
#[test]
fn a_failure_is_shown_and_lets_the_running_request_go_on() {
    let mut room = room(HAND, &[]);
    room.slow = true;
    room.key(true);
    room.hear(speech_for(0.8));
    room.acts();
    let number = room.jobs[0].number;
    let acts = room
        .voice
        .recognized(number, Err("Download a model".into()));
    assert_eq!(acts, [Act::Speaking(false), Act::Microphone(false)]);
    assert_eq!(room.voice.sight().notice, "Download a model");
    for mode in [HAND, WAKE, OPEN] {
        let mut room = self::room(mode, &[]);
        room.press(0.1);
        let acts = room.voice.closed(Some("No microphone".into()));
        assert_eq!(acts, [Act::Speaking(false), Act::Reveal]);
        assert_eq!(room.state(), State::Off);
        assert_eq!(room.voice.sight().notice, "No microphone");
        room.acts();
        // The next press tries again.
        room.key(true);
        assert_eq!(room.acts()[0], Act::Microphone(true));
    }
}

#[test]
fn nothing_is_sent_without_the_wake_word() {
    let mut room = room(WAKE, &["Did you see the game? Open Mail."]);
    assert_eq!(room.acts(), [Act::Microphone(true)]);
    room.hear([quiet(1.0), speech_for(6.0), quiet(1.5)].concat());
    room.hear([speech_for(0.5), quiet(1.5)].concat());
    assert_eq!(room.acts(), []);
    assert_eq!(room.state(), State::Waiting);
    assert_eq!(room.voice.sight().wake, "Hey Jarvis");
    assert!(room.jobs.iter().all(|job| job.wake && job.words));
    // Three looks at the long stretch and one at the short one.
    assert_eq!(room.jobs.len(), 4);
}
#[test]
fn a_request_after_the_wake_word_is_sent_when_the_user_is_silent() {
    let texts = ["Hey Jarvis", "Hey Jarvis, open", "Hey, Jervis. Open Mail."];
    let mut room = room(WAKE, &texts);
    room.acts();
    room.hear([quiet(1.0), speech_for(1.4)].concat());
    assert_eq!(room.acts(), begun());
    assert_eq!(room.voice.sight().words, "open");
    room.hear([speech_for(0.6), quiet(0.6)].concat());
    assert_eq!(room.acts(), []);
    room.hear(quiet(0.4));
    assert_eq!(room.acts(), sent("Open Mail."));
    // The widget stays, and only the wake word or the shortcut starts the next request.
    assert_eq!(room.state(), State::Waiting);
    assert!(room.length() > 2.0);
}
#[test]
fn after_the_wake_word_alone_conch_waits_for_the_request() {
    let mut room = room(WAKE, &["Hey Jarvis."]);
    room.acts();
    room.hear([quiet(1.0), speech_for(0.8), quiet(3.0)].concat());
    assert_eq!((room.acts(), room.state()), (begun(), State::Listening));
    room.texts = vec!["Hey Jarvis. Open Mail."];
    room.hear([speech_for(0.8), quiet(1.0)].concat());
    assert_eq!(room.acts(), sent("Open Mail."));

    room.texts = vec!["Hey Jarvis."];
    room.hear([speech_for(0.8), quiet(10.0)].concat());
    let given_up = [begun(), vec![Act::Speaking(false)]].concat();
    assert_eq!((room.acts(), room.state()), (given_up, State::Waiting));
}
#[test]
fn a_wake_word_model_decides_without_words_and_marks_where_the_request_begins() {
    let mut room = room(WAKE, &[]);
    room.slow = true;
    let mut options = options(false, true);
    options.phrases.clear();
    room.voice.configure(options);
    room.acts();
    let wake = |room: &mut Room| {
        // What was said right before the wake word is for someone else.
        room.hear([quiet(1.0), speech_for(2.8), quiet(0.5)].concat());
        let job = room.jobs.last().unwrap();
        assert!(job.wake && !job.words);
        let text = Text {
            words: String::new(),
            // The speech starts after the lead.
            woken: Some(LEAD + samples(2800)),
        };
        let acts = room.voice.recognized(job.number, Ok(text));
        room.take(acts);
        assert_eq!(room.acts(), begun());
    };
    wake(&mut room);
    let before = room.jobs.len();
    // The request holds neither the wake word nor what came before it, so nothing is taken off
    // words that only sound like one.
    (room.slow, room.texts) = (false, vec!["Hey Jarviz, open Mail."]);
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert_eq!(room.acts(), sent("Hey Jarviz, open Mail."));
    for job in &room.jobs[before..] {
        assert!(job.audio.len() < samples(2600), "{}", job.audio.len());
    }
    room.slow = true;
    wake(&mut room);
    room.hear(quiet(8.0));
    assert_eq!(room.acts(), [Act::Speaking(false)]);
    // While something runs, the words are needed for "stop".
    room.voice.situation(true, None, 0);
    room.hear([speech_for(0.5), quiet(0.5)].concat());
    assert!(room.jobs.last().unwrap().words);
}
#[test]
fn stop_works_without_the_wake_word_only_while_something_runs() {
    let mut room = room(WAKE, &["Stop."]);
    room.acts();
    room.hear([quiet(1.0), speech_for(0.4), quiet(1.0)].concat());
    assert_eq!(room.acts(), []);
    room.voice.situation(true, None, 0);
    room.hear([speech_for(0.4), quiet(1.0)].concat());
    assert_eq!(room.acts(), [Act::Stop]);
    room.texts = vec!["Stop by the store on the way."];
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert_eq!(room.acts(), []);
}

#[test]
fn an_open_microphone_goes_on_after_a_request_until_the_widget_closes() {
    for close in ["word", "key", "button"] {
        let mut room = room(OPEN, &["Open Mail."]);
        // Nothing listens before the shortcut.
        assert_eq!((room.acts(), room.state()), (vec![], State::Off));
        room.press(0.1);
        room.hear([speech_for(0.8), quiet(1.0)].concat());
        assert!(room.acts().ends_with(&sent("Open Mail.")));
        assert_eq!(room.state(), State::Live);
        // Without a wake word it can be meant for someone else.
        room.texts = vec!["And reply to Maya."];
        room.hear([quiet(20.0), speech_for(0.8), quiet(1.0)].concat());
        let overheard = vec![submit("And reply to Maya.", true), Act::Speaking(false)];
        assert_eq!(room.acts(), [begun(), overheard].concat());
        room.texts = vec!["Hey Jarvis, reply to Noah."];
        room.hear([speech_for(0.8), quiet(1.0)].concat());
        assert!(room.acts().ends_with(&sent("reply to Noah.")));
        match close {
            "word" => {
                room.texts = vec!["Close yourself."];
                room.hear([speech_for(0.6), quiet(0.6)].concat());
                let acts = room.acts();
                let end = [Act::Hide, Act::Speaking(false), Act::Microphone(false)];
                assert!(acts.ends_with(&end), "{acts:?}");
            }
            "key" => {
                room.key(true);
                assert_eq!(room.acts(), [Act::Microphone(false), Act::Hide]);
            }
            _ => assert_eq!(room.voice.hidden(), [Act::Microphone(false)]),
        }
        assert_eq!(room.state(), State::Off);
    }
}
#[test]
fn an_open_microphone_and_a_wake_word_work_together() {
    let mut room = room((true, true), &["Hey Jarvis, open Mail."]);
    assert_eq!(room.state(), State::Waiting);
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert!(room.acts().ends_with(&sent("open Mail.")));
    assert_eq!(room.state(), State::Live);
    // Closing goes back to the wake word, and the microphone is never turned off.
    assert_eq!(room.voice.hidden(), []);
    assert_eq!(room.state(), State::Waiting);
    assert_eq!(room.voice.hidden(), []);
}
#[test]
fn closing_the_widget_calls_off_a_wake_word_that_is_still_being_recognized() {
    let mut room = room(WAKE, &[]);
    room.slow = true;
    room.acts();
    room.hear([quiet(1.0), speech_for(1.0), quiet(0.5)].concat());
    assert_eq!(room.voice.hidden(), []);
    room.answer("Hey Jarvis, open Mail.");
    assert_eq!((room.acts(), room.state()), (vec![], State::Waiting));
    // The next one works.
    (room.slow, room.texts) = (false, vec!["Hey Jarvis, open Mail."]);
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert!(room.acts().ends_with(&sent("open Mail.")));
}
#[test]
fn a_noise_in_the_room_interrupts_nothing() {
    let mut room = live(&[""]);
    room.hear([speech_for(0.4), quiet(1.5), speech_for(0.4), quiet(1.5)].concat());
    assert_eq!((room.acts(), room.state()), (vec![], State::Live));
    assert!(!room.jobs.is_empty());
    let audio = |room: &Room| match &room.voice.mind {
        Mind::Talking(talk) => talk.heard.audio.len(),
        _ => panic!("not listening"),
    };
    assert!(audio(&room) < samples(3000));
    room.hear(quiet(60.0));
    assert!(audio(&room) <= AIR);
}
#[test]
fn stop_listening_turns_the_microphone_off_also_while_it_is_muted() {
    for muted in [false, true] {
        let mut room = live(&["Stop listening."]);
        if muted {
            let acts = room.voice.button();
            room.take(acts);
            assert_eq!(room.state(), State::Muted);
        }
        room.hear([quiet(0.5), speech_for(0.6), quiet(1.0)].concat());
        let acts = room.acts();
        assert_eq!(acts.last(), Some(&Act::Microphone(false)), "{acts:?}");
        assert!(!acts.contains(&Act::Hide));
        assert_eq!(room.state(), State::Off);
    }
}
#[test]
fn the_microphone_shows_as_on_only_while_it_is_on_for_the_user() {
    let mut open = live(&["Mute."]);
    assert!(open.voice.sight().on);
    open.hear([speech_for(0.4), quiet(0.6)].concat());
    assert_eq!((open.state(), open.voice.sight().on), (State::Muted, false));
    let mut hand = room(HAND, &["Open Mail."]);
    assert!(!hand.voice.sight().on);
    hand.key(true);
    assert!(hand.voice.sight().on);
    // With a wake word the microphone is on all the time, but not for anything else.
    let mut wake = approving(Approval::Yes, WAKE, "So I said to him.");
    assert_eq!(
        (wake.state(), wake.voice.sight().on),
        (State::Waiting, false)
    );
    wake.ask(Some(7));
    assert!(wake.voice.sight().on);
    wake.ask(None);
    assert!(!wake.voice.sight().on);
}
#[test]
fn mute_sends_nothing_until_unmute_the_wake_word_or_the_shortcut() {
    for (end, texts) in [
        ("word", "Unmute."),
        ("wake", "Hey Jarvis, open Mail."),
        ("key", ""),
        ("button", ""),
    ] {
        let mut room = live(&["Mute."]);
        room.hear([speech_for(0.4), quiet(0.6)].concat());
        assert_eq!(room.acts(), [begun(), vec![Act::Speaking(false)]].concat());
        assert_eq!(room.state(), State::Muted);
        room.texts = vec!["Reply to Maya."];
        room.hear([speech_for(2.0), quiet(2.0)].concat());
        assert_eq!((room.acts(), room.state()), (vec![], State::Muted));
        // Only the small model heard it, for the words that end this.
        assert!(room.jobs[1..].iter().all(|job| job.wake && job.words));
        room.texts = vec![texts];
        match end {
            "key" => room.key(true),
            "button" => {
                let acts = room.voice.button();
                room.take(acts);
            }
            _ => room.hear([speech_for(1.0), quiet(1.0)].concat()),
        }
        let acts = room.acts();
        match end {
            "wake" => assert!(acts.ends_with(&sent("open Mail."))),
            "key" => assert_eq!(acts, begun()),
            _ => assert_eq!(acts, []),
        }
        let state = if end == "key" {
            State::Listening
        } else {
            State::Live
        };
        assert_eq!(room.state(), state, "{end}");
    }
    let mut room = live(&["Close."]);
    let acts = room.voice.button();
    assert_eq!((acts, room.state()), (vec![], State::Muted));
    room.hear([speech_for(0.4), quiet(1.0)].concat());
    assert_eq!(room.acts(), [Act::Microphone(false), Act::Hide]);
}
#[test]
fn mute_and_stop_in_one_breath_does_both() {
    let mut room = live(&["Mute and stop yourself."]);
    room.voice.situation(true, None, 0);
    room.hear([speech_for(1.2), quiet(1.0)].concat());
    let acts = room.acts();
    assert!(acts.contains(&Act::Stop), "{acts:?}");
    assert!(!acts.iter().any(|act| matches!(act, Act::Submit { .. })));
    assert_eq!(room.state(), State::Muted);
}
#[test]
fn the_assistant_can_mute_an_open_microphone_and_never_unmutes_it() {
    let mut room = live(&[]);
    for _ in 0..2 {
        let acts = room.voice.mute();
        room.take(acts);
        assert_eq!(room.state(), State::Muted);
    }
}
#[test]
fn a_request_tells_how_long_ago_its_last_word_was() {
    let mut room = live(&["Open Mail."]);
    room.hear([speech_for(1.0), quiet(2.0)].concat());
    assert!(submits(&room.acts()));
    let waited = room.voice.waited();
    let about = Duration::from_millis(850)..Duration::from_millis(1150);
    assert!(about.contains(&waited), "{waited:?}");
}
#[test]
fn stop_ends_the_request_sooner_than_other_words() {
    let mut room = live(&["Stop."]);
    room.voice.situation(true, None, 0);
    room.hear([speech_for(0.4), quiet(0.5)].concat());
    assert_eq!(
        room.acts(),
        [begun(), vec![Act::Stop, Act::Speaking(false)]].concat()
    );
    assert_eq!(room.state(), State::Live);
}

const SURE: Verdict = Verdict {
    meant: 0.9,
    finished: 0.9,
};
fn judging(texts: &[&'static str], verdict: Option<Verdict>) -> Room {
    let mut room = live(texts);
    let mut options = options(true, false);
    options.judge = true;
    room.voice.configure(options);
    room.verdict = verdict;
    room
}
#[test]
fn the_judge_keeps_what_is_said_to_others_from_the_assistant() {
    let others = Verdict { meant: 0.2, ..SURE };
    let mut room = judging(&["Did you feed the dog?"], Some(others));
    room.hear([speech_for(1.0), quiet(2.0)].concat());
    assert_eq!((room.acts(), room.state()), (vec![], State::Live));
    assert_eq!(room.judged.len(), 1);
    // A wake word and the words for Conch itself need no judge.
    room.texts = vec!["Hey Jarvis, open Mail."];
    room.hear([speech_for(1.0), quiet(2.0)].concat());
    assert!(room.acts().ends_with(&sent("open Mail.")));
    room.texts = vec!["Stop."];
    room.hear([speech_for(0.4), quiet(1.0)].concat());
    assert!(room.acts().contains(&Act::Stop));
    // Without a verdict the assistant has to decide.
    room.verdict = None;
    room.texts = vec!["Reply to her."];
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert!(room.acts().contains(&submit("Reply to her.", true)));
    room.verdict = Some(SURE);
    room.texts = vec!["Reply to him."];
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert!(room.acts().contains(&submit("Reply to him.", false)));
}
#[test]
fn a_yes_or_no_without_a_question_is_judged_like_other_words() {
    for (meant, expected) in [(0.01, None), (0.7, Some(true)), (0.9, Some(false))] {
        for words in ["Send it.", "No."] {
            let mut room = judging(&[words], Some(Verdict { meant, ..SURE }));
            room.hear([speech_for(1.0), quiet(2.0)].concat());
            let found = room.acts().into_iter().find_map(|act| match act {
                Act::Submit { overheard, .. } => Some(overheard),
                _ => None,
            });
            assert_eq!(found, expected, "{words} {meant}");
        }
    }
}
#[test]
fn no_verdict_is_wanted_once_the_judge_is_turned_off() {
    let mut room = judging(&["Open Mail."], None);
    room.silent_judge = true;
    room.hear(speech_for(1.0));
    assert!(room.voice.judging().is_some());
    room.voice.configure(options(true, false));
    assert_eq!(room.voice.judging(), None);
    room.hear(quiet(1.0));
    assert!(room.acts().contains(&submit("Open Mail.", true)));
}
#[test]
fn the_shortcut_sends_nothing_that_the_judge_kept_back() {
    let others = Verdict { meant: 0.1, ..SURE };
    // Nothing was shown yet, so the press begins a request.
    let mut room = judging(&["Send it."], Some(others));
    room.hear(speech_for(1.0));
    room.key(true);
    assert_eq!((room.acts(), room.state()), (begun(), State::Listening));
    // The first words were accepted and shown, and the rest was for someone else.
    let mut room = judging(&["Can you open"], None);
    room.verdict = Some(Verdict {
        finished: 0.3,
        ..SURE
    });
    room.hear(speech_for(0.8));
    room.texts = vec!["Can you open the door for grandma"];
    room.verdict = Some(others);
    room.hear(speech_for(1.0));
    room.key(true);
    room.hear(quiet(0.5));
    let acts = room.acts();
    assert!(!submits(&acts), "{acts:?}");
    assert_eq!(room.state(), State::Live);
}
#[test]
fn each_stretch_of_speech_begins_with_a_new_recognizer() {
    let firsts = |room: &Room| room.jobs.iter().filter(|job| job.first).count();
    let mut room = judging(&["Did you feed the dog?"], None);
    room.silent_judge = true;
    // The judge answers only after the next words were spoken too.
    room.hear([speech_for(1.0), quiet(1.0), speech_for(1.0)].concat());
    assert_eq!(firsts(&room), 1);
    let (number, _) = room.judged[0].clone();
    let acts = room
        .voice
        .judged(number, Some(Verdict { meant: 0.1, ..SURE }));
    room.take(acts);
    room.hear(quiet(0.5));
    assert_eq!(firsts(&room), 2);
    assert!(room.jobs[0].first);
}
#[test]
fn only_words_that_are_surely_for_conch_are_acted_on_early() {
    // After the shortcut and after a wake word all of them are.
    let mut by_hand = room(HAND, &["Open Mail and"]);
    by_hand.press(0.1);
    by_hand.hear(speech_for(1.0));
    assert_eq!(by_hand.voice.sight().early, "Open Mail and");
    let mut woken = live(&["Hey Jarvis, open Mail and"]);
    woken.hear(speech_for(1.0));
    assert_eq!(woken.voice.sight().early, "open Mail and");
    // Without a judge nobody knows whom other words in the room are for.
    let mut overheard = live(&["Open Mail and"]);
    overheard.hear(speech_for(1.0));
    assert_eq!(overheard.voice.sight().words, "Open Mail and");
    assert_eq!(overheard.voice.sight().early, "");
    let mut room = judging(&["Can you open"], None);
    let unfinished = |meant| {
        Some(Verdict {
            meant,
            finished: 0.3,
        })
    };
    room.verdict = unfinished(0.9);
    room.hear(speech_for(0.8));
    assert_eq!(room.voice.sight().early, "Can you open");
    // Words that were accepted lose that with the words that follow.
    room.texts = vec!["Can you open the door for grandma"];
    room.verdict = unfinished(0.1);
    room.hear(speech_for(1.0));
    assert_eq!(room.voice.sight().early, "");
}
#[test]
fn words_that_turn_out_to_be_for_others_release_the_running_request() {
    let mut room = judging(
        &["Can you open"],
        Some(Verdict {
            finished: 0.3,
            ..SURE
        }),
    );
    room.hear(speech_for(0.8));
    assert_eq!(room.acts(), begun());
    room.texts = vec!["Can you open the door for grandma?"];
    room.verdict = Some(Verdict { meant: 0.1, ..SURE });
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert_eq!(
        (room.acts(), room.state()),
        (vec![Act::Speaking(false)], State::Live)
    );
}
#[test]
fn the_judge_decides_when_a_request_is_finished() {
    let time = |finished| {
        let mut room = judging(
            &["Write a note that says"],
            Some(Verdict { finished, ..SURE }),
        );
        room.hear(speech_for(1.0));
        let mut waited = 0;
        while !submits(&room.acts()) {
            room.hear(quiet(0.1));
            waited += 1;
        }
        waited
    };
    assert!(time(0.9) <= 5, "{}", time(0.9));
    assert!((9..=10).contains(&time(0.3)), "{}", time(0.3));
    assert!((24..=27).contains(&time(0.02)), "{}", time(0.02));
    // What follows a pause in an unfinished sentence belongs to it.
    let mut room = judging(&["Write a note that says"], None);
    room.verdict = Some(Verdict {
        finished: 0.02,
        ..SURE
    });
    room.hear([speech_for(1.0), quiet(1.8)].concat());
    room.texts = vec!["Write a note that says hello."];
    room.verdict = Some(SURE);
    room.hear([speech_for(0.6), quiet(1.0)].concat());
    assert!(
        room.acts()
            .ends_with(&sent("Write a note that says hello."))
    );
}
/// Music or typing in the room: 40 ms of sound every 400 ms, too short to count as speech.
fn beats(seconds: f32) -> Vec<f32> {
    let length = (seconds * RATE as f32) as usize;
    let beat = |i: usize| i % (RATE * 2 / 5) < RATE * 4 / 100;
    let level = |i: usize| if beat(i) { 0.04 } else { 0.001 };
    (0..length)
        .map(|i| level(i) * (i as f32 * 0.2).sin())
        .collect()
}
#[test]
fn a_sound_that_goes_on_after_the_request_does_not_keep_it_open() {
    let words = "Open Calculator and work out twelve times seven.";
    let unsure = Verdict {
        finished: 0.23,
        ..SURE
    };
    for verdict in [None, Some(unsure)] {
        // The sound alone has no words.
        let mut room = judging(&[""], verdict);
        room.voice.configure(Options {
            judge: verdict.is_some(),
            ..options(true, false)
        });
        room.hear(beats(3.0));
        room.acts();
        room.texts = vec![
            "Open",
            "Open Calculator and",
            "Open Calculator and work out",
            words,
        ];
        let first = room.jobs.len();
        let speech = speech_for(2.0).into_iter().zip(beats(2.0));
        let speech: Vec<f32> = speech.map(|(voice, room)| voice + room).collect();
        let (mut ticks, mut whole) = (0, None);
        loop {
            let part = (ticks * RATE / 10).min(speech.len())..((ticks + 1) * RATE / 10);
            let audio = speech
                .get(part.start..part.end.min(speech.len()))
                .unwrap_or_default();
            room.hear(if audio.is_empty() {
                beats(0.1)
            } else {
                audio.to_vec()
            });
            ticks += 1;
            // The recognition that heard all of the words.
            if room.jobs.len() >= first + 4 {
                whole.get_or_insert(ticks);
            }
            if submits(&room.acts()) {
                break;
            }
            assert!(ticks < 60, "{verdict:?}: still open");
        }
        // Once the words stopped growing, it takes as long as a silence would, and no longer.
        let waited = ticks - whole.unwrap();
        assert!((9..=10).contains(&waited), "{verdict:?}: {waited}");
    }
}
#[test]
fn what_the_user_says_while_a_slow_recognition_runs_still_belongs_to_the_request() {
    let mut room = room(HAND, &[]);
    room.slow = true;
    room.key(true);
    room.key(false);
    room.hear(
        speech_for(1.0)
            .into_iter()
            .zip(beats(1.0))
            .map(|(a, b)| a + b)
            .collect(),
    );
    room.answer("Open Calculator.");
    room.hear(beats(1.2));
    room.answer("Open Calculator.");
    // The user corrects it while the recognizer still works on what came before.
    room.hear(speech_for(1.0));
    room.answer("Open Calculator.");
    room.answer("Open Calculator. No, open Notes.");
    room.hear(quiet(1.2));
    room.drain("Open Calculator. No, open Notes.");
    let acts = room.acts();
    assert!(
        acts.contains(&submit("Open Calculator. No, open Notes.", false)),
        "{acts:?}"
    );
}
#[test]
fn a_wake_word_alone_over_music_waits_for_the_request() {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut room = room(WAKE, &["Hey Jarvis"]);
        room.hear(
            speech_for(1.0)
                .into_iter()
                .zip(beats(1.0))
                .map(|(a, b)| a + b)
                .collect(),
        );
        room.hear(beats(3.0));
        done.send(submits(&room.acts())).unwrap();
    });
    let sent = finished.recv_timeout(Duration::from_secs(20));
    assert_eq!(sent, Ok(false));
}
#[test]
fn a_slow_judge_is_waited_for_and_its_old_answers_do_not_count() {
    let mut room = judging(&["Reply to her."], None);
    room.silent_judge = true;
    room.hear([speech_for(1.0), quiet(1.5)].concat());
    assert_eq!(room.acts(), []);
    let (number, words) = room.judged[0].clone();
    assert_eq!(words, "Reply to her.");
    assert_eq!(room.voice.judged(number + 1, Some(SURE)), []);
    let acts = room.voice.judged(number, Some(SURE));
    assert_eq!(acts, [begun(), sent("Reply to her.")].concat());
    assert_eq!(room.voice.judged(number, Some(SURE)), []);
}

#[test]
fn a_spoken_yes_never_answers_a_question_and_a_spoken_no_does() {
    let mut room = room(HAND, &["Yes."]);
    let ask = |room: &mut Room, asking| {
        room.voice.situation(true, asking, 0);
        room.key(true);
        room.hear([quiet(0.4), speech_for(0.5), quiet(0.4)].concat());
        room.acts();
        room.key(false);
        room.acts().split_off(1)
    };
    let released = Act::Speaking(false);
    assert_eq!(ask(&mut room, Some(7)), std::slice::from_ref(&released));
    assert!(room.voice.sight().notice.contains("Allow once"));
    assert_eq!(ask(&mut room, None), sent("Yes."));
    room.texts = vec!["No."];
    assert_eq!(ask(&mut room, Some(7)), [Act::Answer(7, false), released]);
}
#[test]
fn a_no_needs_no_wake_word_and_answers_only_the_question_it_followed() {
    for mode in [WAKE, OPEN] {
        let mut room = room(mode, &["No."]);
        if mode == OPEN {
            room = live(&["No."]);
        }
        let mut say_no = |before, after| {
            room.acts();
            room.voice.situation(true, before, 0);
            room.hear([quiet(1.0), speech_for(0.4)].concat());
            room.voice.situation(true, after, 0);
            room.hear(quiet(1.0));
            let refuses = |act: Act| match act {
                Act::Answer(question, false) => Some(question),
                _ => None,
            };
            room.acts().into_iter().find_map(refuses)
        };
        assert_eq!(say_no(Some(7), Some(7)), Some(7));
        assert_eq!(say_no(Some(7), Some(8)), Some(7));
        assert_eq!(say_no(None, Some(8)), None);
    }
}
/// A room where a spoken yes can count, and a request runs.
fn approving(approval: Approval, (keep_open, wake): (bool, bool), text: &'static str) -> Room {
    let mut room = if keep_open {
        live(&[text])
    } else {
        room((keep_open, wake), &[text])
    };
    let acts = room.voice.configure(Options {
        approval,
        ..options(keep_open, wake)
    });
    room.take(acts);
    room.ask(None);
    room.acts();
    room
}
impl Room {
    fn ask(&mut self, question: Option<u64>) {
        let acts = self.voice.situation(true, question, 0);
        self.take(acts);
    }
    fn answers(&mut self) -> Vec<Act> {
        let mut acts = self.acts();
        acts.retain(|act| matches!(act, Act::Answer(..) | Act::Submit { .. }));
        acts
    }
}
#[test]
fn the_setting_decides_which_spoken_yes_allows_an_action() {
    for (approval, words, counts) in [
        (Approval::Click, "Yes.", false),
        (Approval::Click, "Yes, send it.", false),
        (Approval::Phrase, "Yes.", false),
        (Approval::Phrase, "Send it.", false),
        (Approval::Phrase, "Yes, send it.", true),
        (Approval::Yes, "Yes.", true),
        (Approval::Yes, "Yes, send it.", true),
    ] {
        for mode in [HAND, WAKE, OPEN] {
            let mut room = approving(approval, mode, words);
            room.ask(Some(7));
            if mode == HAND && approval == Approval::Click {
                room.key(true);
            }
            room.hear([quiet(0.5), speech_for(0.8), quiet(1.5)].concat());
            let expected = if counts {
                vec![Act::Answer(7, true)]
            } else {
                vec![]
            };
            assert_eq!(room.answers(), expected, "{approval:?} {mode:?} {words}");
        }
    }
}
#[test]
fn a_yes_that_was_on_its_way_when_the_question_came_is_no_answer() {
    for mode in [WAKE, OPEN] {
        // The question came 0.4 seconds after the last sound that Conch has.
        for (before, counts) in [(0.35, false), (0.45, false), (0.8, true)] {
            let mut room = approving(Approval::Yes, mode, "Yes.");
            room.hear(quiet(1.0));
            let acts = room.voice.situation(true, Some(7), 6_400);
            room.take(acts);
            room.hear([quiet(before), speech_for(0.8), quiet(1.5)].concat());
            let allowed = room.answers().contains(&Act::Answer(7, true));
            assert_eq!(allowed, counts, "{mode:?} {before}");
        }
    }
}
#[test]
fn a_yes_during_the_voice_of_conch_is_none_and_a_no_is_one() {
    for mode in [WAKE, OPEN] {
        for (words, when, expected) in [
            ("Yes.", 0.5, None),
            ("Yes.", 1.2, None),
            ("Yes.", 2.4, Some(Act::Answer(7, true))),
            ("No.", 0.5, Some(Act::Answer(7, false))),
        ] {
            let mut room = approving(Approval::Yes, mode, words);
            room.ask(Some(7));
            // Conch speaks for 1.5 seconds. The words begin before, during, or after the end.
            let audio = [quiet(when), speech_for(0.8), quiet(1.5)].concat();
            let (during, after) = audio.split_at(RATE * 3 / 2);
            room.partial = true;
            room.hear(during.to_vec());
            room.partial = false;
            room.hear(after.to_vec());
            let answer = room.answers().into_iter().next();
            assert_eq!(answer, expected, "{mode:?} {words} {when}");
            if words == "Yes." && expected.is_none() {
                let notice = room.voice.sight().notice;
                assert!(notice.contains("start of that"), "{notice}");
            }
        }
    }
}
/// How much sound is on its way: 0.9 seconds.
const WAY: usize = RATE * 9 / 10;
impl Room {
    fn late(&mut self, question: Option<u64>, late: usize) {
        let acts = self.voice.situation(true, question, late);
        self.take(acts);
    }
}
#[test]
fn what_was_said_while_muted_stays_unheard_after_the_mute() {
    for unmute in [
        |room: &mut Room| room.key(true),
        |room: &mut Room| {
            let acts = room.voice.button();
            room.take(acts);
        },
        // Dictation ended.
        |room: &mut Room| room.voice.skip(),
    ] {
        let mut room = approving(Approval::Yes, OPEN, "Yes.");
        room.ask(Some(7));
        room.hear(quiet(1.0));
        let acts = room.voice.mute();
        room.take(acts);
        room.late(Some(7), WAY);
        unmute(&mut room);
        room.acts();
        // It was said before, and comes only now.
        room.hear([speech_for(0.8), quiet(1.6)].concat());
        assert_eq!(room.answers(), []);
    }
    let mut room = approving(Approval::Yes, OPEN, "Yes.");
    room.ask(Some(7));
    room.hear(quiet(1.0));
    let acts = [room.voice.button(), room.voice.button()].concat();
    room.take(acts);
    room.hear([quiet(0.3), speech_for(0.8), quiet(1.5)].concat());
    assert_eq!(room.answers(), [Act::Answer(7, true)]);
}
#[test]
fn a_yes_counts_right_after_what_was_dropped() {
    let mut room = approving(Approval::Yes, OPEN, "Yes.");
    room.hear(quiet(1.0));
    // The question appears as the user unmutes.
    let acts = room.voice.mute();
    room.take(acts);
    room.late(Some(7), WAY);
    let acts = room.voice.button();
    room.take(acts);
    room.late(Some(7), WAY);
    room.hear([speech_for(0.9), quiet(0.4), speech_for(0.8), quiet(1.5)].concat());
    assert_eq!(room.answers(), [Act::Answer(7, true)]);
}
#[test]
fn what_follows_a_request_is_whole_also_when_it_comes_late() {
    let mut room = approving(Approval::Phrase, OPEN, "Okay.");
    room.ask(Some(7));
    room.hear(quiet(1.0));
    room.late(Some(7), RATE * 3 / 10);
    // The request ends 0.9 seconds after its last word, and the next words follow at once.
    room.hear([speech_for(0.5), quiet(1.0), speech_for(0.8), quiet(1.5)].concat());
    let loud = |job: &Job| {
        let frames = frame_energy(&job.audio).into_iter();
        frames.filter(|level| *level > LOUD).count() * FRAME
    };
    let spoken = loud(room.jobs.last().unwrap());
    assert!(spoken > RATE * 7 / 10, "{spoken} samples");
}
#[test]
fn the_rest_of_a_sentence_that_was_called_off_is_no_request() {
    let way = RATE * 3 / 10;
    for (before, late) in [(0.6, 0), (0.6, way), (0.1, way), (0.0, way)] {
        let mut room = live(&["Open Mail."]);
        room.hear([quiet(1.0), speech_for(before)].concat());
        room.late(None, late);
        let acts = room.voice.cancel();
        room.take(acts);
        room.acts();
        room.hear([speech_for(1.2), quiet(1.6)].concat());
        assert!(!submits(&room.acts()), "{before} {late}");
        // The next sentence counts.
        room.hear([speech_for(0.8), quiet(1.6)].concat());
        assert!(submits(&room.acts()), "{before} {late}");
    }
    // A sound that never ends does not close Conch's ears for good.
    let mut room = live(&["Open Mail."]);
    room.hear([quiet(1.0), speech_for(0.6)].concat());
    let acts = room.voice.cancel();
    room.take(acts);
    room.hear([speech_for(8.0), quiet(1.6)].concat());
    assert!(submits(&room.acts()));
}
#[test]
fn a_second_press_waits_for_words_that_are_on_their_way() {
    let press = |sound: Vec<f32>| {
        let mut room = approving(Approval::Yes, OPEN, "Yes.");
        room.ask(Some(7));
        room.hear(quiet(1.0));
        room.late(Some(7), WAY);
        room.key(true);
        room.acts();
        room.hear(sound);
        room.acts()
    };
    let spoken = press([speech_for(0.8), quiet(0.6)].concat());
    assert!(spoken.contains(&Act::Answer(7, true)), "{spoken:?}");
    assert!(!spoken.contains(&Act::Hide), "{spoken:?}");
    // Nothing was said, so the press closes the widget.
    let silent = press(quiet(1.4));
    assert!(silent.contains(&Act::Hide), "{silent:?}");
    assert!(!submits(&silent), "{silent:?}");
}
/// What a recognizer makes of "don't approve it" when Conch lost the "don't".
#[test]
fn a_yes_without_silence_before_it_can_have_lost_a_word() {
    for mode in [WAKE, OPEN] {
        for (pause, counts) in [(0.0, false), (0.15, false), (0.6, true)] {
            // Conch spoke until then, and nothing of that time is left.
            let mut room = approving(Approval::Phrase, mode, "Approve it.");
            room.ask(Some(7));
            room.partial = true;
            room.hear(quiet(1.0));
            room.partial = false;
            room.hear([quiet(pause), speech_for(0.8), quiet(1.6)].concat());
            let allowed = room.answers().contains(&Act::Answer(7, true));
            assert_eq!(allowed, counts, "{mode:?} after its voice, {pause}");
            if !counts {
                let notice = room.voice.sight().notice;
                assert!(notice.contains("start of that"), "{notice}");
            }
        }
    }
    for (pause, counts) in [(0.0, false), (0.15, false), (0.6, true)] {
        // The user unmutes, and what was on its way is dropped.
        let mut room = approving(Approval::Phrase, OPEN, "Approve it.");
        room.ask(Some(7));
        room.hear(quiet(1.0));
        let acts = room.voice.mute();
        room.take(acts);
        room.late(Some(7), WAY);
        let acts = room.voice.button();
        room.take(acts);
        room.late(Some(7), 0);
        room.hear([quiet(0.9 + pause), speech_for(0.8), quiet(1.6)].concat());
        let allowed = room.answers().contains(&Act::Answer(7, true));
        assert_eq!(allowed, counts, "after the mute, {pause}");
    }
}
#[test]
fn a_yes_right_after_the_microphone_opened_can_have_lost_a_word() {
    for (pause, counts) in [(0.1, false), (0.6, true)] {
        let mut room = approving(Approval::Phrase, HAND, "Approve it.");
        // The microphone opens for the question, while someone speaks.
        room.ask(Some(7));
        room.hear([quiet(pause), speech_for(0.8), quiet(1.6)].concat());
        let allowed = room.answers().contains(&Act::Answer(7, true));
        assert_eq!(allowed, counts, "{pause}");
    }
}
#[test]
fn a_sentence_that_began_right_before_esc_is_called_off_too() {
    let mut room = live(&["Open Mail."]);
    room.hear(quiet(1.0));
    room.late(None, RATE / 25);
    let acts = room.voice.cancel();
    room.take(acts);
    room.acts();
    room.hear([speech_for(1.2), quiet(1.6)].concat());
    assert!(!submits(&room.acts()));
    // A click of the keyboard is no sentence.
    let mut room = live(&["Open Mail."]);
    room.hear(quiet(1.0));
    room.late(None, RATE / 25);
    let acts = room.voice.cancel();
    room.take(acts);
    room.acts();
    room.hear([speech_for(0.04), quiet(0.1), speech_for(1.2), quiet(1.6)].concat());
    assert!(submits(&room.acts()));
}
#[test]
fn a_second_press_waits_for_a_word_of_which_little_came() {
    let mut room = approving(Approval::Yes, OPEN, "No.");
    room.ask(Some(7));
    room.hear([quiet(1.0), speech_for(0.06)].concat());
    room.late(Some(7), RATE * 14 / 100);
    room.key(true);
    room.hear([speech_for(0.14), quiet(0.6)].concat());
    let acts = room.acts();
    assert!(acts.contains(&Act::Answer(7, false)), "{acts:?}");
    assert!(!acts.contains(&Act::Hide), "{acts:?}");
}
#[test]
fn a_released_shortcut_waits_for_the_sound_that_is_on_its_way() {
    let mut room = approving(Approval::Yes, WAKE, "Yes, don't.");
    room.ask(Some(7));
    room.hear(quiet(1.0));
    room.key(true);
    room.hear([quiet(0.3), speech_for(0.5)].concat());
    room.late(Some(7), WAY);
    room.key(false);
    room.hear([speech_for(0.8), quiet(0.6)].concat());
    assert!(room.length() > 1.25, "{} seconds", room.length());
}
#[test]
fn a_short_pause_inside_a_yes_does_not_split_it() {
    let mut room = approving(Approval::Phrase, WAKE, "Yes, send it.");
    room.ask(Some(7));
    room.hear([quiet(0.5), speech_for(0.4), quiet(0.5)].concat());
    assert_eq!(room.jobs.len(), 0);
    room.hear([speech_for(0.5), quiet(1.0)].concat());
    assert_eq!(room.answers(), [Act::Answer(7, true)]);
    assert!(room.length() > 1.3, "{}", room.length());
}
#[test]
fn the_microphone_opens_for_the_answer_and_closes_after_the_question() {
    let mut room = approving(Approval::Yes, HAND, "So I said to him.");
    assert_eq!(room.voice.sight().yes, "");
    room.ask(Some(7));
    assert_eq!(room.acts(), [Act::Microphone(true)]);
    assert_eq!(room.voice.sight().yes, "yes");
    // Other talk is no answer and no request.
    room.hear([quiet(0.5), speech_for(1.0), quiet(1.5)].concat());
    assert_eq!(room.acts(), []);
    room.ask(None);
    assert_eq!(room.acts(), [Act::Microphone(false)]);
    assert_eq!(room.state(), State::Off);
    assert_eq!(room.voice.sight().yes, "");

    let mut room = approving(Approval::Click, HAND, "Yes.");
    room.ask(Some(7));
    assert_eq!(room.acts(), []);
}
#[test]
fn the_microphone_stays_off_for_a_question_once_the_widget_was_closed() {
    let mut room = approving(Approval::Yes, HAND, "Yes.");
    room.ask(Some(7));
    room.acts();
    let acts = room.voice.hidden();
    room.take(acts);
    assert_eq!(room.acts(), [Act::Microphone(false)]);
    room.ask(Some(7));
    assert_eq!(room.acts(), []);
    room.ask(Some(8));
    assert_eq!(room.acts(), [Act::Microphone(true)]);

    let mut room = approving(Approval::Yes, WAKE, "Yes.");
    room.ask(Some(7));
    let acts = room.voice.hidden();
    room.take(acts);
    room.hear([quiet(0.5), speech_for(0.5), quiet(1.5)].concat());
    assert_eq!(room.answers(), []);
}
#[test]
fn a_yes_counts_only_for_the_question_it_followed() {
    for mode in [HAND, WAKE, OPEN] {
        let mut room = approving(Approval::Yes, mode, "Yes.");
        if mode != HAND {
            room.hear([quiet(0.5), speech_for(0.4)].concat());
            room.ask(Some(7));
            room.hear(quiet(1.5));
            assert_eq!(
                room.answers()
                    .iter()
                    .filter(|a| matches!(a, Act::Answer(..)))
                    .count(),
                0,
                "{mode:?}"
            );
        }
        room.ask(Some(7));
        room.hear([quiet(0.5), speech_for(0.4)].concat());
        room.ask(Some(8));
        room.hear(quiet(1.5));
        assert_eq!(room.answers(), [Act::Answer(7, true)], "{mode:?}");
    }
}
/// What is said before a question appeared answers something else, however late Conch gets to it.
#[test]
fn a_yes_from_before_the_question_never_counts_however_slow_the_recognizer_is() {
    for mode in [WAKE, OPEN] {
        let mut room = approving(Approval::Phrase, mode, "");
        room.slow = true;
        room.hear([quiet(0.5), speech_for(1.0), quiet(1.2)].concat());
        // Said while the recognizer still works on the first words.
        room.hear([speech_for(0.8), quiet(1.2)].concat());
        room.ask(Some(7));
        room.answer("Nice weather.");
        room.hear(quiet(1.5));
        room.drain("Yes, approve it.");
        let acts = room.answers();
        let yes = acts.contains(&Act::Answer(7, true));
        assert!(!yes, "{mode:?}: {acts:?}");
        // One that is said now still does.
        room.hear([quiet(0.5), speech_for(0.8), quiet(1.5)].concat());
        room.drain("Yes, approve it.");
        assert_eq!(room.answers(), [Act::Answer(7, true)], "{mode:?}");
    }
}
/// A quiet answer to something else keeps its time when louder talk follows.
#[test]
fn a_quiet_yes_from_before_the_question_is_not_dated_to_louder_talk_after_it() {
    let quieter = |seconds| -> Vec<f32> { speech_for(seconds).iter().map(|s| s * 0.14).collect() };
    for mode in [WAKE, OPEN] {
        let mut room = approving(Approval::Phrase, mode, "");
        room.slow = true;
        room.hear([quiet(0.5), quieter(0.9), quiet(1.2)].concat());
        assert_eq!(room.jobs.len(), 1, "{mode:?}");
        room.ask(Some(7));
        // A noisy room hides the quiet words afterwards.
        let noise: Vec<f32> = speech_for(11.0).iter().map(|s| s * 0.7).collect();
        room.hear([quiet(0.3), noise].concat());
        room.drain("Yes, approve it.");
        let acts = room.answers();
        assert!(!acts.contains(&Act::Answer(7, true)), "{mode:?}");
    }
}
/// Nobody answers a question sooner than they can have read it.
#[test]
fn a_yes_that_begins_as_the_question_appears_is_none() {
    for mode in [WAKE, OPEN] {
        let mut room = approving(Approval::Yes, mode, "Yes.");
        room.hear(quiet(1.0));
        room.ask(Some(7));
        room.hear([speech_for(0.5), quiet(1.5)].concat());
        let acts = room.answers();
        // Sent as a request, it would begin the task again and bring the same question.
        assert_eq!(acts, [], "{mode:?}");
        let notice = room.voice.sight().notice;
        assert!(notice.contains("Say it again"), "{notice}");
    }
}
#[test]
fn words_for_the_microphone_work_while_it_is_on_only_for_an_answer() {
    for (words, hides, stops) in [
        ("Mute.", false, false),
        ("Stop listening.", false, false),
        ("Close.", true, false),
        ("Mute and stop.", false, true),
    ] {
        let mut room = approving(Approval::Yes, HAND, words);
        room.ask(Some(7));
        room.acts();
        room.hear([quiet(0.5), speech_for(0.6), quiet(1.5)].concat());
        let acts = room.acts();
        assert!(acts.contains(&Act::Microphone(false)), "{words}: {acts:?}");
        assert_eq!(acts.contains(&Act::Hide), hides, "{words}");
        assert_eq!(acts.contains(&Act::Stop), stops, "{words}");
        // It does not come back for the same question.
        room.ask(Some(7));
        assert_eq!((room.acts(), room.state()), (vec![], State::Off), "{words}");
    }
    // The same after the shortcut.
    let mut room = approving(Approval::Yes, HAND, "Mute.");
    room.ask(Some(7));
    room.press(0.1);
    room.hear([quiet(0.5), speech_for(0.6), quiet(1.5)].concat());
    assert_eq!(room.state(), State::Off);
}
#[test]
fn an_unclear_yes_is_no_new_request_and_says_what_was_heard() {
    for mode in [WAKE, OPEN] {
        let mut room = approving(Approval::Phrase, mode, "Yes, a privilege.");
        room.ask(Some(7));
        room.hear([quiet(0.5), speech_for(0.8), quiet(1.5)].concat());
        assert_eq!(room.answers(), [], "{mode:?}");
        let notice = room.voice.sight().notice;
        assert!(
            notice.starts_with("Heard \"Yes, a privilege\". "),
            "{notice}"
        );
        assert!(notice.contains("yes, approve it"), "{notice}");
        room.ask(None);
        assert_eq!(room.voice.sight().notice, "");
    }
    // A correction is one, also when it starts with a yes.
    let mut room = approving(Approval::Phrase, OPEN, "Yes, but write it to Noah.");
    room.ask(Some(7));
    room.hear([quiet(0.5), speech_for(1.2), quiet(1.5)].concat());
    assert_eq!(room.answers(), [submit("Yes, but write it to Noah.", true)]);
}
/// The user repeats an answer that seems to have no effect, so it should have one soon.
#[test]
fn a_clear_yes_counts_before_the_silence_that_ends_a_request() {
    let mut room = approving(Approval::Phrase, OPEN, "Yes, approve it.");
    room.ask(Some(7));
    room.hear([quiet(0.5), speech_for(0.9), quiet(0.5)].concat());
    assert_eq!(room.answers(), [Act::Answer(7, true)]);
}
#[test]
fn a_noise_before_the_question_does_not_cost_the_answer() {
    let mut room = approving(Approval::Yes, OPEN, "");
    room.hear([quiet(0.5), speech_for(0.3), quiet(0.5)].concat());
    room.ask(Some(7));
    room.texts = vec!["Yes."];
    room.hear([quiet(0.3), speech_for(0.5), quiet(1.2)].concat());
    assert_eq!(room.answers(), [Act::Answer(7, true)]);
}
#[test]
fn words_that_the_assistant_ignored_show_for_a_while() {
    let mut room = live(&["Over there."]);
    room.voice.ignored("did you feed the cat");
    let notice = room.voice.sight().notice;
    assert!(notice.contains("did you feed the cat"), "{notice}");
    room.hear(quiet(3.0));
    assert_eq!(room.voice.sight().notice, notice);
    room.hear(quiet(5.0));
    assert_eq!(room.voice.sight().notice, "");
    room.voice.ignored(&"long ".repeat(60));
    assert!(room.voice.sight().notice.chars().count() < 130);
}
#[test]
fn a_muted_microphone_hears_no_yes() {
    let mut room = approving(Approval::Yes, OPEN, "Yes.");
    let acts = room.voice.mute();
    room.take(acts);
    room.ask(Some(7));
    assert_eq!(room.voice.sight().yes, "");
    room.hear([quiet(0.5), speech_for(0.5), quiet(1.5)].concat());
    assert_eq!(room.answers(), []);
}
#[test]
fn a_yes_that_is_not_enough_tells_what_is() {
    let mut room = approving(Approval::Phrase, WAKE, "Yes.");
    room.ask(Some(7));
    assert_eq!(room.voice.sight().yes, "yes, approve it");
    room.hear([quiet(0.5), speech_for(0.5), quiet(1.5)].concat());
    assert!(room.voice.sight().notice.contains("yes, approve it"));
    room.ask(None);
    assert_eq!(room.voice.sight().notice, "");
}
#[test]
fn a_slow_recognizer_adds_nothing_that_was_said_after_the_request() {
    let mut room = room(WAKE, &[]);
    room.slow = true;
    room.acts();
    room.hear([quiet(1.0), speech_for(1.0), quiet(1.2)].concat());
    assert_eq!(room.jobs.len(), 1);
    // Somebody else talks while the recognizer still works.
    room.hear([speech_for(3.0), quiet(0.2)].concat());
    assert_eq!(room.jobs.len(), 1);
    room.answer("Hey Jarvis, open Mail.");
    assert_eq!(room.acts(), begun());
    assert!(
        !room.jobs[1].wake && room.length() < 2.3,
        "{}",
        room.length()
    );
    room.hear(speech_for(1.0));
    room.answer("Hey Jarvis, open Mail.");
    assert_eq!(room.acts(), sent("open Mail."));
}
#[test]
fn a_slow_recognizer_still_lets_the_request_follow_the_wake_word_alone() {
    let mut room = room(WAKE, &[]);
    room.slow = true;
    room.acts();
    room.hear([quiet(1.0), speech_for(0.8), quiet(1.2)].concat());
    room.hear([speech_for(1.0), quiet(1.2), speech_for(2.0)].concat());
    room.answer("Hey Jarvis.");
    assert!(room.length() < 2.2, "{}", room.length());
    room.answer("Hey Jarvis.");
    // Now with the words after the pause, and without those after the next one.
    assert!((2.8..4.4).contains(&room.length()), "{}", room.length());
    room.answer("Hey Jarvis. Open Mail.");
    assert!(room.acts().ends_with(&sent("Open Mail.")));
}
#[test]
fn what_is_said_while_the_recognizer_works_is_checked_afterwards() {
    let mut room = room(WAKE, &[]);
    room.slow = true;
    room.acts();
    room.hear([quiet(1.0), speech_for(1.0), quiet(0.5)].concat());
    room.hear([speech_for(1.0), quiet(1.5), speech_for(1.0)].concat());
    assert_eq!(room.jobs.len(), 1);
    room.answer("Nice weather.");
    assert!(
        room.jobs[1].wake && room.length() < 1.8,
        "{}",
        room.length()
    );
    room.answer("Hey Jarvis, open Mail.");
    assert_eq!(room.acts(), begun());
    // The sentence after the request is checked for a wake word again.
    room.answer("Hey Jarvis, open Mail.");
    assert_eq!(room.acts(), sent("open Mail."));
    room.hear(quiet(1.0));
    assert!(room.jobs[3].wake);
    room.answer("Hey Jarvis, open Notes.");
    assert_eq!(room.acts(), begun());
}
#[test]
fn the_wake_word_is_kept_until_the_recognizer_has_answered() {
    let mut room = room(WAKE, &[]);
    room.slow = true;
    room.acts();
    room.hear([quiet(1.0), speech_for(15.0)].concat());
    room.answer("Hey Jarvis, write that");
    assert!(room.length() > 15.0, "{}", room.length());
    // A recognizer that never answers does not fill the memory.
    let mut room = self::room(WAKE, &[]);
    room.slow = true;
    room.hear([quiet(1.0), speech_for(100.0)].concat());
    let Mind::Waiting(air) = &room.voice.mind else {
        panic!("not waiting");
    };
    assert!(air.heard.audio.len() <= BEHIND);
    room.answer("Nice weather.");
    assert_eq!(room.state(), State::Waiting);
}
#[test]
fn speech_without_an_end_is_dropped_and_says_so() {
    // Its words keep coming, after the wake word where there is one.
    let words = |first: &str| -> Vec<&'static str> {
        let more = (0..1000).map(|n| format!("and so on {n}"));
        let words = std::iter::once(format!("{first}and so on")).chain(more);
        words.map(|text| &*text.leak()).collect()
    };
    for mode in [HAND, WAKE, OPEN] {
        let mut room = room(mode, &words("Hey Jarvis, "));
        if mode == OPEN {
            room = live(&words(""));
        } else if mode == HAND {
            room.key(true);
        }
        room.hear(speech_for(3.0 + LONGEST as f32 / RATE as f32));
        let acts = room.acts();
        assert!(acts.contains(&Act::Speaking(false)), "{mode:?}");
        assert!(!submits(&acts), "{mode:?}");
        // With an open microphone it is most likely a video.
        let said = room.voice.sight().notice.contains("too long");
        assert_eq!(said, mode != OPEN);
    }
}
#[test]
fn another_microphone_keeps_the_mute_and_restarts_only_one_that_stays_on() {
    let restart = [Act::Microphone(false), Act::Microphone(true)];
    let mut room = room(WAKE, &["Hey Jarvis, open"]);
    assert_eq!(room.voice.reopen(), restart);
    room.hear([quiet(1.0), speech_for(1.4)].concat());
    let acts = room.voice.reopen();
    assert_eq!(acts[0], Act::Speaking(false));
    assert_eq!(acts[1..], restart);
    let mut room = live(&[]);
    room.voice.button();
    assert_eq!(room.voice.reopen(), restart);
    assert_eq!(room.state(), State::Muted);
    // A request that is being spoken goes on with the microphone that hears it.
    let mut room = self::room(HAND, &[]);
    assert_eq!(room.voice.reopen(), []);
    room.key(true);
    assert_eq!(room.voice.reopen(), []);
    assert_eq!(room.state(), State::Listening);
}
#[test]
fn changed_settings_move_the_microphone_and_drop_what_is_said() {
    let mut room = room(WAKE, &["Hey Jarvis, open"]);
    room.hear([quiet(1.0), speech_for(1.4)].concat());
    let acts = room.voice.configure(options(false, false));
    assert_eq!(acts, [Act::Speaking(false), Act::Microphone(false)]);
    assert_eq!(room.state(), State::Off);
    assert_eq!(room.voice.configure(options(false, false)), []);
    let acts = room.voice.configure(options(false, true));
    assert_eq!(acts, [Act::Microphone(true)]);
    assert_eq!(room.voice.quit(), [Act::Microphone(false)]);
    assert_eq!(room.voice.quit(), []);
    let mut room = live(&[]);
    room.voice.button();
    assert_eq!(room.voice.configure(options(false, true)), []);
    assert_eq!(room.state(), State::Waiting);
}
#[test]
fn a_result_for_speech_that_was_cancelled_does_not_count() {
    let mut room = room(HAND, &[]);
    room.slow = true;
    room.key(true);
    room.hear(speech_for(0.8));
    let number = room.jobs[0].number;
    let text = || Ok("Open Mail".to_string().into());
    let released = [Act::Speaking(false), Act::Microphone(false)];
    assert_eq!(room.voice.cancel(), released);
    assert_eq!(room.voice.cancel(), []);
    assert_eq!(room.voice.recognized(number, text()), []);
    room.key(true);
    assert_eq!(room.voice.recognized(number, text()), []);
    assert_eq!(room.voice.sight().words, "");
}
