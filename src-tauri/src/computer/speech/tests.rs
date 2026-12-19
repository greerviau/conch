use super::*;
use std::time::Instant;

#[test]
fn an_answer_is_spoken_without_its_formatting() {
    let spoken = |text| plain(text);
    assert_eq!(
        spoken("**Two** events:\n- `Lunch` at 12\n- Review"),
        "Two events: Lunch at 12. Review"
    );
    assert_eq!(
        spoken("See https://www.example.com/a/b?c=1 now \u{1f600}"),
        "See example.com now"
    );
    assert_eq!(
        spoken("Maya\u{2019}s file_name \u{2192} done"),
        "Maya's file name done"
    );
    assert_eq!(spoken(" \n*** "), "");
    let long = plain(&"One more word here. ".repeat(200));
    assert!(
        long.chars().count() <= LONGEST && long.ends_with("here."),
        "{long}"
    );
}
#[test]
fn text_is_cut_at_sentences_and_nothing_is_lost() {
    assert_eq!(
        parts("The total is 2.5 million. Maya wrote to you about it! Is that right?"),
        [
            "The total is 2.5 million.",
            "Maya wrote to you about it!",
            "Is that right?"
        ]
    );
    assert_eq!(parts("Done it for you. Ok."), ["Done it for you. Ok."]);
    assert_eq!(parts("\u{7d42}\u{308f}\u{308a}\u{307e}\u{3057}\u{305f}\u{3002}\u{30e1}\u{30fc}\u{30eb}\u{306f}\u{4e8c}\u{4ef6}\u{3042}\u{308a}\u{307e}\u{3059}\u{3001}\u{78ba}\u{8a8d}\u{3057}\u{3066}\u{3002}").len(), 2);
    for long in [
        "word ".repeat(90),
        "words, and ".repeat(40),
        "x".repeat(500),
        "\u{754c}".repeat(400),
    ] {
        let cut = parts(&long);
        assert!(cut.len() > 1);
        assert!(
            cut.iter()
                .all(|part| part.chars().count() <= PART && !part.is_empty())
        );
        let letters = |text: &str| {
            text.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        };
        assert_eq!(letters(&cut.concat()), letters(&long));
    }
}
#[test]
fn only_a_complete_download_counts_as_installed() {
    let data = tempfile::tempdir().unwrap();
    assert!(!installed(data.path()));
    let folder = folder(data.path());
    std::fs::create_dir_all(&folder).unwrap();
    for file in &FILES {
        let made = std::fs::File::create(folder.join(file.name)).unwrap();
        made.set_len(file.size).unwrap();
    }
    assert!(installed(data.path()));
    std::fs::File::create(folder.join("vocoder.onnx")).unwrap();
    assert!(!installed(data.path()));
}
#[test]
fn a_broken_reply_of_the_process_is_an_error() {
    let mut reply = 2u32.to_le_bytes().to_vec();
    reply.extend([1, 0, 255, 255]);
    assert_eq!(receive(&mut &*reply).unwrap(), [1, -1]);
    assert!(receive(&mut &reply[..6]).is_err());
    // The process has no sound for a part that failed.
    assert_eq!(receive(&mut &0u32.to_le_bytes()[..]).unwrap(), [0; 0]);
    assert!(receive(&mut &u32::MAX.to_le_bytes()[..]).is_err());
}

