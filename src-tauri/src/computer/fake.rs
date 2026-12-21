//! A pretend Mac with a mail app, for tests.

use super::desktop::{Desktop, Places, View, Window};
use super::safety::{Frame, Row};
use super::sound::Sound;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Mail {
    pub recipient: String,
    pub body: String,
    pub composing: bool,
    pub sent: Vec<String>,
    pub pressed: usize,
    /// The title of the window while a message is open, if not New Message.
    pub subject: String,
    pub open: bool,
    /// Whether Safari is in front.
    pub behind: bool,
    /// Why the next press fails.
    pub broken: String,
    /// How far the window was moved.
    pub moved: f64,
    /// Whether the app runs with its window closed, so only a click in the Dock shows one.
    pub closed: bool,
    /// Opens a second mail window, behind the first.
    pub second: bool,
}
/// An element: role, label, and place.
pub type Extra = (&'static str, &'static str, Frame);
type Event = Box<dyn FnOnce() + Send>;
type Hook = Arc<dyn Fn() + Send + Sync>;
#[derive(Clone, Default)]
pub struct Fake {
    pub mail: Arc<Mutex<Mail>>,
    /// How many times anyone asked for the windows.
    pub looks: Arc<Mutex<usize>>,
    /// The position of a song that plays in the mail window.
    pub song: Arc<Mutex<Option<u32>>>,
    pub media: Arc<Mutex<Vec<String>>>,
    /// How many the user chose with a slider in the mail window.
    pub quantity: Arc<Mutex<Option<u32>>>,
    /// How long the app has worked, in seconds, which it shows.
    pub clock: Arc<Mutex<Option<u32>>>,
    /// The lines of a log above everything else. A new one moves the others up.
    pub log: Arc<Mutex<Vec<String>>>,
    /// A plain text in the mail window, such as a price.
    pub text: Arc<Mutex<String>>,
    /// The apps that play sound.
    pub players: Arc<Mutex<Vec<String>>>,
    /// The addresses that were opened.
    pub urls: Arc<Mutex<Vec<String>>>,
    /// What starts when a window is read next, such as a dictation.
    pub start: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    /// What was done with windows and the mouse.
    pub acts: Arc<Mutex<Vec<String>>>,
    /// More elements of the mail window.
    pub extra: Arc<Mutex<Vec<Extra>>>,
    /// What happens between the decision to drag and the drag.
    pub during: Arc<Mutex<Option<Event>>>,
    pub sound: Arc<Mutex<Sound>>,
    /// The apps that show something from the menu bar.
    pub panels: Arc<Mutex<Vec<String>>>,
    /// How many elements a reading without words lists, like a driver that stops early.
    pub cut: Arc<Mutex<Option<usize>>>,
    /// The elements that were pressed, by their place in the mail window.
    pub presses: Arc<Mutex<Vec<String>>>,
    /// Whether New Message is a link, as on a web page, and how many readings after a press
    /// still show the window as it was before.
    pub link: Arc<Mutex<Option<u32>>>,
    behind: Arc<Mutex<u32>>,
    /// How many readings after those show a page that is still loading.
    pub between: Arc<Mutex<u32>>,
    loading: Arc<Mutex<u32>>,
    /// What happens when something is pressed.
    pub on_press: Arc<Mutex<Option<Event>>>,
    /// How many times a window was read.
    pub viewed: Arc<Mutex<u32>>,
    /// Called at every reading of a window.
    pub on_view: Arc<Mutex<Option<Hook>>>,
    /// How many times a reading did not wait for the last action.
    pub hurries: Arc<Mutex<u32>>,
    /// Whether the next reading comes too early for what a press opened.
    hurried: bool,
    opened: bool,
    reads: u32,
}

