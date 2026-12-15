//! A pretend Mac with a mail app, for tests.

use super::desktop::{Desktop, View, Window};
use super::safety::Row;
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
    /// Opens a second mail window, behind the first.
    pub second: bool,
}
#[derive(Clone, Default)]
pub struct Fake {
    pub mail: Arc<Mutex<Mail>>,
    reads: u32,
}

impl Desktop for Fake {
    fn windows(&mut self) -> Result<Vec<Window>, String> {
        let mail = self.mail.lock().unwrap();
        let window = |id, app: &str, title: &str, z| Window {
            id,
            pid: id,
            app: app.into(),
            title: title.into(),
            z,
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
                    } else if mail.composing {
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
    fn view(&mut self, window: &Window, _: bool, _: &str) -> Result<View, String> {
        self.reads += 1;
        let mail = self.mail.lock().unwrap();
        let elements: Vec<(&str, &str, &str)> = match (window.id, mail.composing) {
            (1, true) => vec![
                ("AXWindow", "New Message", ""),
                ("AXButton", "Send", ""),
                ("AXTextField", "To", &mail.recipient),
                ("AXTextArea", "Message body", &mail.body),
            ],
            (1, false) => vec![
                ("AXWindow", "Inbox", ""),
                ("AXButton", "New Message", ""),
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
            ..View::default()
        };
        for (id, (role, label, value)) in elements.into_iter().enumerate() {
            view.tree
                .push_str(&format!("- [{id}] {role} \"{label}\" = \"{value}\"\n"));
            view.rows.push(Row {
                id: id as u32,
                role: role.into(),
                label: label.into(),
                value: value.into(),
                ..Row::default()
            });
        }
        Ok(view)
    }
    fn open_app(&mut self, name: &str) -> Result<i64, String> {
        if name != "Mail" {
            return Err(format!("{name} is not installed"));
        }
        self.mail.lock().unwrap().open = true;
        Ok(1)
    }
    fn open_url(&mut self, _: &str) -> Result<(), String> {
        Err("no network".into())
    }
    fn press(&mut self, token: &str) -> Result<String, String> {
        let mut mail = self.mail.lock().unwrap();
        mail.pressed += 1;
        if !mail.broken.is_empty() {
            return Err(mail.broken.clone());
        }
        match (mail.composing, token.split(':').nth(1)) {
            (false, Some("1")) => mail.composing = true,
            (true, Some("1")) => {
                let message = format!("{}: {}", mail.recipient, mail.body);
                mail.sent.push(message);
                mail.composing = false;
            }
            (_, Some("2" | "3")) => {}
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
        match token.split(':').nth(1) {
            Some("2") => mail.recipient.push_str(text),
            Some("3") => mail.body.push_str(text),
            _ => return Err("no text field has focus".into()),
        }
        Ok("ok".into())
    }
    fn set(&mut self, token: &str, text: &str) -> Result<String, String> {
        let mut mail = self.mail.lock().unwrap();
        if token.ends_with(":2") {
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
    fn menu(&mut self, _: &Window, _: &[String]) -> Result<String, String> {
        Err("no such menu".into())
    }
    fn scroll(&mut self, _: &Window, _: Option<&str>, _: &str) -> Result<String, String> {
        Ok("ok".into())
    }
}
