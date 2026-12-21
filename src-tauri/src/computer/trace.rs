//! What the log tells about computer use, for finding out what went wrong. It never holds a
//! request, an answer, or text from a window.

/// Text that Cua Driver wrote begins with this. It can name what a window shows.
pub const DRIVER: &str = "Cua Driver says: ";
/// What an action returns when the driver cannot tell whether it had an effect.
pub const UNSURE: &str = "sent, not confirmed";

/// An error in the words of an assistant begins with its name and a colon.
const ASSISTANTS: [&str; 3] = ["Claude Code", "Codex", "Hermes"];

/// `reason` as it may go into the log: without what the driver wrote and without anything in
/// quotes, which can come from the user, the assistant, or a window. Addresses go too.
pub fn plain(reason: &str) -> String {
    if reason.contains(DRIVER) {
        return "Cua Driver refused it".into();
    }
    let kept = match (reason.find('"'), reason.rfind('"')) {
        (Some(from), Some(to)) => format!("{}...{}", &reason[..from], &reason[to + 1..]),
        _ => reason.into(),
    };
    let words = kept.split(' ');
    let words = words.map(|word| if word.contains("://") { "..." } else { word });
    let kept = words.collect::<Vec<_>>().join(" ");
    kept.chars().take(200).collect()
}
/// What a refusal of Cua Driver is about. Its words can name what a window shows.
pub fn refusal(said: &str) -> &'static str {
    let said = said.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| said.contains(part));
    if has(&["session"]) {
        "its session"
    } else if has(&["permission", "accessibility", "screen recording"]) {
        "its access to the Mac"
    } else if has(&["timeout", "timed out"]) {
        "a time limit"
    } else if has(&["not found", "no such", "no longer"]) {
        "a window that is gone"
    } else {
        "something else"
    }
}
/// The kind of an element. An app can also make one up, which can say anything.
pub fn role(role: &str) -> &'static str {
    const ROLES: [&str; 18] = [
        "AXButton",
        "AXCell",
        "AXCheckBox",
        "AXComboBox",
        "AXDisclosureTriangle",
        "AXGroup",
        "AXImage",
        "AXIncrementor",
        "AXLink",
        "AXMenuButton",
        "AXMenuItem",
        "AXPopUpButton",
        "AXRadioButton",
        "AXRow",
        "AXSlider",
        "AXStaticText",
        "AXTextArea",
        "AXTextField",
    ];
    let known = ROLES.into_iter().find(|known| *known == role);
    known.unwrap_or("another element")
}
/// The code of a refusal, if it looks like one.
pub fn code(code: &str) -> &str {
    let fits = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    if code.len() <= 48 && code.bytes().all(fits) {
        code
    } else {
        "an odd code"
    }
}
/// Why a request failed, as it may go into the log.
pub fn failure(reason: &str) -> String {
    let said = reason.split_once(": ");
    let Some((who, words)) = said.filter(|(who, _)| ASSISTANTS.contains(who)) else {
        return plain(reason);
    };
    let words = words.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| words.contains(part));
    let what = if has(&["too long", "context window", "context length"]) {
        "a conversation that is too long"
    } else if has(&["overloaded", "at capacity", "unavailable"]) {
        "too much load"
    } else if has(&["limit", "quota", "credit", "too many requests"]) {
        "a usage limit"
    } else if has(&[
        "sign in",
        "log in",
        "login",
        "unauthorized",
        "authenticat",
        "api key",
    ]) {
        "a problem with the sign-in"
    } else if has(&[
        "timeout",
        "timed out",
        "network",
        "connection",
        "stream disconnected",
    ]) {
        "a problem with the connection"
    } else if has(&["model"]) {
        "a problem with the model"
    } else {
        "an error of its own"
    };
    format!("{who} reported {what}")
}
/// How the last action ended, from the results for the assistant.
pub fn outcome(result: &str) -> Option<String> {
    let (head, detail) = result.split_once(":\n").unwrap_or((result, ""));
    let detail = detail.lines().map(|line| line.trim_start_matches("| "));
    let detail = plain(&detail.collect::<Vec<_>>().join(" "));
    let ends = [
        ("NOT DONE", "not done"),
        ("REFUSED", "refused"),
        ("FAILED", "failed"),
        ("STOPPED", "stopped"),
    ];
    match ends.iter().find(|(start, _)| head.starts_with(start)) {
        Some((_, name)) if detail.is_empty() => Some(name.to_string()),
        Some((_, name)) => Some(format!("{name}: {detail}")),
        None => (detail == UNSURE).then_some(detail),
    }
}
/// How busy the Mac is, which can make every stage slow.
pub fn strain() -> String {
    let mut loads = [0.0_f64; 3];
    #[cfg(unix)]
    unsafe {
        libc::getloadavg(loads.as_mut_ptr(), 3)
    };
    #[cfg(target_os = "macos")]
    let swap = {
        let mut swap = unsafe { std::mem::zeroed::<libc::xsw_usage>() };
        let mut size = std::mem::size_of_val(&swap);
        let (name, found) = (c"vm.swapusage".as_ptr(), (&raw mut swap).cast());
        unsafe { libc::sysctlbyname(name, found, &mut size, std::ptr::null_mut(), 0) };
        swap.xsu_used / 1_000_000
    };
    #[cfg(not(target_os = "macos"))]
    let swap = 0;
    format!("load {:.1}, swap {swap} MB", loads[0])
}
/// What a tally tells when nothing was recognized.
pub const NOTHING: &str = "no recognition";
/// What it took to understand one request.
#[derive(Default)]
pub struct Tally {
    turn: u64,
    readings: Vec<u128>,
    verdict: Option<(u128, Option<(f32, f32)>)>,
    /// Whether a request went off since the listening last changed.
    sent: bool,
}
impl Tally {
    /// What to tell when the state of the listening changes, `quiet` when that ends the words that
    /// were heard. After a request went off, what counts already is for the next one.
    pub fn rest(&mut self, quiet: bool) -> Option<String> {
        let sent = std::mem::take(&mut self.sent);
        let told = (quiet && !sent).then(|| self.tell());
        told.filter(|told| told != NOTHING)
    }
    /// What a recognition or a verdict passes back, so one that comes too late does not count
    /// for the next request.
    pub fn turn(&self) -> u64 {
        self.turn
    }
    /// The turn for a recognition that begins now. The `first` one of what can become a request
    /// starts over, because the words before it led to none.
    pub fn begin(&mut self, first: bool) -> u64 {
        if first {
            self.turn += 1;
            self.readings.clear();
            self.verdict = None;
        }
        self.turn
    }
    pub fn read(&mut self, turn: u64, milliseconds: u128) {
        if turn == self.turn {
            self.readings.push(milliseconds);
        }
    }
    /// A verdict of the judge: whether the words were meant for Conch, and finished.
    pub fn judged(&mut self, turn: u64, milliseconds: u128, verdict: Option<(f32, f32)>) {
        if turn == self.turn {
            self.verdict = Some((milliseconds, verdict));
        }
    }
    /// Tells it for a request that goes off, and starts over.
    pub fn take(&mut self) -> String {
        self.sent = true;
        self.tell()
    }
    fn tell(&mut self) -> String {
        let readings = std::mem::take(&mut self.readings);
        let Some(last) = readings.last() else {
            return NOTHING.into();
        };
        self.turn += 1;
        let verdict = self.verdict.take();
        let slowest = readings.iter().max().unwrap_or(last);
        let mut told = format!(
            "recognitions {}, the slowest {slowest} ms, the last {last} ms",
            readings.len()
        );
        if let Some((took, verdict)) = verdict {
            let verdict = verdict.map_or("no verdict".into(), |(meant, finished)| {
                format!("meant {meant:.2}, finished {finished:.2}")
            });
            told.push_str(&format!("\njudge {took} ms ({verdict})"));
        }
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reason_loses_what_others_wrote() {
        assert_eq!(plain("the window closed"), "the window closed");
        assert_eq!(
            plain("no; only this was typed: \"Dear \\\"Maya\\\", the\""),
            "no; only this was typed: ..."
        );
        assert_eq!(plain("\"Maya\" did not open"), "... did not open");
        let driver = format!("{DRIVER}AXButton Send to Maya is gone");
        assert_eq!(plain(&driver), "Cua Driver refused it");
        assert_eq!(
            plain(&format!("{driver}; only this was typed: \"a\"")),
            "Cua Driver refused it"
        );
        assert!(plain(&"long ".repeat(90)).len() <= 200);
    }
    #[test]
    fn a_failure_names_what_an_assistant_reported_and_none_of_its_words() {
        for (reason, told) in [
            ("Codex did not stop", "Codex did not stop"),
            (
                "Hermes does not answer at http://10.0.0.4:8642",
                "Hermes does not answer at ...",
            ),
            (
                "Codex: You've hit your usage limit, Maya",
                "Codex reported a usage limit",
            ),
            (
                "Claude Code: API Error: 529 Overloaded",
                "Claude Code reported too much load",
            ),
            (
                "Claude Code: prompt is too long: 210000 tokens",
                "Claude Code reported a conversation that is too long",
            ),
            (
                "Hermes: cannot write to Maya",
                "Hermes reported an error of its own",
            ),
        ] {
            assert_eq!(failure(reason), told);
        }
    }
    #[test]
    fn an_outcome_tells_why_an_action_did_not_happen() {
        let result = |head: &str, detail: &str| format!("{head}:\n| {detail}");
        assert_eq!(
            outcome(&result("NOT DONE press [3]", "the window closed")).unwrap(),
            "not done: the window closed"
        );
        assert_eq!(
            outcome(&result("FAILED open", &format!("{DRIVER}Maya"))).unwrap(),
            "failed: Cua Driver refused it"
        );
        assert_eq!(
            outcome(&result(
                "REFUSED type [3]",
                "password fields are off limits"
            ))
            .unwrap(),
            "refused: password fields are off limits"
        );
        assert_eq!(outcome(&result("DONE press [3]", "ok")), None);
        assert_eq!(
            outcome(&result("DONE press [3]", "sent, not confirmed")).unwrap(),
            "sent, not confirmed"
        );
        assert_eq!(
            outcome("FAILED: a line was not a JSON action").unwrap(),
            "failed"
        );
    }
    #[test]
    fn a_tally_tells_what_understanding_a_request_took_and_starts_over() {
        let mut tally = Tally::default();
        assert_eq!(tally.take(), "no recognition");
        let turn = tally.turn();
        tally.read(turn, 300);
        tally.read(turn, 620);
        tally.judged(turn, 240, Some((0.912, 0.8)));
        assert_eq!(
            tally.take(),
            "recognitions 2, the slowest 620 ms, the last 620 ms\njudge 240 ms (meant 0.91, finished 0.80)"
        );
        // These were begun for the request before.
        tally.read(turn, 900);
        tally.judged(turn, 900, None);
        let turn = tally.turn();
        tally.read(turn, 100);
        tally.judged(turn, 3000, None);
        assert_eq!(
            tally.take(),
            "recognitions 1, the slowest 100 ms, the last 100 ms\njudge 3000 ms (no verdict)"
        );
        assert_eq!(tally.take(), "no recognition");
    }
    #[test]
    fn a_tally_leaves_out_words_that_led_to_no_request() {
        let mut tally = Tally::default();
        let turn = tally.begin(true);
        tally.read(turn, 700);
        assert_eq!(tally.begin(false), turn);
        // Those were for someone else, and these begin a request.
        let next = tally.begin(true);
        tally.read(turn, 800);
        tally.read(next, 100);
        assert_eq!(
            tally.take(),
            "recognitions 1, the slowest 100 ms, the last 100 ms"
        );
    }
    #[test]
    fn a_tally_keeps_words_that_began_right_after_a_request_went_off() {
        const NEXT: &str = "recognitions 1, the slowest 100 ms, the last 100 ms";
        // Their recognition can end before or after the microphone rests.
        for early in [true, false] {
            let mut tally = Tally::default();
            let turn = tally.begin(true);
            tally.read(turn, 700);
            tally.take();
            let next = tally.begin(true);
            if early {
                tally.read(next, 100);
            }
            assert_eq!(tally.rest(true), None);
            if !early {
                tally.read(next, 100);
            }
            assert_eq!(tally.take(), NEXT);
        }
    }
    #[test]
    fn a_tally_tells_of_words_that_were_not_sent_once_they_end() {
        let mut tally = Tally::default();
        let turn = tally.begin(true);
        tally.read(turn, 100);
        assert_eq!(tally.rest(false), None);
        let told = tally.rest(true).unwrap();
        assert!(told.starts_with("recognitions 1,"), "{told}");
        assert_eq!(tally.rest(true), None);
    }
    #[test]
    fn a_refusal_of_the_driver_is_told_without_its_words() {
        for (said, told) in [
            ("Session conch is owned by another client", "its session"),
            (
                "Accessibility permission is missing",
                "its access to the Mac",
            ),
            ("Timed out after 2500 ms", "a time limit"),
            ("Window 12 not found", "a window that is gone"),
            ("Dear Maya, see example.com", "something else"),
        ] {
            assert_eq!(refusal(said), told);
        }
        assert_eq!(code("write_not_applied"), "write_not_applied");
        assert_eq!(code("Dear Maya"), "an odd code");
        assert_eq!(code(&"a".repeat(80)), "an odd code");
    }
    #[test]
    fn the_strain_on_the_mac_is_two_numbers() {
        let strain = strain();
        let numbers = strain.replace("load ", "").replace(" MB", "");
        let (load, swap) = numbers.split_once(", swap ").unwrap();
        assert!(load.parse::<f64>().unwrap() > 0.0, "{strain}");
        assert!(swap.parse::<u64>().is_ok(), "{strain}");
    }
}
