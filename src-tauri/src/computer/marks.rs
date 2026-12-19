//! What Conch shows on the screen outside of its widget: drawings, the notes beside them, and
//! answers. Clicks go through all of it.

use super::{
    AnswerSize,
    agent::{Answer, Mark},
    desktop::Window,
    ink::{self, Point},
    safety::Frame,
    widget,
};
use crate::lock::Locked;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// The most drawings at once.
const MOST: usize = 8;
/// The longest answer that goes on the screen, in characters. The widget shows a longer one.
const LONGEST: usize = 240;
/// The widest note and the widest small answer, in points.
const NOTE: f64 = 260.0;
const ANSWER: f64 = 640.0;
/// How far a note stays from the edge of its window.
const GAP: f64 = 8.0;
/// How far an answer stays from the edge of its window, and from what it must not cover.
const EDGE: f64 = 16.0;
/// How long a click or a scroll leaves an answer, for each of its characters and at least.
const READ: Duration = Duration::from_millis(50);
const GLANCE: Duration = Duration::from_secs(2);

impl AnswerSize {
    /// The size of the words, in points.
    fn font(self) -> f64 {
        match self {
            Self::Small => 17.0,
            Self::Medium => 22.0,
            Self::Large => 28.0,
        }
    }
    /// The widest answer. It grows with the words, so that the lines stay as long.
    fn widest(self) -> f64 {
        ANSWER * self.font() / Self::Small.font()
    }
}
/// Words on the screen.
#[derive(Clone, Debug, Default, PartialEq)]
struct Card {
    frame: Frame,
    text: String,
    /// The size of an answer, which looks like a subtitle, or nothing for a note.
    answer: Option<AnswerSize>,
}
/// One thing on the screen.
#[derive(Clone, Debug, PartialEq)]
struct Sheet {
    id: u64,
    /// The window that it belongs to and where that was. An answer belongs to none.
    over: Option<(i64, Frame)>,
    lines: Vec<Vec<Point>>,
    card: Option<Card>,
    since: Instant,
}
impl Sheet {
    /// The places that no other words may cover.
    fn kept(&self) -> impl Iterator<Item = Frame> + '_ {
        // A frame around a whole line would keep everything inside of it free.
        let ink = self.lines.iter().flat_map(|line| line.chunks(8));
        let ink = ink.map(|part| grown(&ink::extent(part), 6.0));
        ink.chain(self.card.iter().map(|card| card.frame))
    }
    /// Whether it goes when the user clicked or scrolled.
    fn gives_way(&self, now: Instant) -> bool {
        self.card
            .as_ref()
            .filter(|c| c.answer.is_some())
            .is_none_or(|card| {
                let letters = u32::try_from(card.text.chars().count()).unwrap_or(u32::MAX);
                let read = READ.saturating_mul(letters).max(GLANCE);
                now.saturating_duration_since(self.since) >= read
            })
    }
}

