//! What the widget shows: the state that the agent's events add up to.

use super::agent::{Answer, Event, Phase, Question, Said, Step, StepState};
use serde::Serialize;

/// The most steps the widget keeps of one request.
const STEPS: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No request yet.
    #[default]
    Idle,
    Working,
    Done,
    Stopped,
    Failed,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Board {
    pub state: State,
    pub phase: Option<Phase>,
    /// The application the agent acts in, or nothing until it does.
    pub app: String,
    pub steps: Vec<Step>,
    pub question: Option<Question>,
    /// The latest words for the user: an answer, or why the request failed.
    pub reply: String,
    /// What Conch remembers since this request, which the user can undo.
    pub saved: String,
    /// Whether the reply is on the screen, so the widget does not repeat it.
    pub onscreen: bool,
    /// Whether the user still speaks the request.
    #[serde(skip)]
    pub early: bool,
    /// What the widget showed before words that can turn out to be no request.
    #[serde(skip)]
    before: Option<Box<Board>>,
}
impl Board {
    /// The board of a request that was just made. `self` was there before it.
    pub fn working(self, said: Said) -> Self {
        let before = match said {
            Said::Whole => None,
            // A request that is said in several parts began only once.
            _ if self.early => self.before,
            _ => Some(Box::new(Self {
                before: None,
                ..self
            })),
        };
        Self {
            state: State::Working,
            early: said == Said::Unfinished,
            before,
            ..Self::default()
        }
    }
    /// Shows what was there before the request.
    pub fn back(&mut self) {
        *self = self.before.take().map_or_else(Self::default, |b| *b);
    }
    /// Forgets a request that has ended, unless another one began. Returns whether it did.
    pub fn clear(&mut self) -> bool {
        let ended = matches!(self.state, State::Done | State::Stopped | State::Failed);
        if ended {
            *self = Self::default();
        }
        ended
    }
    /// Follows an answer that left the screen. Returns whether the widget changes.
    pub fn leave(&mut self) -> bool {
        if self.before.as_ref().is_some_and(|before| before.onscreen) {
            self.before = None;
        }
        self.onscreen && self.clear()
    }
    /// Whether the request needs the user to follow it or to decide.
    pub fn needs(&self) -> bool {
        self.state == State::Working || self.question.is_some()
    }
    /// Whether it has ended with words for the user that only the widget shows.
    pub fn unread(&self) -> bool {
        let ended = matches!(self.state, State::Done | State::Failed);
        let answer = !self.reply.is_empty() && !self.onscreen;
        ended && (answer || !self.saved.is_empty())
    }
    pub fn stop(&mut self) {
        self.settle(State::Stopped);
        for step in &mut self.steps {
            if step.state == StepState::Running {
                step.state = StepState::Stopped;
            }
        }
        self.reply.clear();
    }
    fn settle(&mut self, state: State) {
        self.state = state;
        self.phase = None;
        self.question = None;
    }
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Phase(phase) => self.phase = Some(phase),
            Event::App(app) => self.app = app,
            Event::Step(step) => {
                // A step is told when it starts and again when it ends.
                let running =
                    |last: &&mut Step| last.state == StepState::Running && last.text == step.text;
                match self.steps.last_mut().filter(running) {
                    Some(last) => *last = step,
                    None => self.steps.push(step),
                }
                let extra = self.steps.len().saturating_sub(STEPS);
                self.steps.drain(..extra);
            }
            Event::Ask(question) => self.question = Some(question),
            Event::Asked(number) => {
                self.question.take_if(|question| question.number == number);
            }
            Event::Say(text) if text.is_empty() => {}
            Event::Say(text) => self.reply = text,
            Event::Answer(Answer { text, onscreen }) => {
                self.onscreen = onscreen;
                if !text.is_empty() {
                    self.reply = text;
                }
            }
            Event::Saved(text) => self.saved = text,
            Event::Failed(error) => {
                self.settle(State::Failed);
                self.reply = error;
                self.onscreen = false;
            }
            Event::Ignored => self.back(),
            // The rest of the request is still to come.
            Event::Spoken(None) if self.early && self.state == State::Working => {
                self.settle(State::Idle);
            }
            Event::Spoken(Some(error)) if self.early && self.state == State::Working => {
                self.settle(State::Failed);
                self.reply = error;
                self.onscreen = false;
            }
            // A whole request took over, and it still runs.
            Event::Spoken(_) => {}
            Event::Idle { .. } if self.state == State::Working => self.settle(State::Done),
            Event::Idle { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(text: &str, state: StepState) -> Event {
        let text = text.into();
        Event::Step(Step { text, state })
    }
    fn board(events: impl IntoIterator<Item = Event>) -> Board {
        let mut board = Board::default().working(Said::Whole);
        for event in events {
            board.apply(event);
        }
        board
    }
    #[test]
    fn a_step_that_ends_replaces_itself_and_a_repeated_one_is_listed_again() {
        let events = || {
            [
                step("Press Reply", StepState::Running),
                step("Press Reply", StepState::Done),
            ]
        };
        let board = board(events().into_iter().chain(events()));
        let states: Vec<_> = board.steps.iter().map(|step| step.state).collect();
        assert_eq!(states, [StepState::Done, StepState::Done]);
    }
    #[test]
    fn a_question_leaves_the_board_when_it_is_answered() {
        let question = Question {
            number: 2,
            step: "Press Send".into(),
            reason: String::new(),
            app: "Mail".into(),
            window: "New Message".into(),
            fields: vec![],
            partial: false,
        };
        let mut board = board([Event::Ask(question), Event::Asked(1)]);
        assert!(board.question.is_some());
        board.apply(Event::Asked(2));
        assert_eq!(board.question, None);
    }
    #[test]
    fn a_request_ends_done_or_failed_with_its_last_words() {
        let done = board([
            Event::Phase(Phase::Thinking),
            Event::Say("Opened Mail.".into()),
            Event::Say(String::new()),
            Event::Idle { latest: true },
        ]);
        assert_eq!((done.state, done.phase), (State::Done, None));
        assert_eq!(done.reply, "Opened Mail.");
        let failed = board([
            Event::Say("Opening Mail.".into()),
            Event::Failed("Sign in to Claude Code to use it here".into()),
            Event::Idle { latest: true },
        ]);
        assert_eq!(failed.state, State::Failed);
        assert_eq!(failed.reply, "Sign in to Claude Code to use it here");
    }
    #[test]
    fn an_answer_on_the_screen_is_not_unread_and_leaves_with_the_screen() {
        let answer = |onscreen| {
            let text = "It is open.".into();
            board([
                Event::Answer(Answer { text, onscreen }),
                Event::Idle { latest: true },
            ])
        };
        assert!(answer(false).unread());
        let mut kept = answer(false);
        assert!(!kept.leave());
        assert_eq!(kept.reply, "It is open.");
        let mut shown = answer(true);
        assert!(shown.onscreen && !shown.unread());
        // Words that turn out to be no request come back to an answer that left meanwhile.
        let mut board = shown.clone().working(Said::Overheard);
        assert!(!board.onscreen);
        assert!(!board.leave());
        board.back();
        assert_eq!(board, Board::default());
        assert!(shown.leave());
        assert_eq!(shown, Board::default());
    }
    #[test]
    fn something_new_to_remember_is_for_the_user_to_see() {
        let board = |events: Vec<Event>| {
            let text = "Got it.".into();
            let answer = Event::Answer(Answer {
                text,
                onscreen: true,
            });
            board(
                events
                    .into_iter()
                    .chain([answer, Event::Idle { latest: true }]),
            )
        };
        assert!(!board(vec![]).unread());
        let saved = board(vec![Event::Saved("You take the 9:10".into())]);
        assert_eq!(saved.saved, "You take the 9:10");
        assert!(saved.unread());
    }
    #[test]
    fn only_a_request_that_has_ended_is_cleared() {
        let ended = Event::Idle { latest: true };
        let mut done = board([Event::Say("Opened Mail.".into()), ended]);
        assert!(done.clear());
        assert_eq!(done, Board::default());
        assert!(!done.clear());
        let mut working = board([Event::Say("Opening Mail.".into())]);
        assert!(!working.clear());
        assert_eq!(working.reply, "Opening Mail.");
    }
    #[test]
    fn a_stop_marks_the_running_step() {
        let mut board = board([
            step("Open Mail", StepState::Done),
            step("Type \"Hi\"", StepState::Running),
        ]);
        board.stop();
        assert_eq!(board.state, State::Stopped);
        assert_eq!(board.steps[0].state, StepState::Done);
        assert_eq!(board.steps[1].state, StepState::Stopped);
    }
    #[test]
    fn words_that_were_no_request_leave_what_was_there_before() {
        let before = board([
            Event::Say("Opened Mail.".into()),
            Event::Idle { latest: true },
        ]);
        let mut board = before.clone().working(Said::Overheard);
        board.apply(step("Look", StepState::Running));
        board.apply(Event::Ignored);
        assert_eq!(board, before);

        // Unfinished words come in several parts, and then count for nothing.
        let first = before.clone().working(Said::Unfinished);
        let mut second = first.working(Said::Unfinished);
        assert_eq!((second.state, second.early), (State::Working, true));
        second.back();
        assert_eq!(second, before);
    }
    #[test]
    fn a_request_that_is_still_spoken_does_not_end_when_its_first_words_are_done() {
        let mut board = Board::default().working(Said::Unfinished);
        board.apply(step("Open Notes", StepState::Done));
        board.apply(Event::Spoken(None));
        assert!(board.early);
        assert_eq!(board.state, State::Idle);
        let mut whole = board.working(Said::Whole);
        assert_eq!((whole.state, whole.early), (State::Working, false));
        // The first words can finish after the whole request came, which still runs, also when
        // what was begun for them failed.
        whole.apply(Event::Spoken(None));
        whole.apply(Event::Spoken(Some("the assistant failed".into())));
        assert_eq!((whole.state, whole.early), (State::Working, false));
        let mut failed = Board::default().working(Said::Unfinished);
        failed.apply(Event::Spoken(Some("the assistant failed".into())));
        assert_eq!(failed.state, State::Failed);
        assert_eq!(failed.reply, "the assistant failed");
    }
}
