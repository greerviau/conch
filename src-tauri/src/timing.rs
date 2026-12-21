use std::time::{Duration, Instant};

/// Times the stages between the end of a recording and the delivered text, or
/// those of a computer use request, so the log can show where the wait went.
pub struct Stopwatch {
    began: Instant,
    last: Instant,
    stages: Vec<(&'static str, Duration)>,
    notes: Vec<Option<String>>,
}
impl Stopwatch {
    pub fn start(at: Instant) -> Self {
        Self {
            began: at,
            last: at,
            stages: vec![],
            notes: vec![],
        }
    }
    /// Ends the current stage under `stage`.
    pub fn lap(&mut self, stage: &'static str) {
        self.lap_at(stage, Instant::now());
    }
    /// Ends the current stage under `stage` at `now`.
    pub fn lap_at(&mut self, stage: &'static str, now: Instant) {
        self.stages
            .push((stage, now.saturating_duration_since(self.last)));
        self.notes.push(None);
        self.last = now;
    }
    /// Adds a remark to the stage just ended, shown in parentheses after it.
    pub fn note(&mut self, text: String) {
        if let Some(last) = self.notes.last_mut() {
            *last = Some(text);
        }
    }
    /// `Stop to text 412 ms`.
    pub fn headline(&self) -> String {
        format!(
            "Stop to text {} ms",
            self.last.saturating_duration_since(self.began).as_millis()
        )
    }
    /// One line per stage: `recognition 350 ms`, or `cleanup 500 ms (model 290 ms)`. Actions in
    /// a row that go the same way share one: with the
    /// whole time of each: `40 times: reply 40 ms, read again 12800 ms, press 1600 ms`.
    pub fn detail(&self) -> String {
        const CYCLE: usize = 3;
        let noted = |at: usize| match &self.notes[at] {
            Some(note) => format!(" ({note})"),
            None => String::new(),
        };
        let same = |a: usize, b: usize| {
            self.stages[a].0 == self.stages[b].0 && self.notes[a] == self.notes[b]
        };
        let (mut lines, mut at) = (vec![], 0);
        while at < self.stages.len() {
            let mut end = at + CYCLE;
            while end < self.stages.len() && same(end, end - CYCLE) {
                end += 1;
            }
            let times = (end.min(self.stages.len()) - at) / CYCLE;
            if times < 3 {
                let (stage, took) = self.stages[at];
                lines.push(format!("{stage} {} ms{}", took.as_millis(), noted(at)));
                at += 1;
                continue;
            }
            let whole = |at: usize| {
                let each = self.stages[at..].iter().step_by(CYCLE).take(times);
                let took: Duration = each.map(|(_, took)| *took).sum();
                format!("{} {} ms{}", self.stages[at].0, took.as_millis(), noted(at))
            };
            let stages = (at..at + CYCLE).map(whole).collect::<Vec<_>>().join(", ");
            lines.push(format!("{times} times: {stages}"));
            at += times * CYCLE;
        }
        lines.join("\n")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_headline_gives_the_total_and_the_detail_each_stage_in_order() {
        let start = Instant::now();
        let mut watch = Stopwatch::start(start);
        watch.lap_at("capture", start + Duration::from_millis(12));
        watch.lap_at("recognition", start + Duration::from_millis(362));
        watch.lap_at("delivery", start + Duration::from_millis(412));
        assert_eq!(watch.headline(), "Stop to text 412 ms");
        assert_eq!(
            watch.detail(),
            "capture 12 ms\nrecognition 350 ms\ndelivery 50 ms"
        );
    }
    #[test]
    fn a_note_follows_the_stage_it_was_added_to() {
        let start = Instant::now();
        let mut watch = Stopwatch::start(start);
        watch.lap_at("recognition", start + Duration::from_millis(100));
        watch.lap_at("cleanup", start + Duration::from_millis(600));
        watch.note("model 290 ms".into());
        watch.lap_at("delivery", start + Duration::from_millis(620));
        assert_eq!(watch.headline(), "Stop to text 620 ms");
        assert_eq!(
            watch.detail(),
            "recognition 100 ms\ncleanup 500 ms (model 290 ms)\ndelivery 20 ms"
        );
    }
    #[test]
    fn stages_that_repeat_take_one_line() {
        let start = Instant::now();
        let mut watch = Stopwatch::start(start);
        let mut now = start;
        let mut lap = |stage, took| {
            now += Duration::from_millis(took);
            watch.lap_at(stage, now);
        };
        lap("read", 100);
        for _ in 0..40 {
            lap("reply", 1);
            lap("read again", 320);
            lap("press", 40);
        }
        lap("look", 3);
        lap("look", 3);
        watch.note("last".into());
        assert_eq!(
            watch.detail(),
            "read 100 ms\n40 times: reply 40 ms, read again 12800 ms, press 1600 ms\nlook 3 ms\nlook 3 ms (last)"
        );
    }
    #[test]
    fn a_stage_that_ends_before_the_last_one_counts_as_zero() {
        let start = Instant::now();
        let mut watch = Stopwatch::start(start + Duration::from_millis(10));
        watch.lap_at("capture", start);
        assert_eq!(watch.headline(), "Stop to text 0 ms");
        assert_eq!(watch.detail(), "capture 0 ms");
    }
}