#[derive(Default)]
pub struct Marks(Mutex<Shown>);
#[derive(Default)]
struct Shown {
    sheets: Vec<Sheet>,
    /// How many of `sheets` the main thread has drawn.
    drawn: usize,
    /// Those that the main thread has to remove.
    gone: Vec<u64>,
    next: u64,
    last: Option<Instant>,
    watched: bool,
}
impl Shown {
    fn add(&mut self, sheet: Sheet) {
        self.next += 1;
        let id = self.next;
        self.sheets.push(Sheet { id, ..sheet });
        self.last = Some(Instant::now());
    }
    /// Removes what `goes` accepts. Returns whether there was any.
    fn remove(&mut self, goes: impl Fn(&Sheet) -> bool) -> bool {
        let before = self.sheets.len();
        let mut place = 0;
        let mut drawn = self.drawn;
        self.sheets.retain(|sheet| {
            let (stays, was) = (!goes(sheet), place < self.drawn);
            if !stays && was {
                self.gone.push(sheet.id);
                drawn -= 1;
            }
            place += 1;
            stays
        });
        self.drawn = drawn;
        self.sheets.len() < before
    }
    /// What the main thread has to do: what to remove, and what to draw then. It can run late,
    /// so it goes by how things are then.
    fn plan(&mut self) -> (Vec<u64>, Vec<Sheet>) {
        let new = self.sheets[self.drawn..].to_vec();
        self.drawn = self.sheets.len();
        (std::mem::take(&mut self.gone), new)
    }
    /// Makes room for something new: an answer takes the place of the last one. Returns false
    /// when the request that shows it no longer runs. A stop removes everything under the same
    /// lock after it ended the request, so nothing of it can appear after that.
    fn takes(&mut self, answer: bool, go: &dyn Fn() -> bool) -> bool {
        if !go() {
            return false;
        }
        if answer {
            self.remove(|sheet| {
                sheet
                    .card
                    .as_ref()
                    .is_some_and(|card| card.answer.is_some())
            });
        }
        true
    }
    fn kept(&self) -> Vec<Frame> {
        self.sheets.iter().flat_map(Sheet::kept).collect()
    }
    fn notes(&self) -> String {
        let cards = self.sheets.iter().filter_map(|sheet| sheet.card.as_ref());
        let texts = cards
            .filter(|card| card.answer.is_none())
            .map(|card| &*card.text);
        texts.map(sentence).collect::<Vec<_>>().join(" ")
    }
}
/// `text` with a mark at its end, so that it reads well before another one.
fn sentence(text: &str) -> String {
    let ends = text.ends_with(['.', '!', '?', ':']);
    format!("{text}{}", if ends { "" } else { "." })
}
fn grown(frame: &Frame, by: f64) -> Frame {
    Frame {
        x: frame.x - by,
        y: frame.y - by,
        width: frame.width + 2.0 * by,
        height: frame.height + 2.0 * by,
    }
}
/// Where an answer of `size` goes: low in the middle of `area`, above what is there already.
/// Returns nothing when it would take too much of it.
fn low(size: (f64, f64), area: &Frame, kept: &[Frame]) -> Option<Frame> {
    let mut frame = Frame {
        x: area.x + (area.width - size.0) / 2.0,
        y: area.y + area.height - size.1 - EDGE,
        width: size.0,
        height: size.1,
    };
    let least = area.y + area.height / 2.0;
    if size.0 > area.width - 2.0 * EDGE {
        return None;
    }
    // Each step goes above one of them, so it ends.
    while frame.y >= least {
        let Some(other) = kept.iter().find(|other| ink::shared(&frame, other) > 0.0) else {
            return Some(frame);
        };
        frame.y = other.y - size.1 - EDGE / 2.0;
    }
    None
}
fn draw(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (gone, new) = handle.state::<Marks>().0.locked().plan();
        for id in gone {
            native::remove(id);
        }
        for sheet in &new {
            native::draw(sheet);
        }
    });
}
/// Whether a window that was at `was` is elsewhere `now`.
fn moved(was: &Frame, now: Option<Frame>) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 1.5;
    !now.is_some_and(|now| {
        near(was.x, now.x)
            && near(was.y, now.y)
            && near(was.width, now.width)
            && near(was.height, now.height)
    })
}
fn center(frame: &Frame) -> Point {
    (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0)
}
/// The screen that `at` is on, or the first one.
fn screen(at: Point) -> Option<Frame> {
    let screens = native::screens();
    let holds = |screen: &&Frame| {
        (screen.x..screen.x + screen.width).contains(&at.0)
            && (screen.y..screen.y + screen.height).contains(&at.1)
    };
    screens.iter().find(holds).or(screens.first()).copied()
}
fn add(app: &AppHandle, shown: &mut Shown, sheet: Sheet) {
    shown.add(sheet);
    if !std::mem::replace(&mut shown.watched, true) {
        let app = app.clone();
        std::thread::spawn(move || watch(&app));
    }
}