#[derive(Clone, Default)]
struct Room {
    /// What was computed, played, and told, in order.
    heard: Arc<Mutex<Vec<String>>>,
    /// Text that the voice cannot compute.
    broken: &'static str,
    /// Whether a sound never ends by itself.
    endless: bool,
    ends: Option<Instant>,
}
impl Room {
    fn note(&self, text: impl Into<String>) {
        self.heard.locked().push(text.into());
    }
    fn wait(&self, for_this: &str) {
        let start = Instant::now();
        while !self.heard.locked().iter().any(|heard| heard == for_this) {
            assert!(start.elapsed() < Duration::from_secs(5), "{:?}", self.heard);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn speaker(&self) -> Speaker {
        let told = self.clone();
        Speaker::start(self.clone(), self.clone(), move |yes| {
            told.note(if yes { "begins" } else { "ends" });
        })
    }
}
impl Synthesis for Room {
    fn sound(
        &mut self,
        text: &str,
        style: &Style,
        _: &dyn Fn() -> bool,
    ) -> Result<Vec<i16>, String> {
        if !self.broken.is_empty() && text.contains(self.broken) {
            return Err("The voice failed".into());
        }
        assert_eq!(style.quality.steps(), 8);
        Ok(text.encode_utf16().map(|unit| unit as i16).collect())
    }
    fn warm(&mut self) {
        self.note("warm");
    }
}
impl Output for Room {
    fn play(&mut self, samples: &[i16]) {
        let units: Vec<u16> = samples.iter().map(|unit| *unit as u16).collect();
        self.note(format!("plays {}", String::from_utf16(&units).unwrap()));
        self.ends = Some(Instant::now() + Duration::from_millis(40));
    }
    fn say(&mut self, text: &str, language: &str) {
        self.note(format!("says {text} in {language}"));
        self.ends = Some(Instant::now() + Duration::from_millis(40));
    }
    fn playing(&mut self) -> bool {
        self.ends
            .is_some_and(|end| self.endless || Instant::now() < end)
    }
    fn stop(&mut self) {
        self.ends = None;
        self.note("stops");
    }
}
fn style(voice: &str) -> Style {
    Style {
        voice: voice.into(),
        quality: Quality::Balanced,
        language: "en".into(),
    }
}
#[test]
fn an_answer_plays_part_by_part_between_begin_and_end() {
    let room = Room::default();
    let speaker = room.speaker();
    speaker.warm();
    speaker.say("The first sentence. The second sentence.", style("F1"));
    room.wait("ends");
    assert_eq!(
        *room.heard.locked(),
        [
            "warm",
            "begins",
            "plays The first sentence.",
            "plays The second sentence.",
            "ends"
        ]
    );
    speaker.say("***", style("F1"));
    speaker.say("Another answer.", style(SYSTEM));
    room.wait("says Another answer. in en");
}
#[test]
fn a_stop_or_a_newer_answer_ends_the_one_that_plays() {
    for newer in [false, true] {
        let mut room = Room {
            endless: true,
            ..Room::default()
        };
        let speaker = room.speaker();
        speaker.say("The first sentence. The second sentence.", style("F1"));
        room.wait("plays The first sentence.");
        if newer {
            speaker.say("The newer answer.", style("F1"));
            room.wait("plays The newer answer.");
        } else {
            speaker.stop();
            room.wait("ends");
        }
        let heard = room.heard.locked().clone();
        assert_eq!(
            heard[..4],
            ["begins", "plays The first sentence.", "stops", "ends"]
        );
        assert!(
            !heard.iter().any(|heard| heard.contains("second")),
            "{heard:?}"
        );
        speaker.stop();
        room.ends = None;
    }
}
#[test]
fn the_voice_of_macos_takes_over_when_the_other_one_fails() {
    let room = Room {
        broken: "second",
        ..Room::default()
    };
    let speaker = room.speaker();
    speaker.say(
        "The first sentence. The second sentence. The third sentence.",
        style("M2"),
    );
    room.wait("ends");
    let heard = room.heard.locked().clone();
    assert_eq!(heard[1], "plays The first sentence.");
    assert_eq!(
        heard[2],
        "says The second sentence. The third sentence. in en"
    );
}

/// A process that answers each line after `wait` with one sample: how many lines it has read.
#[cfg(unix)]
fn counting(wait: &str) -> Process {
    let script = format!(
        r#"n=0; while read -r line; do n=$((n+1)); {wait}; printf '\001\000\000\000'; printf "\\$(printf %03o $n)\\000"; done"#
    );
    Process::start(Command::new("/bin/sh").arg("-c").arg(script)).unwrap()
}
#[cfg(unix)]
#[test]
fn a_stop_ends_the_wait_for_a_sound_and_the_next_answer_gets_its_own() {
    const LONG: Duration = Duration::from_secs(10);
    let mut process = counting("sleep 0.4");
    let start = Instant::now();
    let wanted = || start.elapsed() < Duration::from_millis(60);
    assert_eq!(process.ask("one", &wanted, LONG), Ok(None));
    assert!(start.elapsed() < Duration::from_millis(300));
    assert_eq!(process.ask("two", &|| true, LONG), Ok(Some(vec![2])));
    assert_eq!(process.ask("three", &|| true, LONG), Ok(Some(vec![3])));
}
#[cfg(unix)]
#[test]
fn a_voice_that_hangs_or_ends_fails() {
    let mut process = counting("sleep 5");
    let start = Instant::now();
    let patience = Duration::from_millis(100);
    assert!(process.ask("one", &|| true, patience).is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
    let mut process = counting("exit");
    let asked = process.ask("one", &|| true, Duration::from_secs(10));
    assert!(asked.is_err());
}
#[cfg(unix)]
#[test]
fn a_voice_that_reads_nothing_holds_up_no_answer_and_fails_after_a_while() {
    let mut process = Process::start(Command::new("/bin/sleep").arg("30")).unwrap();
    // More than fits between two processes.
    let long = "a".repeat(200_000);
    let (start, patience) = (Instant::now(), Duration::from_millis(400));
    let asked = (0..40).find_map(|_| {
        let called_off = Instant::now() + Duration::from_millis(25);
        let wanted = || Instant::now() < called_off;
        process.ask(&long, &wanted, patience).err()
    });
    assert!(asked.is_some());
    assert!(start.elapsed() < Duration::from_secs(3));
}

/// Speaks with the downloaded voice: `CONCH_VOICE=<data folder> cargo test -- --ignored voice`.
#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn the_downloaded_voice_speaks() {
    let folder = PathBuf::from(std::env::var_os("CONCH_VOICE").unwrap());
    let mut engine = synthesis::Engine::load(&super::folder(&folder)).unwrap();
    for (text, language) in [
        ("Maya asked to meet on Friday", "auto"),
        ("Guten Morgen, wie geht es dir?", "de"),
    ] {
        let sound = engine.sound(text, "F1", language, 5).unwrap();
        let seconds = sound.len() as f32 / RATE as f32;
        assert!((1.0..5.0).contains(&seconds), "{seconds}");
        assert!(sound.iter().any(|sample| sample.abs() > 3000));
    }
}
