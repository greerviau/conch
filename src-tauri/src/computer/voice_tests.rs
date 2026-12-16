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
}
fn options(mode: Listening) -> Options {
    Options {
        mode,
        phrases: vec![Phrase::new("Hey Jarvis").unwrap()],
        sensitivity: Sensitivity::Balanced,
        follow_up: true,
        wake: "Hey Jarvis".into(),
    }
}
fn room(mode: Listening, texts: &[&'static str]) -> Room {
    let mut room = Room {
        voice: Voice::default(),
        now: Instant::now(),
        acts: vec![],
        texts: texts.to_vec(),
        jobs: vec![],
    };
    let acts = room.voice.configure(options(mode));
    room.take(acts);
    room
}
impl Room {
    fn take(&mut self, acts: Vec<Act>) {
        for act in acts {
            let Act::Recognize(job) = act else {
                let stops = act == Act::Microphone(false);
                self.acts.push(act);
                // The microphone stops after its last audio.
                if stops {
                    let acts = self.voice.closed(None);
                    self.take(acts);
                }
                continue;
            };
            let text = if self.texts.len() > 1 {
                self.texts.remove(0)
            } else {
                self.texts.first().copied().unwrap_or_default()
            };
            let number = job.number;
            self.jobs.push(job);
            let acts = self.voice.recognized(number, Ok(text.into()));
            self.take(acts);
        }
    }
    fn hear(&mut self, audio: Vec<f32>) {
        for part in audio.chunks(RATE / 10) {
            self.now += Duration::from_millis(100);
            let acts = [self.voice.feed(part), self.voice.tick(self.now)].concat();
            self.take(acts);
        }
    }
    fn key(&mut self, down: bool) {
        let acts = self.voice.key(down, self.now);
        self.take(acts);
    }
    /// What happened since the last call.
    fn acts(&mut self) -> Vec<Act> {
        std::mem::take(&mut self.acts)
    }
    fn state(&self) -> State {
        self.voice.sight().state
    }
}
fn submit(text: &str) -> Act {
    Act::Submit(text.into())
}

#[test]
fn holding_the_shortcut_sends_what_was_said() {
    let mut room = room(Listening::PushToTalk, &["Open", "Open Mail."]);
    room.key(true);
    assert_eq!(room.acts(), [Act::Microphone(true)]);
    assert_eq!(room.state(), State::Off);
    room.hear([quiet(0.5), speech_for(0.8)].concat());
    assert_eq!(room.acts(), [Act::Reveal, Act::Speaking(true)]);
    assert_eq!(room.state(), State::Listening);
    assert_eq!(room.voice.sight().words, "Open");
    room.hear([speech_for(0.6), quiet(0.2)].concat());
    room.key(false);
    let acts = room.acts();
    assert_eq!(acts.first(), Some(&Act::Microphone(false)));
    assert!(acts.contains(&Act::Speaking(false)));
    assert_eq!(acts.last(), Some(&submit("Open Mail.")));
    assert_eq!(room.state(), State::Off);
}
#[test]
fn a_short_press_opens_the_widget_for_typing_and_hears_nothing() {
    let mut room = room(Listening::PushToTalk, &["Mail"]);
    room.key(true);
    room.hear(quiet(0.2));
    room.key(false);
    assert_eq!(
        room.acts(),
        [Act::Microphone(true), Act::Microphone(false), Act::Widget]
    );
    assert!(room.jobs.is_empty());
}
#[test]
fn text_that_already_covers_the_speech_is_used_without_another_recognition() {
    let mut room = room(Listening::PushToTalk, &["Open Mail."]);
    room.key(true);
    room.hear([quiet(0.4), speech_for(0.4), quiet(0.6)].concat());
    assert_eq!(room.jobs.len(), 1);
    room.key(false);
    assert_eq!(room.jobs.len(), 1);
    assert_eq!(room.acts().last(), Some(&submit("Open Mail.")));
}
#[test]
fn audio_that_arrives_after_the_release_still_counts() {
    let mut voice = Voice::default();
    voice.configure(options(Listening::Toggle));
    voice.button();
    for part in [quiet(0.4), speech_for(0.4)].concat().chunks(1600) {
        voice.feed(part);
    }
    assert_eq!(voice.button(), [Act::Microphone(false)]);
    assert_eq!(voice.sight().state, State::Finishing);
    voice.feed(&speech_for(0.1));
    let acts = voice.closed(None);
    let [Act::Recognize(job)] = &acts[..] else {
        panic!("{acts:?}");
    };
    assert_eq!(job.audio.len(), (0.9 * RATE as f32) as usize);
    let acts = voice.recognized(job.number, Ok("Open Mail".into()));
    assert_eq!(acts.last(), Some(&submit("Open Mail")));
}
#[test]
fn a_long_request_is_put_together_from_its_parts() {
    let mut room = room(Listening::Toggle, &[""]);
    room.key(true);
    room.texts = vec!["One."];
    room.hear([quiet(0.4), speech_for(9.0), quiet(1.2)].concat());
    room.texts = vec!["Two."];
    room.hear([speech_for(1.0), quiet(0.4)].concat());
    assert_eq!(room.voice.sight().words, "One. Two.");
    room.key(true);
    assert_eq!(room.acts().last(), Some(&submit("One. Two.")));
    // The second part was recognized without the first.
    assert!(room.jobs.last().unwrap().audio.len() < 5 * RATE);
}
#[test]
fn silence_sends_nothing_and_says_so() {
    let mut room = room(Listening::Toggle, &["Thank you."]);
    room.key(true);
    room.hear(quiet(1.0));
    room.key(true);
    assert!(room.jobs.is_empty());
    assert!(!room.acts().iter().any(|act| matches!(act, Act::Submit(_))));
    assert_eq!(
        room.voice.sight().notice,
        "Conch heard no words. Try again."
    );
    room.key(true);
    assert_eq!(room.voice.sight().notice, "");
}
#[test]
fn a_failure_is_shown_and_lets_the_running_request_go_on() {
    let mut voice = Voice::default();
    voice.configure(options(Listening::Toggle));
    voice.button();
    let mut acts = vec![];
    for part in [quiet(0.4), speech_for(0.8)].concat().chunks(1600) {
        acts.extend(voice.feed(part));
    }
    let Some(Act::Recognize(job)) = acts.pop() else {
        panic!("nothing was recognized");
    };
    let acts = voice.recognized(job.number, Err("Download a model".into()));
    assert_eq!(acts, [Act::Speaking(false), Act::Microphone(false)]);
    assert_eq!(voice.sight().notice, "Download a model");
    voice.button();
    let acts = voice.closed(Some("No microphone".into()));
    assert_eq!(acts, [Act::Speaking(false), Act::Reveal]);
    assert_eq!(voice.sight().state, State::Off);
    assert_eq!(voice.sight().notice, "No microphone");
}

#[test]
fn an_open_microphone_sends_nothing_without_the_wake_word() {
    let mut room = room(Listening::OpenMic, &["Did you see the game? Open Mail."]);
    assert_eq!(room.acts(), [Act::Microphone(true)]);
    room.hear([quiet(1.0), speech_for(6.0), quiet(1.5)].concat());
    room.hear([speech_for(0.5), quiet(1.5)].concat());
    assert_eq!(room.acts(), []);
    assert_eq!(room.state(), State::Waiting);
    assert!(room.jobs.iter().all(|job| job.wake));
    // Three looks at the long stretch and one at the short one.
    assert_eq!(room.jobs.len(), 4);
}
#[test]
fn a_request_after_the_wake_word_is_sent_when_the_user_is_silent() {
    let texts = ["Hey Jarvis", "Hey Jarvis, open", "Hey, Jervis. Open Mail."];
    let mut room = room(Listening::OpenMic, &texts);
    room.acts();
    room.hear([quiet(1.0), speech_for(1.4)].concat());
    assert_eq!(room.acts(), [Act::Reveal, Act::Speaking(true)]);
    assert_eq!(room.voice.sight().words, "open");
    room.hear([speech_for(0.6), quiet(0.6)].concat());
    assert_eq!(room.acts(), []);
    room.hear(quiet(0.4));
    assert_eq!(room.acts(), [Act::Speaking(false), submit("Open Mail.")]);
    assert_eq!(room.state(), State::Waiting);
    // The request holds the audio from the start of the wake word.
    assert!(room.jobs.last().unwrap().audio.len() > 2 * RATE);
}
#[test]
fn after_the_wake_word_alone_conch_waits_for_the_request() {
    let mut room = room(Listening::OpenMic, &["Hey Jarvis."]);
    room.acts();
    room.hear([quiet(1.0), speech_for(0.8), quiet(3.0)].concat());
    assert_eq!(room.acts(), [Act::Reveal, Act::Speaking(true)]);
    assert_eq!(room.state(), State::Listening);
    room.texts = vec!["Hey Jarvis. Open Mail."];
    room.hear([speech_for(0.8), quiet(1.0)].concat());
    assert_eq!(room.acts(), [Act::Speaking(false), submit("Open Mail.")]);

    room.texts = vec!["Hey Jarvis."];
    room.hear([speech_for(0.8), quiet(6.0)].concat());
    assert_eq!(
        room.acts(),
        [Act::Reveal, Act::Speaking(true), Act::Speaking(false)]
    );
    assert_eq!(room.state(), State::Waiting);
}
#[test]
fn stop_and_mute_work_without_the_wake_word_only_while_a_request_runs() {
    let mut room = room(Listening::OpenMic, &["Stop."]);
    room.acts();
    room.hear([quiet(1.0), speech_for(0.4), quiet(1.0)].concat());
    assert_eq!(room.acts(), []);
    room.voice.situation(true, false);
    room.hear([speech_for(0.4), quiet(1.0)].concat());
    assert_eq!(room.acts(), [Act::Stop]);
    room.texts = vec!["Stop by the store on the way."];
    room.hear([speech_for(1.0), quiet(1.0)].concat());
    assert_eq!(room.acts(), []);
    room.texts = vec!["Mute."];
    room.hear([speech_for(0.4), quiet(1.0)].concat());
    assert_eq!(room.acts(), [Act::Microphone(false)]);
    assert_eq!(room.state(), State::Muted);
}
#[test]
fn a_muted_microphone_hears_nothing_until_the_user_turns_it_on() {
    let mut room = room(Listening::OpenMic, &["Hey Jarvis, mute."]);
    room.hear([quiet(1.0), speech_for(1.0), quiet(1.0)].concat());
    assert_eq!(room.state(), State::Muted);
    let jobs = room.jobs.len();
    room.acts();
    room.hear([speech_for(2.0), quiet(1.0)].concat());
    assert_eq!((room.acts(), room.jobs.len()), (vec![], jobs));
    let acts = room.voice.button();
    assert_eq!(acts, [Act::Microphone(true)]);
    assert_eq!(room.state(), State::Waiting);
    let acts = room.voice.button();
    assert_eq!(acts, [Act::Microphone(false)]);
    assert_eq!(room.state(), State::Muted);
}
#[test]
fn a_request_can_follow_an_answer_without_the_wake_word_for_ten_seconds() {
    let mut room = room(Listening::OpenMic, &["Reply to her."]);
    room.acts();
    room.voice.answered();
    assert_eq!(room.state(), State::FollowUp);
    // A noise is no request yet, so the answer stays in sight.
    room.hear([quiet(4.0), speech_for(0.3)].concat());
    assert_eq!(room.state(), State::FollowUp);
    room.hear([speech_for(0.5), quiet(0.4)].concat());
    assert_eq!(room.state(), State::Listening);
    room.hear(quiet(0.6));
    assert_eq!(
        room.acts(),
        [
            Act::Reveal,
            Act::Speaking(true),
            Act::Speaking(false),
            submit("Reply to her.")
        ]
    );
    room.voice.answered();
    room.hear(quiet(10.1));
    assert_eq!((room.acts(), room.state()), (vec![], State::Waiting));
    room.texts = vec!["Thank you."];
    room.voice.answered();
    room.hear([quiet(1.0), speech_for(0.8), quiet(1.0)].concat());
    assert!(!room.acts().iter().any(|act| matches!(act, Act::Submit(_))));

    let mut strict = options(Listening::OpenMic);
    strict.follow_up = false;
    room.voice.configure(strict);
    room.voice.answered();
    assert_eq!(room.state(), State::Waiting);
}
#[test]
fn a_spoken_yes_never_answers_a_question_and_a_spoken_no_does() {
    let mut room = room(Listening::Toggle, &["Yes."]);
    let ask = |room: &mut Room, asking| {
        room.voice.situation(true, asking);
        room.acts();
        room.key(true);
        room.hear([quiet(0.4), speech_for(0.5), quiet(0.4)].concat());
        room.key(true);
        room.acts().split_off(5)
    };
    assert_eq!(ask(&mut room, true), []);
    assert!(room.voice.sight().notice.contains("Allow once"));
    assert_eq!(ask(&mut room, false), [submit("Yes.")]);
    room.texts = vec!["No."];
    assert_eq!(ask(&mut room, true), [Act::Refuse]);
}
#[test]
fn changing_the_mode_ends_what_is_said_and_moves_the_microphone() {
    let mut room = room(Listening::OpenMic, &["Hey Jarvis, open"]);
    room.hear([quiet(1.0), speech_for(1.4)].concat());
    room.acts();
    let acts = room.voice.configure(options(Listening::PushToTalk));
    assert_eq!(acts, [Act::Speaking(false), Act::Microphone(false)]);
    assert_eq!(room.state(), State::Off);
    assert_eq!(room.voice.configure(options(Listening::PushToTalk)), []);
    let acts = room.voice.configure(options(Listening::OpenMic));
    assert_eq!(acts, [Act::Microphone(true)]);
    assert_eq!(room.voice.quit(), [Act::Microphone(false)]);
    assert_eq!(room.voice.quit(), []);
    let acts = room.voice.configure(options(Listening::OpenMic));
    assert_eq!(acts, [Act::Microphone(true)]);
}
#[test]
fn a_result_for_speech_that_was_cancelled_does_not_count() {
    let mut voice = Voice::default();
    voice.configure(options(Listening::Toggle));
    voice.button();
    let mut acts = vec![];
    for part in [quiet(0.4), speech_for(0.8)].concat().chunks(1600) {
        acts.extend(voice.feed(part));
    }
    let Some(Act::Recognize(job)) = acts.pop() else {
        panic!("nothing was recognized");
    };
    assert_eq!(
        voice.cancel(),
        [Act::Speaking(false), Act::Microphone(false)]
    );
    assert_eq!(voice.recognized(job.number, Ok("Open Mail".into())), []);
    voice.button();
    assert_eq!(voice.recognized(job.number, Ok("Open Mail".into())), []);
    assert_eq!(voice.sight().words, "");
}