/// Draws `mark` while the request runs, which `go` tells, or removes everything. Returns whether
/// no other window covers the place.
pub fn show(app: &AppHandle, mark: Option<Mark>, go: &dyn Fn() -> bool) -> Result<bool, String> {
    let Some(mark) = mark else {
        clear(app);
        return Ok(true);
    };
    let lines: Vec<_> = mark.ink.iter().flat_map(ink::lines).collect();
    let whole = ink::extent(&lines.concat());
    let (x, y) = center(&whole);
    if native::window_at(x, y) != Some(mark.window) {
        return Ok(false);
    }
    // The widget answers on the main thread, so this comes before the lock.
    let widget = widget::place(app);
    let state = app.state::<Marks>();
    let mut shown = state.0.locked();
    if !shown.takes(false, go) {
        return Err("the user stopped it".into());
    }
    if shown.sheets.len() >= MOST {
        return Err(format!("there are {MOST} drawings already"));
    }
    let mut sheet = Sheet {
        id: 0,
        over: Some((mark.window, mark.bounds)),
        lines,
        card: None,
        since: Instant::now(),
    };
    if !mark.note.is_empty() {
        let size = native::size(&mark.note, NOTE, None);
        let mut kept = shown.kept();
        kept.extend(sheet.kept());
        kept.extend(widget);
        let screen = screen(center(&mark.about)).ok_or("there is no screen")?;
        // Around the window, a note would cover other ones.
        let window = mark.bounds.within(&screen).map(|area| grown(&area, -GAP));
        let areas = [window, Some(screen)].into_iter().flatten();
        let place = |area| ink::beside(size, &mark.about, &area, &kept, &mark.text);
        let frame = areas
            .map(place)
            .find_map(|found| found)
            .ok_or("there is no room for a note, so leave out \"text\" and say it in \"done\"")?;
        sheet.card = Some(Card {
            frame,
            text: mark.note,
            answer: None,
        });
    }
    add(app, &mut shown, sheet);
    drop(shown);
    draw(app);
    Ok(true)
}
/// Shows the last words of a request over `window`. Without words, what the notes say is the
/// answer. A long one is in the widget, and so is any without a `size`. `go` tells whether the
/// request still runs.
pub fn answer(
    app: &AppHandle,
    window: Option<&Window>,
    text: &str,
    size: Option<AnswerSize>,
    go: &dyn Fn() -> bool,
) -> Answer {
    let text = text.trim();
    let state = app.state::<Marks>();
    if text.is_empty() {
        let notes = state.0.locked().notes();
        return Answer {
            onscreen: size.is_some() && !notes.is_empty(),
            text: notes,
        };
    }
    let widget = widget::place(app);
    let mut shown = state.0.locked();
    if !shown.takes(true, go) {
        return Answer {
            text: text.into(),
            onscreen: false,
        };
    }
    let place = || {
        let chosen = size.filter(|_| text.chars().count() <= LONGEST)?;
        // The window can be behind another one.
        let seen = window.map(|window| window.bounds).filter(|bounds| {
            let bottom = (center(bounds).0, bounds.y + bounds.height - 3.0 * EDGE);
            native::window_at(bottom.0, bottom.1) == window.map(|window| window.id)
        });
        let screen = screen(seen.as_ref().map_or_else(native::pointer, center))?;
        let area = seen.and_then(|bounds| bounds.within(&screen));
        let mut kept = shown.kept();
        kept.extend(widget);
        [area, Some(screen)].into_iter().flatten().find_map(|area| {
            let widest = chosen.widest().min(area.width - 4.0 * EDGE);
            low(native::size(text, widest, size), &area, &kept)
        })
    };
    let Some(frame) = place() else {
        drop(shown);
        // The last answer can have gone.
        draw(app);
        return Answer {
            text: text.into(),
            onscreen: false,
        };
    };
    let card = Card {
        frame,
        text: text.into(),
        answer: size,
    };
    let sheet = Sheet {
        id: 0,
        over: None,
        lines: vec![],
        card: Some(card),
        since: Instant::now(),
    };
    add(app, &mut shown, sheet);
    drop(shown);
    draw(app);
    Answer {
        text: text.into(),
        onscreen: true,
    }
}
/// The drawings over a window, with their notes.
pub fn over(app: &AppHandle, window: i64) -> Vec<u64> {
    let state = app.state::<Marks>();
    let shown = state.0.locked();
    let over = |sheet: &&Sheet| sheet.over.is_some_and(|(it, _)| it == window);
    shown.sheets.iter().filter(over).map(|it| it.id).collect()
}
pub fn clear(app: &AppHandle) {
    let state = app.state::<Marks>();
    let any = state.0.locked().remove(|_| true);
    if any {
        draw(app);
    }
}
/// Removes what is old, wrong, or in the way, and tells the widget when nothing is left.
fn watch(app: &AppHandle) {
    let mut touches = native::touches();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let (talking, stay) = super::reading(app);
        let now = Instant::now();
        let touched = std::mem::replace(&mut touches, native::touches()) != touches;
        let state = app.state::<Marks>();
        let mut shown = state.0.locked();
        if talking {
            shown.last = Some(now);
        }
        let old = stay.is_some_and(|stay| {
            let last = shown.last.unwrap_or(now);
            now.saturating_duration_since(last) > stay
        });
        let changed = shown.remove(|sheet| {
            let wrong = |(window, was): (i64, Frame)| moved(&was, native::bounds(window));
            old || touched && sheet.gives_way(now) || sheet.over.is_some_and(wrong)
        });
        let left = shown.sheets.is_empty();
        shown.watched = !left;
        drop(shown);
        if changed {
            draw(app);
        }
        if left {
            super::left(app);
            return;
        }
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::{AnswerSize, Card, Frame, Point, Sheet};
    use std::ffi::{CString, c_char, c_int};
    unsafe extern "C" {
        fn conch_sheet_draw(
            id: u64,
            points: *const f64,
            counts: *const c_int,
            lines: c_int,
            card: *const f64,
            text: *const c_char,
            answer: f64,
        );
        fn conch_sheet_remove(id: u64);
        fn conch_sheet_size(text: *const c_char, widest: f64, answer: f64, size: *mut f64);
        fn conch_touches() -> u64;
        fn conch_window_at(x: f64, y: f64) -> i64;
        fn conch_window_bounds(window: i64, bounds: *mut f64) -> bool;
    }
    fn words(text: &str) -> CString {
        CString::new(text.replace('\0', "")).unwrap_or_default()
    }
    /// The size of the words of an answer, or 0 for a note.
    fn font(answer: Option<AnswerSize>) -> f64 {
        answer.map_or(0.0, AnswerSize::font)
    }
    pub fn draw(sheet: &Sheet) {
        let points: Vec<f64> = sheet
            .lines
            .iter()
            .flatten()
            .flat_map(|p| [p.0, p.1])
            .collect();
        let count = |n: usize| c_int::try_from(n).unwrap_or(0);
        let counts: Vec<c_int> = sheet.lines.iter().map(|line| count(line.len())).collect();
        let empty = Card::default();
        let card = sheet.card.as_ref().unwrap_or(&empty);
        let frame = [
            card.frame.x,
            card.frame.y,
            card.frame.width,
            card.frame.height,
        ];
        let text = words(&card.text);
        unsafe {
            conch_sheet_draw(
                sheet.id,
                points.as_ptr(),
                counts.as_ptr(),
                count(counts.len()),
                frame.as_ptr(),
                text.as_ptr(),
                font(card.answer),
            );
        }
    }
    pub fn remove(id: u64) {
        unsafe { conch_sheet_remove(id) }
    }
    /// The size of a card with `text`, which breaks its lines at `widest`.
    pub fn size(text: &str, widest: f64, answer: Option<AnswerSize>) -> (f64, f64) {
        let mut size = [0.0; 2];
        let text = words(text);
        unsafe { conch_sheet_size(text.as_ptr(), widest, font(answer), size.as_mut_ptr()) };
        (size[0], size[1])
    }
    /// How often the user scrolled or clicked while something was drawn.
    pub fn touches() -> u64 {
        unsafe { conch_touches() }
    }
    pub fn window_at(x: f64, y: f64) -> Option<i64> {
        Some(unsafe { conch_window_at(x, y) }).filter(|window| *window > 0)
    }
    /// Where a window is, or nothing when it is not on the screen.
    pub fn bounds(window: i64) -> Option<Frame> {
        let mut found = [0.0; 4];
        let visible = unsafe { conch_window_bounds(window, found.as_mut_ptr()) };
        let [x, y, width, height] = found;
        visible.then_some(Frame {
            x,
            y,
            width,
            height,
        })
    }
    pub fn screens() -> Vec<Frame> {
        super::super::desktop::screens()
    }
    pub fn pointer() -> Point {
        super::super::hand::pointer()
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    use super::{AnswerSize, Frame, Point, Sheet};
    pub fn draw(_: &Sheet) {}
    pub fn remove(_: u64) {}
    pub fn size(_: &str, _: f64, _: Option<AnswerSize>) -> (f64, f64) {
        (0.0, 0.0)
    }
    pub fn touches() -> u64 {
        0
    }
    pub fn window_at(_: f64, _: f64) -> Option<i64> {
        None
    }
    pub fn bounds(_: i64) -> Option<Frame> {
        None
    }
    pub fn screens() -> Vec<Frame> {
        vec![]
    }
    pub fn pointer() -> Point {
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            x,
            y,
            width,
            height,
        }
    }
    fn sheet(text: &str, answer: bool) -> Sheet {
        let card = Card {
            frame: at(100.0, 100.0, 200.0, 40.0),
            text: text.into(),
            answer: answer.then_some(AnswerSize::Small),
        };
        Sheet {
            id: 0,
            over: None,
            lines: vec![],
            card: Some(card),
            since: Instant::now(),
        }
    }
    fn texts(sheets: &[Sheet]) -> Vec<&str> {
        let cards = sheets.iter().map(|sheet| sheet.card.as_ref().unwrap());
        cards.map(|card| &*card.text).collect()
    }

    #[test]
    fn what_was_removed_before_it_was_drawn_never_appears() {
        let mut shown = Shown::default();
        shown.add(sheet("a", false));
        assert!(shown.remove(|_| true));
        assert_eq!(shown.plan(), (vec![], vec![]));
        shown.add(sheet("b", false));
        shown.add(sheet("c", true));
        let (gone, new) = shown.plan();
        assert_eq!((gone, texts(&new)), (vec![], vec!["b", "c"]));
        // Each goes on its own, also while another one waits to be drawn.
        shown.add(sheet("d", false));
        let first = new[0].id;
        assert!(shown.remove(|sheet| sheet.id == first));
        let (gone, new) = shown.plan();
        assert_eq!((gone, texts(&new)), (vec![first], vec!["d"]));
        assert!(!shown.remove(|_| false));
        assert_eq!(shown.plan(), (vec![], vec![]));
    }
    #[test]
    fn a_window_is_elsewhere_once_it_moves_resizes_or_goes() {
        let was = at(10.0, 20.0, 400.0, 300.0);
        assert!(!moved(&was, Some(at(10.5, 20.0, 400.0, 300.0))));
        assert!(moved(&was, Some(at(14.0, 20.0, 400.0, 300.0))));
        assert!(moved(&was, Some(at(10.0, 20.0, 380.0, 300.0))));
        assert!(moved(&was, None));
    }
    #[test]
    fn a_click_removes_a_note_at_once_and_an_answer_when_it_can_be_read() {
        let long = "word ".repeat(20);
        let (note, answer) = (sheet(&long, false), sheet(&long, true));
        let after = |seconds| note.since + Duration::from_secs(seconds);
        assert!(note.gives_way(after(0)));
        assert!(!answer.gives_way(after(4)));
        assert!(answer.gives_way(after(6)));
        assert!(!sheet("Done.", true).gives_way(after(1)));
        assert!(sheet("Done.", true).gives_way(after(3)));
    }
    #[test]
    fn a_new_answer_takes_the_place_of_the_last_one() {
        let mut shown = Shown::default();
        shown.add(sheet("A note", false));
        shown.add(sheet("The first answer", true));
        assert!(shown.takes(false, &|| true));
        assert_eq!(texts(&shown.sheets), ["A note", "The first answer"]);
        assert!(shown.takes(true, &|| true));
        assert_eq!(texts(&shown.sheets), ["A note"]);
    }
    #[test]
    fn nothing_new_appears_for_a_request_that_was_stopped() {
        let mut shown = Shown::default();
        shown.add(sheet("The first answer", true));
        assert!(!shown.takes(true, &|| false));
        assert_eq!(texts(&shown.sheets), ["The first answer"]);
    }
    #[test]
    fn the_notes_together_are_an_answer() {
        let mut shown = Shown::default();
        shown.add(sheet("Pick a font here", false));
        shown.add(sheet("Then save it.", false));
        shown.add(sheet("An answer", true));
        assert_eq!(shown.notes(), "Pick a font here. Then save it.");
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn a_larger_answer_has_larger_words_and_breaks_its_lines_at_the_same_ones() {
        use AnswerSize::{Large, Medium, Small};
        let one = "Tuesday at 3.";
        let long = "The export is under File, below Share. ".repeat(5);
        let line = |text: &str, size: AnswerSize| native::size(text, size.widest(), Some(size));
        let small = line(one, Small);
        // Small is what answers were before they had a size.
        assert_eq!((Small.font(), Small.widest()), (17.0, 640.0));
        for size in [Medium, Large] {
            let times = size.font() / Small.font();
            let near = |a: f64, b: f64| (a / b - times).abs() < 0.1;
            let now = line(one, size);
            assert!(near(now.0, small.0) && near(now.1, small.1), "{now:?}");
            let (now, before) = (line(&long, size), line(&long, Small));
            assert!(near(now.1, before.1), "{now:?} {before:?}");
        }
        assert!(Small.font() < Medium.font() && Medium.font() < Large.font());
        // A note beside a drawing keeps its size.
        assert!(native::size(one, NOTE, None).1 < small.1);
    }
    #[test]
    fn an_answer_lies_low_in_the_middle_and_above_what_is_there() {
        let area = at(0.0, 0.0, 1000.0, 800.0);
        let size = (400.0, 40.0);
        let free = low(size, &area, &[]).unwrap();
        assert_eq!(free, at(300.0, 744.0, 400.0, 40.0));
        let note = at(350.0, 700.0, 200.0, 60.0);
        let above = low(size, &area, &[note]).unwrap();
        assert_eq!(above.x, 300.0);
        assert!(above.y + above.height < note.y);
        // Neither a small window nor one full of notes has room.
        assert_eq!(low(size, &at(0.0, 0.0, 410.0, 800.0), &[]), None);
        assert_eq!(low(size, &area, &[at(0.0, 100.0, 1000.0, 700.0)]), None);
    }
}