/// The number of the element without the lines of the log before it.
fn place(token: &str) -> Option<String> {
    let (snapshot, id) = token.split_once(':')?;
    let first: u32 = snapshot.split_once('+')?.1.parse().ok()?;
    Some((id.parse::<u32>().ok()?.checked_sub(first)?).to_string())
}
impl Desktop for Fake {
    fn hurry(&mut self) {
        *self.hurries.lock().unwrap() += 1;
        self.hurried = true;
    }
    fn windows(&mut self) -> Result<Vec<Window>, String> {
        *self.looks.lock().unwrap() += 1;
        let mail = self.mail.lock().unwrap();
        let window = |id, app: &str, title: &str, z| Window {
            id,
            pid: id,
            app: app.into(),
            title: title.into(),
            z,
            bounds: Frame {
                x: 100.0 + mail.moved,
                y: 50.0,
                width: 800.0,
                height: 600.0,
            },
        };
        let mut windows = vec![window(2, "Safari", "Start Page", 1)];
        if mail.second {
            let mut other = window(3, "Mail", "Drafts", 0);
            other.pid = 1;
            windows.push(other);
        }
        if mail.open {
            windows.insert(
                usize::from(mail.behind),
                window(
                    1,
                    "Mail",
                    if mail.composing && !mail.subject.is_empty() {
                        &mail.subject
                    } else if *self.behind.lock().unwrap() == 0 && *self.loading.lock().unwrap() > 0
                    {
                        "Loading"
                    } else if mail.composing != (*self.behind.lock().unwrap() > 0) {
                        "New Message"
                    } else {
                        "Inbox"
                    },
                    2,
                ),
            );
        }
        Ok(windows)
    }
    fn view(
        &mut self,
        window: &Window,
        image: bool,
        _: &str,
        query: Option<&str>,
    ) -> Result<View, String> {
        self.reads += 1;
        *self.viewed.lock().unwrap() += 1;
        if let Some(event) = self.on_view.lock().unwrap().clone() {
            event();
        }
        if let Some(start) = self.start.lock().unwrap().take() {
            start.store(true, SeqCst);
        }
        let mail = self.mail.lock().unwrap();
        let link = *self.link.lock().unwrap();
        let late = {
            let mut behind = self.behind.lock().unwrap();
            let late = *behind > 0 || self.hurried && self.opened;
            (self.hurried, self.opened) = (false, false);
            *behind = behind.saturating_sub(1);
            late
        };
        let between = !late && {
            let mut loading = self.loading.lock().unwrap();
            let between = *loading > 0;
            *loading = loading.saturating_sub(1);
            between
        };
        let composing = mail.composing != late;
        let elements: Vec<(&str, &str, &str)> = match (window.id, composing) {
            (1, _) if between => vec![("AXWindow", "Loading", "")],
            (1, true) => vec![
                ("AXWindow", "New Message", ""),
                ("AXButton", "Send", ""),
                ("AXTextField", "To", &mail.recipient),
                ("AXTextArea", "Message body", &mail.body),
            ],
            (1, false) => vec![
                ("AXWindow", "Inbox", ""),
                (
                    if link.is_some() { "AXLink" } else { "AXButton" },
                    "New Message",
                    "",
                ),
                ("AXRow", "Maya Ortiz: Lunch on Friday?", ""),
                (
                    "AXRow",
                    "Northwind: Invoice 1042, total $318.40, due December 20",
                    "",
                ),
            ],
            _ => vec![
                ("AXWindow", "Start Page", ""),
                ("AXTextField", "Search or enter website name", ""),
            ],
        };
        let mut view = View {
            snapshot: format!("s{:08x}", self.reads),
            image: image.then(|| "a picture".into()),
            // The picture has half the size of the window.
            size: (400.0, 300.0),
            bounds: window.bounds,
            query: query.map(str::to_string),
            ..View::default()
        };
        let position;
        let mut elements = elements;
        if let Some(seconds) = self.song.lock().unwrap().as_mut() {
            *seconds += 1;
            position = format!("0:{seconds:02}");
            elements.push(("AXSlider", "Position", &position));
            elements.push(("AXStaticText", "", &position));
        }
        let quantity = *self.quantity.lock().unwrap();
        let quantity = quantity.map(|number| number.to_string());
        if let Some(quantity) = &quantity {
            elements.push(("AXSlider", "Quantity", quantity));
        }
        let worked;
        let clock = *self.clock.lock().unwrap();
        if let Some(seconds) = clock {
            worked = format!("Working for {}m {}s", seconds / 60, seconds % 60);
            elements.push(("AXStaticText", "", &worked));
        }
        let text = self.text.lock().unwrap().clone();
        if !text.is_empty() {
            elements.push(("AXStaticText", "", &text));
        }
        let log = self.log.lock().unwrap().clone();
        for line in &log {
            elements.insert(0, ("AXStaticText", "", line));
        }
        // The other elements keep their places and get other numbers.
        let first = log.len();
        view.snapshot = format!("{}+{first}", view.snapshot);
        let cut = *self.cut.lock().unwrap();
        for (id, (role, label, value)) in elements.into_iter().enumerate() {
            // The driver keeps the numbers of the elements that it leaves out.
            let words = format!("{label} {value}").to_lowercase();
            let matches = |query: &str| words.contains(&query.to_lowercase());
            let shown = match query {
                Some(query) => role == "AXWindow" || matches(query),
                None => cut.is_none_or(|cut| id < cut),
            };
            if !shown {
                view.partial = true;
                continue;
            }
            view.tree
                .push_str(&format!("- [{id}] {role} \"{label}\" = \"{value}\"\n"));
            view.rows.push(Row {
                id: id as u32,
                role: role.into(),
                label: label.into(),
                value: value.into(),
                // The fourth element is below the visible part of the window.
                frame: Frame {
                    x: 120.0 + mail.moved,
                    y: if id < first {
                        40.0 - 20.0 * id as f64
                    } else {
                        60.0 + 250.0 * (id - first) as f64
                    },
                    width: 100.0,
                    height: 20.0,
                },
                ..Row::default()
            });
        }
        for (role, label, frame) in self.extra.lock().unwrap().iter() {
            let id = view.rows.len() as u32;
            view.tree
                .push_str(&format!("- [{id}] {role} \"{label}\"\n"));
            view.rows.push(Row {
                id,
                role: (*role).into(),
                label: (*label).into(),
                frame: *frame,
                ..Row::default()
            });
        }
        Ok(view)
    }
    fn open_app(&mut self, name: &str) -> Result<i64, String> {
        if name != "Mail" {
            return Err(format!("{name} is not installed"));
        }
        let mut mail = self.mail.lock().unwrap();
        mail.open = !mail.closed;
        Ok(1)
    }
    fn activate(&mut self, name: &str) -> Result<(), String> {
        if name != "Mail" {
            return Err(format!("{name} is not installed"));
        }
        let mut mail = self.mail.lock().unwrap();
        (mail.open, mail.behind) = (true, false);
        Ok(())
    }
    fn reopen_app(&mut self, _: &str) -> Result<(), String> {
        self.mail.lock().unwrap().open = true;
        Ok(())
    }
    fn raise(&mut self, window: &Window) -> Result<(), String> {
        self.mail.lock().unwrap().behind = window.id != 1;
        Ok(())
    }
    fn open_url(&mut self, url: &str) -> Result<(), String> {
        self.urls.lock().unwrap().push(url.into());
        Err("no network".into())
    }
    fn opener(&mut self, _: &str) -> Option<String> {
        Some("Safari".into())
    }
    fn press(&mut self, token: &str) -> Result<String, String> {
        let mut mail = self.mail.lock().unwrap();
        mail.pressed += 1;
        let pressed = place(token).unwrap_or_default();
        self.presses.lock().unwrap().push(pressed);
        if let Some(late) = *self.link.lock().unwrap() {
            *self.behind.lock().unwrap() = late;
            *self.loading.lock().unwrap() = *self.between.lock().unwrap();
        }
        if let Some(event) = self.on_press.lock().unwrap().take() {
            event();
        }
        if !mail.broken.is_empty() {
            return Err(mail.broken.clone());
        }
        match (mail.composing, place(token).as_deref()) {
            (false, Some("1")) => (mail.composing, self.opened) = (true, true),
            (true, Some("1")) => {
                let message = format!("{}: {}", mail.recipient, mail.body);
                mail.sent.push(message);
                mail.composing = false;
            }
            (_, Some("2" | "3")) => {}
            (_, Some("4")) if self.quantity.lock().unwrap().is_some() => {
                *self.quantity.lock().unwrap().as_mut().unwrap() += 1;
            }
            (_, Some("4")) if !self.extra.lock().unwrap().is_empty() => {}
            _ => return Err("nothing happens".into()),
        }
        Ok("ok".into())
    }
    fn type_text(
        &mut self,
        _: &Window,
        token: &str,
        text: &str,
        _: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        std::thread::sleep(Duration::from_millis(20));
        let mut mail = self.mail.lock().unwrap();
        match place(token).as_deref() {
            Some("2") => mail.recipient.push_str(text),
            Some("3") => mail.body.push_str(text),
            _ => return Err("no text field has focus".into()),
        }
        Ok("ok".into())
    }
    fn set(&mut self, token: &str, text: &str) -> Result<String, String> {
        let mut mail = self.mail.lock().unwrap();
        if place(token).as_deref() == Some("2") {
            mail.recipient = text.into()
        } else {
            mail.body = text.into()
        }
        Ok("ok".into())
    }
    fn key(
        &mut self,
        _: &Window,
        _: Option<&str>,
        _: &[String],
        _: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        Ok("sent, not confirmed".into())
    }
    fn double(&mut self, token: &str) -> Result<String, String> {
        self.acts.lock().unwrap().push(format!("double {token}"));
        Ok("ok".into())
    }
    fn context(&mut self, token: &str) -> Result<String, String> {
        self.acts.lock().unwrap().push(format!("context {token}"));
        Ok("ok".into())
    }
    fn drag(&mut self, window: &Window, ends: &Places) -> Result<String, String> {
        // The real one takes a picture first, and much can happen meanwhile.
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        let view = self.view(window, true, "conch-check", None)?;
        let (from, to) = ends(&view)?;
        let drag = format!("drag {},{} to {},{}", from.0, from.1, to.0, to.1);
        self.acts.lock().unwrap().push(drag);
        Ok("ok".into())
    }
    fn picture(&mut self, window: Option<&Window>, _: &Path) -> Result<(), String> {
        let what = window.map_or("the screen".into(), |window| window.id.to_string());
        self.acts.lock().unwrap().push(format!("picture of {what}"));
        Ok(())
    }
    fn place(&mut self, window: &Window, to: &Frame) -> Result<String, String> {
        let place = format!(
            "place {} at {:.0},{:.0} {:.0}x{:.0}",
            window.id, to.x, to.y, to.width, to.height
        );
        self.acts.lock().unwrap().push(place);
        Ok("ok".into())
    }
    fn showing(&mut self) -> Result<Vec<String>, String> {
        let main = self.screens()[0];
        let windows = self.windows()?.into_iter();
        let windows = windows.filter(|it| super::ink::shared(&it.bounds, &main) > 0.0);
        let panels = self.panels.lock().unwrap().clone();
        Ok(windows.map(|window| window.app).chain(panels).collect())
    }
    fn screens(&mut self) -> Vec<Frame> {
        let screen = |x, y, width, height| Frame {
            x,
            y,
            width,
            height,
        };
        vec![
            screen(0.0, 25.0, 1000.0, 800.0),
            screen(1000.0, 0.0, 500.0, 400.0),
        ]
    }
    fn sound(&mut self) -> Result<Sound, String> {
        Ok(*self.sound.lock().unwrap())
    }
    fn set_sound(&mut self, to: &Sound) -> Result<Sound, String> {
        let mut sound = self.sound.lock().unwrap();
        sound.level = to.level.or(sound.level);
        sound.muted = to.muted.or(sound.muted);
        Ok(*sound)
    }
    fn media(&mut self, action: &str) -> Result<String, String> {
        self.media.lock().unwrap().push(action.into());
        Ok("sent, not confirmed".into())
    }
    fn players(&mut self) -> Option<Vec<String>> {
        Some(self.players.lock().unwrap().clone())
    }
    fn menu(&mut self, _: &Window, _: &[String]) -> Result<String, String> {
        Err("no such menu".into())
    }
    fn scroll(&mut self, _: &Window, _: Option<&str>, _: &str) -> Result<String, String> {
        Ok("ok".into())
    }
}
