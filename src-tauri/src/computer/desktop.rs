//! The Mac: reads windows and sends input through Cua Driver.

use super::{
    driver,
    safety::{Frame, Row, text_field},
    sound::Sound,
    trace,
};
use crate::log;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// The longest wait for the driver to take a call and answer it.
const ANSWER: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 20 });

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub id: i64,
    pub pid: i64,
    pub app: String,
    pub title: String,
    pub z: i64,
    pub bounds: Frame,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub snapshot: String,
    /// The window as text for the model. On-screen words can imitate its format.
    pub tree: String,
    /// The same elements as data, which on-screen words cannot imitate.
    pub rows: Vec<Row>,
    pub image: Option<String>,
    /// The size of `image` in pixels.
    pub size: (f64, f64),
    /// Where the window is.
    pub bounds: Frame,
    /// Whether the driver read less than the whole window.
    pub partial: bool,
    /// The words that the elements had to contain, when only those were read.
    pub query: Option<String>,
}

/// The two places of a drag in a view.
pub type Places<'a> = dyn Fn(&View) -> Result<((f64, f64), (f64, f64)), String> + 'a;
pub trait Desktop: Send {
    /// Ordinary windows on the current Space, front first.
    fn windows(&mut self) -> Result<Vec<Window>, String>;
    /// `reader` keeps separate readings apart, so a check does not expire the ids the model is using.
    /// With `query`, only the elements that contain those words are read, with what holds them.
    fn view(
        &mut self,
        window: &Window,
        image: bool,
        reader: &str,
        query: Option<&str>,
    ) -> Result<View, String>;
    /// Starts an app, or finds it when it runs. Returns its process.
    fn open_app(&mut self, name: &str) -> Result<i64, String>;
    /// Does what a click in the Dock does, which gives a running app without a window one.
    fn reopen_app(&mut self, name: &str) -> Result<(), String>;
    /// Starts an app, or finds it when it runs, and brings it to the front at once, as macOS does.
    fn activate(&mut self, name: &str) -> Result<(), String>;
    /// Puts a window in front of all others.
    fn raise(&mut self, window: &Window) -> Result<(), String>;
    fn open_url(&mut self, url: &str) -> Result<(), String>;
    /// The app that opens `url`, or nothing when macOS does not tell.
    fn opener(&mut self, url: &str) -> Option<String>;
    fn press(&mut self, token: &str) -> Result<String, String>;
    fn double(&mut self, token: &str) -> Result<String, String>;
    /// Opens the menu that a click with the right button opens.
    fn context(&mut self, token: &str) -> Result<String, String>;
    /// Drags from one place on the screen to another, both in `window`. `ends` gets the window as
    /// it is right before that and gives the two places, or the reason not to drag.
    fn drag(&mut self, window: &Window, ends: &Places) -> Result<String, String>;
    /// Writes a picture of a window, or of the whole main screen, into a file.
    fn picture(&mut self, window: Option<&Window>, file: &Path) -> Result<(), String>;
    /// Moves a window and gives it another size.
    fn place(&mut self, window: &Window, to: &Frame) -> Result<String, String>;
    /// The part of each screen that windows can use, the main one first.
    fn screens(&mut self) -> Vec<Frame>;
    /// The apps that show anything on the main screen, also what hangs from the menu bar.
    fn showing(&mut self) -> Result<Vec<String>, String>;
    /// Types at the cursor of an element. Input can need preparation, such as a second attempt
    /// or the keyboard, and `go` says whether it may still be sent after that.
    fn type_text(
        &mut self,
        window: &Window,
        token: &str,
        text: &str,
        go: &dyn Fn() -> bool,
    ) -> Result<String, String>;
    fn set(&mut self, token: &str, text: &str) -> Result<String, String>;
    fn key(
        &mut self,
        window: &Window,
        token: Option<&str>,
        keys: &[String],
        go: &dyn Fn() -> bool,
    ) -> Result<String, String>;
    fn menu(&mut self, window: &Window, path: &[String]) -> Result<String, String>;
    fn scroll(
        &mut self,
        window: &Window,
        token: Option<&str>,
        direction: &str,
    ) -> Result<String, String>;
    /// Plays, pauses, or skips what plays on this Mac, in whatever window that is.
    fn media(&mut self, action: &str) -> Result<String, String>;
    /// The other apps that play sound now, or nothing when macOS does not tell.
    fn players(&mut self) -> Option<Vec<String>>;
    /// The sound of the output that macOS uses now.
    fn sound(&mut self) -> Result<Sound, String>;
    /// Changes what `to` has and returns how it is then.
    fn set_sound(&mut self, to: &Sound) -> Result<Sound, String>;
    /// The next reading need not wait for what the last action opens.
    fn hurry(&mut self);
    /// Ends the connection to the driver until the next call.
    fn rest(&mut self) {}
}

struct Link {
    child: Child,
    /// Lines for the driver. A thread writes them, so a driver that stopped reading cannot
    /// block a call for longer than `ANSWER`.
    input: Sender<String>,
    replies: Receiver<Value>,
    next: u64,
    /// Sets its sessions apart from those of every other connection. The driver refuses a session
    /// that another one has, and then Conch would see nothing of any window.
    name: String,
}
impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Cua {
    link: Option<Link>,
    /// Takes the keyboard from the widget and gives it back.
    keyboard: Option<Keyboard>,
    /// Whether actions skip the wait of the driver for what they open.
    quick: Box<dyn Fn() -> bool + Send>,
    /// When the last action that skipped it was sent.
    acted: Option<Instant>,
}
impl Default for Cua {
    fn default() -> Self {
        Self {
            link: None,
            keyboard: None,
            quick: Box::new(|| false),
            acted: None,
        }
    }
}
/// Called with true before keys are sent to the app in front, and with false afterwards.
/// Returns whether it is done.
pub type Keyboard = Box<dyn Fn(bool) -> bool + Send>;
/// How long the driver waits after an action for a new window, menu, dialog, or app in front.
const CATCH_UP: Duration = Duration::from_millis(300);
/// A call that takes this long goes into the log.
const SLOW: Duration = Duration::from_secs(1);
/// The actions whose wait the driver can skip.
const SKIPS: [&str; 8] = [
    "click",
    "double_click",
    "right_click",
    "drag",
    "press_key",
    "hotkey",
    "set_value",
    "scroll",
];
/// What reads the screen, and has to see what the last action opened.
const READS: [&str; 3] = ["list_windows", "get_window_state", "get_desktop_state"];

impl Cua {
    /// A driver that sends keys while `keyboard` keeps them away from the widget, and that
    /// skips the wait after each action while `quick` says so.
    pub fn new(keyboard: Keyboard, quick: Box<dyn Fn() -> bool + Send>) -> Self {
        Self {
            keyboard: Some(keyboard),
            quick,
            ..Self::default()
        }
    }
    /// Brings the window to the front for input that goes wherever the keyboard is. The
    /// widget holds it while the user types there, so it would take the keys.
    fn act_in_front(
        &mut self,
        tool: &str,
        window: &Window,
        mut arguments: Value,
        go: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        arguments["delivery_mode"] = json!("foreground");
        arguments["window_id"] = json!(window.id);
        let lend = |keyboard: &Option<Keyboard>, taken| {
            keyboard.as_ref().is_none_or(|keyboard| keyboard(taken))
        };
        let result = if !lend(&self.keyboard, true) {
            Err("the widget did not give up the keyboard".into())
        } else if !go() {
            Err("the user stopped it or turned to something else".into())
        } else {
            self.ask(tool, arguments)
        };
        lend(&self.keyboard, false);
        finish(result?)
    }
    fn connect(&self) -> Result<Link, String> {
        let program = driver::program().ok_or("Cua Driver is not installed")?;
        let mut link = Link::start(driver::command(&program).arg("mcp"))?;
        link.request(
            "initialize",
            json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"conch","version":env!("CARGO_PKG_VERSION")}}),
        )?;
        link.send(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(link)
    }
    /// Calls a tool and returns its answer, also when that is a refusal.
    fn ask(&mut self, tool: &str, mut arguments: Value) -> Result<Value, String> {
        // Actions in a row need not wait for each other. A reading waits for the last one.
        if READS.contains(&tool)
            && let Some(acted) = self.acted.take()
        {
            std::thread::sleep(CATCH_UP.saturating_sub(acted.elapsed()));
        }
        if SKIPS.contains(&tool) && (self.quick)() {
            arguments["post_action_wait"] = json!("none");
            self.acted = Some(Instant::now());
        }
        if self.link.is_none() {
            let start = Instant::now();
            self.link = Some(self.connect()?);
            let took = start.elapsed().as_millis();
            log::info(
                "computer use",
                &format!("Connected to Cua Driver in {took} ms"),
            );
        }
        if let (Some(session), Some(link)) = (arguments["session"].as_str(), &self.link) {
            arguments["session"] = json!(format!("{session}-{}", &link.name[..8]));
        }
        let start = Instant::now();
        let reply = self
            .link
            .as_mut()
            .unwrap()
            .request("tools/call", json!({"name":tool,"arguments":arguments}));
        let took = start.elapsed();
        match &reply {
            Err(error) => {
                self.link = None;
                let error = trace::plain(error);
                log::warn("computer use", &format!("Cua Driver, {tool}: {error}"));
            }
            Ok(result) if failure(result).is_some() => {
                let found = &result["structuredContent"];
                let code = [&found["code"], &found["error"]["code"]];
                let code = code.into_iter().find_map(Value::as_str);
                let code = code.unwrap_or("no code");
                // A reading gets only numbers and searched words, which stand in quotes, so its
                // refusal says nothing of the window.
                let why = READS.contains(&tool).then(|| trace::plain(&text(result)));
                let why = why.filter(|why| !why.is_empty());
                let message = format!("Cua Driver refused {tool}: {code}");
                log::record(log::Level::Warn, "computer use", &message, why.as_deref());
            }
            Ok(_) if took >= SLOW => {
                let took = took.as_millis();
                log::warn(
                    "computer use",
                    &format!("Cua Driver took {took} ms for {tool}"),
                );
            }
            Ok(_) => {}
        }
        reply
    }
    fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let result = self.ask(tool, arguments)?;
        match failure(&result) {
            Some(error) => Err(error),
            None => Ok(result),
        }
    }
    /// Reports whether Cua Driver may control the Mac and see the screen.
    pub fn permissions(&mut self) -> Result<(bool, bool), String> {
        let result = self.call("check_permissions", json!({"prompt":false}))?;
        let granted = &result["structuredContent"];
        Ok((
            granted["accessibility"] == true,
            granted["screen_recording"] == true,
        ))
    }
    fn act(&mut self, tool: &str, arguments: Value) -> Result<String, String> {
        finish(self.ask(tool, arguments)?)
    }
}

fn failure(result: &Value) -> Option<String> {
    let refused = result["structuredContent"]["effect"] == "refused";
    let said = || text(result).chars().take(400).collect::<String>();
    (result["isError"] == true || refused).then(|| format!("{}{}", trace::DRIVER, said()))
}
/// Whether the driver sent nothing and asks for the window to come to the front. Electron web
/// content says so only with the code `background_unavailable`, which the driver gives before it
/// sends anything.
fn needs_front(result: &Value) -> bool {
    let found = &result["structuredContent"];
    let code = [&found["code"], &found["error"]["code"]];
    let unavailable = code.iter().any(|code| *code == "background_unavailable");
    unavailable
        || found["effect"] == "refused" && found["escalation"]["recommended"] == "foreground"
}
fn finish(result: Value) -> Result<String, String> {
    if let Some(error) = failure(&result) {
        return Err(error);
    }
    Ok(match result["structuredContent"]["effect"].as_str() {
        Some("unverifiable") => trace::UNSURE.into(),
        _ => "ok".into(),
    })
}

impl Link {
    fn start(command: &mut Command) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Cannot start Cua Driver: {error}"))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (send, replies) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(reply) = serde_json::from_str(&line)
                    && send.send(reply).is_err()
                {
                    break;
                }
            }
        });
        let (input, lines) = channel::<String>();
        std::thread::spawn(move || {
            for line in lines {
                if writeln!(stdin, "{line}")
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            replies,
            next: 0,
            name: uuid::Uuid::new_v4().simple().to_string(),
        })
    }
    fn send(&self, value: &Value) -> Result<(), String> {
        let sent = self.input.send(value.to_string());
        sent.map_err(|_| "Cua Driver stopped".into())
    }
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let start = Instant::now();
        loop {
            let reply = self
                .replies
                .recv_timeout(ANSWER.saturating_sub(start.elapsed()))
                .map_err(|_| "Cua Driver did not answer")?;
            if reply["id"] == id {
                return match reply["error"]["message"].as_str() {
                    Some(message) => Err(format!("{}{message}", trace::DRIVER)),
                    None => Ok(reply["result"].clone()),
                };
            }
        }
    }
}

fn text(result: &Value) -> String {
    let parts = result["content"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    parts
        .iter()
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Adds the element, or the window when there is none.
fn aimed(window: &Window, token: Option<&str>, mut arguments: Value) -> Value {
    match token {
        Some(token) => arguments["element_token"] = json!(token),
        None => {
            arguments["pid"] = json!(window.pid);
            arguments["window_id"] = json!(window.id);
        }
    }
    arguments
}

const BOUNDS: [&str; 4] = ["x", "y", "width", "height"];
fn frame(value: &Value, names: [&str; 4]) -> Frame {
    let [x, y, width, height] = names.map(|name| value[name].as_f64().unwrap_or_default());
    Frame {
        x,
        y,
        width,
        height,
    }
}
fn row(element: &Value) -> Option<Row> {
    let field = element["role"].as_str().is_some_and(text_field);
    let value = element["value"].as_str().unwrap_or_default();
    let identifier = element["automation_id"].as_str().unwrap_or_default();
    let mut names: Vec<&str> = vec![];
    for key in ["title", "description", "placeholder", "label"] {
        if let Some(name) = element[key].as_str()
            && !names.contains(&name)
            // The driver names an element without a name after its identifier, or a field
            // after what it holds.
            && (key != "label" || name != identifier && (name != value || !field))
        {
            names.push(name);
        }
    }
    let secure = element["subrole"] == "AXSecureTextField";
    Some(Row {
        id: element["element_index"].as_u64()?.try_into().ok()?,
        role: if secure {
            "AXSecureTextField"
        } else {
            element["role"].as_str()?
        }
        .into(),
        label: names
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        identifier: identifier.into(),
        value: value.into(),
        frame: frame(&element["frame"], ["x", "y", "w", "h"]),
    })
}

impl Desktop for Cua {
    fn windows(&mut self) -> Result<Vec<Window>, String> {
        let result = self.call("list_windows", json!({"on_screen_only":true}))?;
        let mut windows: Vec<Window> = result["structuredContent"]["windows"]
            .as_array()
            .ok_or("Cua Driver listed no windows")?
            .iter()
            .filter(|window| {
                window["layer"] == 0
                    && window["kind"].is_null()
                    && window["bounds"]["height"].as_f64().unwrap_or(0.0) > 60.0
                    && window["pid"] != std::process::id()
            })
            .map(|window| Window {
                id: window["window_id"].as_i64().unwrap_or_default(),
                pid: window["pid"].as_i64().unwrap_or_default(),
                app: window["app_name"].as_str().unwrap_or_default().into(),
                title: window["title"].as_str().unwrap_or_default().into(),
                z: window["z_index"].as_i64().unwrap_or_default(),
                bounds: frame(&window["bounds"], BOUNDS),
            })
            .collect();
        windows.sort_by_key(|window| -window.z);
        Ok(windows)
    }
    fn view(
        &mut self,
        window: &Window,
        image: bool,
        reader: &str,
        query: Option<&str>,
    ) -> Result<View, String> {
        let mut reading = json!({
            "pid": window.pid, "window_id": window.id, "session": reader, "max_elements": 600,
            "timeout_ms": 2500, "include_screenshot": image, "tree_format": "both", "screenshot_format": "jpeg", "max_dimension": 1400,
        });
        if let Some(query) = query {
            // Elements that do not match cost nothing, so the whole window is searched.
            reading["query"] = json!(query);
        }
        let result = self.call("get_window_state", reading)?;
        let found = &result["structuredContent"];
        let tree = found["tree_markdown"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| text(&result));
        if found["degraded"] == true && !tree.contains("- [") && !image {
            let reason = found["degraded_reason"]
                .as_str()
                .unwrap_or("the window could not be read");
            let reason: String = reason.chars().take(200).collect();
            let message = "Cua Driver could not read a window";
            let why = trace::plain(&reason);
            log::record(log::Level::Warn, "computer use", message, Some(&why));
            return Err(format!("{}{reason}", trace::DRIVER));
        }
        let parts = result["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        Ok(View {
            snapshot: found["snapshot_id"].as_str().unwrap_or_default().into(),
            rows: found["elements"]
                .as_array()
                .map(|all| all.iter().filter_map(row).collect())
                .unwrap_or_default(),
            tree,
            // Only a reading with a picture tells where the window is.
            bounds: if found["window_bounds"].is_object() {
                frame(&found["window_bounds"], BOUNDS)
            } else {
                window.bounds
            },
            size: (
                found["screenshot_width"].as_f64().unwrap_or_default(),
                found["screenshot_height"].as_f64().unwrap_or_default(),
            ),
            // `elements_complete` is also false for a whole window, so it says nothing.
            partial: found["truncated"] == true,
            query: query.map(str::to_string),
            image: parts
                .iter()
                .find_map(|part| part["data"].as_str())
                .map(str::to_string),
        })
    }
    fn open_app(&mut self, name: &str) -> Result<i64, String> {
        let result = self.call("launch_app", json!({"name":name}))?;
        result["structuredContent"]["pid"]
            .as_i64()
            .ok_or(format!("{name:?} did not open"))
    }
    fn activate(&mut self, name: &str) -> Result<(), String> {
        // A name that starts with a dash would be read as an option.
        if name.is_empty() || name.starts_with('-') {
            return Err(format!("{name:?} is no app"));
        }
        run_open(&["-a", name]).map_err(|_| format!("{name:?} did not open"))
    }
    fn reopen_app(&mut self, name: &str) -> Result<(), String> {
        let result = self.call("launch_app", json!({"name":name}))?;
        let bundle = result["structuredContent"]["bundle_id"].as_str();
        let bundle = bundle.ok_or(format!("{name:?} did not open"))?;
        run_open(&["-b", bundle]).map_err(|_| format!("{name:?} did not open"))
    }
    fn raise(&mut self, window: &Window) -> Result<(), String> {
        let window = json!({"pid":window.pid,"window_id":window.id});
        self.call("bring_to_front", window).map(drop)
    }
    fn open_url(&mut self, url: &str) -> Result<(), String> {
        // A parsed address starts with its scheme, so `open` cannot read it as an option.
        let url = tauri::Url::parse(url).map_err(|_| "that is not a web address")?;
        run_open(&[url.as_str()]).map_err(|_| "the link did not open".into())
    }
    fn press(&mut self, token: &str) -> Result<String, String> {
        self.act("click", json!({"element_token":token}))
    }
    fn double(&mut self, token: &str) -> Result<String, String> {
        self.act("double_click", json!({"element_token":token}))
    }
    fn context(&mut self, token: &str) -> Result<String, String> {
        self.act("right_click", json!({"element_token":token}))
    }
    fn drag(&mut self, window: &Window, ends: &Places) -> Result<String, String> {
        // The driver counts in the pixels of its last picture of the window.
        let reader = "conch-check";
        let picture = self.view(window, true, reader, None)?;
        let bounds = &picture.bounds;
        if picture.size.0 <= 0.0 || bounds.width <= 0.0 {
            return Err("the window has no picture to drag in".into());
        }
        let scale = picture.size.0 / bounds.width;
        let pixel = |at: (f64, f64)| ((at.0 - bounds.x) * scale, (at.1 - bounds.y) * scale);
        let (from, to) = ends(&picture)?;
        let (from, to) = (pixel(from), pixel(to));
        self.act(
            "drag",
            json!({
                "pid": window.pid, "window_id": window.id, "session": reader,
                "from_x": from.0, "from_y": from.1, "to_x": to.0, "to_y": to.1,
            }),
        )
    }
    fn picture(&mut self, window: Option<&Window>, file: &Path) -> Result<(), String> {
        // The picture that the model saw keeps its own reader, so its places stay right.
        let (tool, arguments) = match window {
            Some(window) => (
                "get_window_state",
                json!({
                    "pid": window.pid, "window_id": window.id, "session": "conch-shot",
                    "include_accessibility_tree": false, "display_only": true,
                    "max_image_dimension": 0, "screenshot_out_file": file,
                }),
            ),
            None => (
                "get_desktop_state",
                json!({"session":"conch-shot","max_image_dimension":0,"screenshot_out_file":file}),
            ),
        };
        self.call(tool, arguments)?;
        let written = std::fs::metadata(file).is_ok_and(|file| file.len() > 0);
        written.then_some(()).ok_or("there is no picture".into())
    }
    fn place(&mut self, window: &Window, to: &Frame) -> Result<String, String> {
        let [x, y, width, height] = [to.x, to.y, to.width, to.height].map(f64::round);
        self.act(
            "set_window_frame",
            json!({
                "pid": window.pid, "window_id": window.id,
                "x": x, "y": y, "width": width, "height": height,
            }),
        )
    }
    fn screens(&mut self) -> Vec<Frame> {
        native::screens()
    }
    fn showing(&mut self) -> Result<Vec<String>, String> {
        let apps = super::shot::showing();
        // There is always something, such as the menu bar.
        let some = (!apps.is_empty()).then_some(apps);
        some.ok_or("Conch cannot tell what is on the screen".into())
    }
    fn type_text(
        &mut self,
        window: &Window,
        token: &str,
        text: &str,
        go: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        let arguments =
            json!({"element_token":token,"text":text,"literal":true,"post_action_wait":"none"});
        let result = self.ask("type_text", arguments.clone())?;
        // Electron apps refuse text while they are in the background. Any other failure can
        // have typed a part of it, so only this one is tried again.
        if !(needs_front(&result) && go()) {
            return finish(result);
        }
        self.act_in_front("type_text", window, arguments, go)
    }
    fn set(&mut self, token: &str, text: &str) -> Result<String, String> {
        self.act("set_value", json!({"element_token":token,"value":text}))
    }
    fn key(
        &mut self,
        window: &Window,
        token: Option<&str>,
        keys: &[String],
        go: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        let (tool, pressed) = match keys {
            [key] => ("press_key", json!({"key":key})),
            _ => ("hotkey", json!({"keys":keys})),
        };
        let mut arguments = aimed(window, token, pressed);
        // Escape stays in the background, because Conch takes it as Stop.
        if keys.iter().any(|key| key == "escape") {
            arguments["window_id"] = json!(window.id);
            return self.act(tool, arguments);
        }
        self.act_in_front(tool, window, arguments, go)
    }
    fn menu(&mut self, window: &Window, path: &[String]) -> Result<String, String> {
        self.act(
            "invoke_menu",
            json!({"pid":window.pid,"window_id":window.id,"path":path}),
        )
    }
    fn scroll(
        &mut self,
        window: &Window,
        token: Option<&str>,
        direction: &str,
    ) -> Result<String, String> {
        self.act(
            "scroll",
            aimed(window, token, json!({"direction":direction,"amount":8})),
        )
    }
    fn media(&mut self, action: &str) -> Result<String, String> {
        let playing = native::players().map(|players| !players.is_empty());
        media(action, playing, native::media_key)
    }
    fn players(&mut self) -> Option<Vec<String>> {
        native::players()
    }
    fn sound(&mut self) -> Result<Sound, String> {
        native::sound().ok_or("the Mac has no sound output".into())
    }
    fn set_sound(&mut self, to: &Sound) -> Result<Sound, String> {
        if !native::set_sound(to) {
            return Err("macOS did not change the sound".into());
        }
        // Some outputs take a moment, and some know only a few steps.
        let start = Instant::now();
        loop {
            let now = self.sound()?;
            let near = |level: f64| now.level.is_some_and(|it| (it - level).abs() < 0.01);
            let done = to.level.is_none_or(near) && (to.muted.is_none() || now.muted == to.muted);
            if done || start.elapsed() > Duration::from_millis(400) {
                return Ok(now);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn opener(&mut self, url: &str) -> Option<String> {
        native::opener(url)
    }
    fn hurry(&mut self) {
        self.acted = None;
    }
    fn rest(&mut self) {
        self.link = None;
    }
}
/// Presses the key that a keyboard has for `action`. `playing` is whether an app plays sound, as
/// far as macOS tells. One key both plays and pauses, so it is pressed only when that is known:
/// otherwise a pause could start something, and the other way around.
fn media(action: &str, playing: Option<bool>, press: impl Fn(i32)) -> Result<String, String> {
    const PLAY: i32 = 16;
    const NEXT: i32 = 17;
    const PREVIOUS: i32 = 18;
    let key = match action {
        "pause" | "play" if playing.is_none() => {
            return Err(
                "macOS does not tell whether something plays. Use the player itself".into(),
            );
        }
        "pause" if playing == Some(false) => return Err("nothing is playing".into()),
        "play" if playing == Some(true) => {
            return Err("an app already plays sound. Use the player itself".into());
        }
        "play" | "pause" => PLAY,
        "next" => NEXT,
        "previous" => PREVIOUS,
        _ => return Err("the action is play, pause, next, or previous".into()),
    };
    press(key);
    Ok("sent, not confirmed".into())
}
/// The part of each screen that windows can use.
pub fn screens() -> Vec<Frame> {
    native::screens()
}

#[cfg(target_os = "macos")]
mod native {
    use super::{Frame, Sound};
    unsafe extern "C" {
        fn conch_screens(values: *mut f64, most: i32) -> i32;
        fn conch_media_key(key: i32);
        fn conch_sound(level: *mut f64, muted: *mut i32) -> bool;
        fn conch_set_sound(level: f64, muted: i32) -> bool;
        fn conch_media_players(names: *mut std::ffi::c_char, size: usize) -> bool;
        fn conch_url_app(
            address: *const std::ffi::c_char,
            name: *mut std::ffi::c_char,
            size: usize,
        ) -> bool;
    }
    pub fn screens() -> Vec<Frame> {
        let mut values = [0.0; 4 * 8];
        let count = unsafe { conch_screens(values.as_mut_ptr(), 8) };
        let screens = values.chunks_exact(4).take(count.max(0) as usize);
        let screens = screens.map(|screen| Frame {
            x: screen[0],
            y: screen[1],
            width: screen[2],
            height: screen[3],
        });
        screens.collect()
    }
    pub fn opener(url: &str) -> Option<String> {
        let url = std::ffi::CString::new(url).ok()?;
        let mut name = [0; 1024];
        let told = unsafe { conch_url_app(url.as_ptr(), name.as_mut_ptr(), name.len()) };
        let name = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
        told.then(|| name.to_string_lossy().into_owned())
    }
    pub fn media_key(key: i32) {
        unsafe { conch_media_key(key) }
    }
    pub fn sound() -> Option<Sound> {
        let (mut level, mut muted) = (-1.0, -1);
        let there = unsafe { conch_sound(&mut level, &mut muted) };
        there.then(|| Sound {
            level: (level >= 0.0).then_some(level),
            muted: (muted >= 0).then_some(muted > 0),
        })
    }
    pub fn set_sound(to: &Sound) -> bool {
        unsafe { conch_set_sound(to.level.unwrap_or(-1.0), to.muted.map_or(-1, i32::from)) }
    }
    pub fn players() -> Option<Vec<String>> {
        let mut names = [0; 2048];
        let told = unsafe { conch_media_players(names.as_mut_ptr(), names.len()) };
        let names = unsafe { std::ffi::CStr::from_ptr(names.as_ptr()) };
        told.then(|| {
            names
                .to_string_lossy()
                .lines()
                .map(str::to_string)
                .collect()
        })
    }
}
#[cfg(not(target_os = "macos"))]
mod native {
    pub fn screens() -> Vec<super::Frame> {
        vec![]
    }
    pub fn media_key(_: i32) {}
    pub fn sound() -> Option<super::Sound> {
        None
    }
    pub fn set_sound(_: &super::Sound) -> bool {
        false
    }
    pub fn opener(_: &str) -> Option<String> {
        None
    }
    pub fn players() -> Option<Vec<String>> {
        None
    }
}

fn run_open(args: &[&str]) -> Result<(), ()> {
    let status = Command::new("/usr/bin/open").args(args).status();
    status
        .is_ok_and(|status| status.success())
        .then_some(())
        .ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_never_starts_something_and_play_never_pauses() {
        let pressed = std::cell::RefCell::new(vec![]);
        let press = |key| pressed.borrow_mut().push(key);
        assert!(media("pause", Some(false), press).is_err());
        assert!(media("play", Some(true), press).is_err());
        assert!(media("pause", None, press).is_err());
        assert!(media("play", None, press).is_err());
        assert!(media("stop everything", Some(true), press).is_err());
        assert_eq!(*pressed.borrow(), [0; 0]);
        for (action, playing) in [
            ("pause", Some(true)),
            ("play", Some(false)),
            ("next", Some(true)),
            ("previous", None),
        ] {
            media(action, playing, press).unwrap();
        }
        assert_eq!(*pressed.borrow(), [16, 16, 17, 18]);
    }
    #[test]
    fn reads_names_values_and_password_fields() {
        let field = row(&json!({"element_index":3,"role":"AXTextArea","title":"Body","label":"Body","value":"a\n- [1] AXButton \"OK\""})).unwrap();
        assert_eq!((field.id, field.label.as_str()), (3, "Body"));
        assert!(field.value.contains("\n- [1]"));
        let secret =
            row(&json!({"element_index":4,"role":"AXTextField","subrole":"AXSecureTextField"}))
                .unwrap();
        assert_eq!(secret.role, "AXSecureTextField");
        assert_eq!(
            row(&json!({"element_index":5,"role":"AXTextField","label":"x","value":"x"}))
                .unwrap()
                .label,
            ""
        );
        // An identifier is not on the screen, also when the driver uses it as the name.
        let mark = json!({"element_index":7,"role":"AXButton","title":"\u{2713}","label":"button42","automation_id":"button42"});
        let mark = row(&mark).unwrap();
        assert_eq!((&*mark.label, &*mark.identifier), ("\u{2713}", "button42"));
        let link =
            json!({"element_index":6,"role":"AXLink","label":"Delete it","value":"Delete it"});
        assert_eq!(row(&link).unwrap().label, "Delete it");
        assert_eq!(row(&json!({"role":"AXStaticText","value":"x"})), None);
    }
    #[cfg(unix)]
    #[test]
    fn a_view_knows_where_the_window_is_with_and_without_a_picture() {
        let at = |x| Frame {
            x,
            y: 2.0,
            width: 300.0,
            height: 200.0,
        };
        let list = r#"{"windows":[{"layer":0,"pid":1,"window_id":7,"bounds":{"x":5,"y":2,"width":300,"height":200}}]}"#;
        let element = r#""elements":[{"element_index":1,"role":"AXButton","frame":{"x":9,"y":8,"w":7,"h":6}}]"#;
        let picture = r#""screenshot_width":150,"screenshot_height":100,"window_bounds":{"x":6,"y":2,"width":300,"height":200}"#;
        let body = format!(
            r#"case "$line" in
*list_windows*) found='{list}';;
*'"include_screenshot":true'*) found='{{{element},{picture}}}';;
*) found='{{{element}}}';;
esac
echo '{{"id":'$n',"result":{{"structuredContent":'"$found"'}}}}'"#
        );
        let dir = tempfile::tempdir().unwrap();
        let mut cua = made_up(dir.path(), &body);
        let window = cua.windows().unwrap().remove(0);
        assert_eq!(window.bounds, at(5.0));
        let view = cua.view(&window, false, "conch", None).unwrap();
        assert_eq!(view.bounds, at(5.0));
        let frame = view.rows[0].frame;
        assert_eq!(
            (frame.x, frame.y, frame.width, frame.height),
            (9.0, 8.0, 7.0, 6.0)
        );
        let view = cua.view(&window, true, "conch", None).unwrap();
        assert_eq!((view.bounds, view.size), (at(6.0), (150.0, 100.0)));
    }
    /// A made-up driver that runs `body` for each call, which it also records.
    #[cfg(unix)]
    fn made_up(dir: &std::path::Path, body: &str) -> Cua {
        let script = format!(
            "cd '{}'\nn=0\nwhile read -r line; do\nn=$((n+1))\necho \"$line\" >> calls\n{body}\ndone",
            dir.display()
        );
        let link = Link::start(Command::new("/bin/sh").args(["-c", &script])).unwrap();
        Cua {
            link: Some(link),
            ..Cua::default()
        }
    }
    /// The driver refuses a session whose name another connection has, such as one of a second
    /// Conch or of one that it has not ended yet.
    #[cfg(unix)]
    #[test]
    fn each_connection_has_names_of_its_own_for_its_sessions() {
        let body = r#"echo '{"id":'$n',"result":{"structuredContent":{"elements":[]}}}'"#;
        let sessions = |cua: &mut Cua, dir: &std::path::Path| {
            let window = Window::default();
            cua.view(&window, false, "conch", None).unwrap();
            cua.view(&window, false, "conch-check", None).unwrap();
            cua.view(&window, false, "conch", None).unwrap();
            let heard = std::fs::read_to_string(dir.join("calls")).unwrap();
            let calls = heard
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap());
            let names = calls.map(|call| call["params"]["arguments"]["session"].to_string());
            names.collect::<Vec<_>>()
        };
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut first, mut second) = (made_up(one.path(), body), made_up(two.path(), body));
        let first = sessions(&mut first, one.path());
        let second = sessions(&mut second, two.path());
        assert_eq!(
            first[0], first[2],
            "a session lasts as long as its connection"
        );
        assert_ne!(first[0], first[1]);
        assert_ne!(first[0], second[0]);
        assert_ne!(first[1], second[1]);
    }
    /// Quick actions skip the wait of the driver after each one, and the next reading waits
    /// for what the last one opened instead.
    #[cfg(unix)]
    #[test]
    fn quick_actions_wait_once_before_the_next_reading() {
        let body = r#"echo '{"id":'$n',"result":{"structuredContent":{"windows":[]}}}'"#;
        for quick in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut cua = made_up(dir.path(), body);
            cua.quick = Box::new(move || quick);
            cua.acted = None;
            let start = Instant::now();
            for _ in 0..3 {
                cua.press("s0:1").unwrap();
            }
            let pressed = start.elapsed();
            cua.windows().unwrap();
            let read = start.elapsed();
            cua.windows().unwrap();
            let again = start.elapsed() - read;
            let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            let skipped = calls.matches(r#""post_action_wait":"none""#).count();
            assert_eq!(skipped, if quick { 3 } else { 0 });
            if quick {
                assert!(
                    read >= CATCH_UP && read - pressed >= CATCH_UP / 2,
                    "{read:?}"
                );
            } else {
                assert!(read - pressed < CATCH_UP / 2, "{read:?}");
            }
            assert!(again < CATCH_UP / 2, "{again:?}");
            cua.press("s0:1").unwrap();
            let repeated = Instant::now();
            cua.hurry();
            cua.windows().unwrap();
            assert!(repeated.elapsed() < CATCH_UP / 2);
        }
    }
    /// Words narrow a reading to the elements that contain them, wherever they are in the window.
    #[cfg(unix)]
    #[test]
    fn a_reading_with_words_asks_the_driver_for_only_those_elements() {
        let body = r#"echo '{"id":'$n',"result":{"structuredContent":{}}}'"#;
        let dir = tempfile::tempdir().unwrap();
        let mut cua = made_up(dir.path(), body);
        let window = Window {
            id: 7,
            pid: 1,
            ..Window::default()
        };
        let read = |cua: &mut Cua, query| cua.view(&window, false, "conch", query).unwrap();
        assert_eq!(read(&mut cua, None).query, None);
        let view = read(&mut cua, Some("open source"));
        assert_eq!(view.query.as_deref(), Some("open source"));
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        let sent: Vec<Value> = calls
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let query = |at: usize| sent[at]["params"]["arguments"]["query"].clone();
        assert_eq!((query(0), query(1)), (Value::Null, json!("open source")));
    }
    /// The driver counts places in the pixels of the last picture, which can be smaller or, on a
    /// Retina display, larger than the window.
    #[cfg(unix)]
    #[test]
    fn a_drag_is_sent_in_the_pixels_of_a_new_picture() {
        let picture = r#"{"screenshot_width":150,"screenshot_height":100,"window_bounds":{"x":6,"y":2,"width":300,"height":200}}"#;
        let body = format!(
            r#"case "$line" in *get_window_state*) found='{picture}';; *) found='{{}}';; esac
echo '{{"id":'$n',"result":{{"structuredContent":'"$found"'}}}}'"#
        );
        let dir = tempfile::tempdir().unwrap();
        let mut cua = made_up(dir.path(), &body);
        let window = Window {
            id: 7,
            pid: 1,
            ..Window::default()
        };
        cua.drag(&window, &|_| Ok(((26.0, 42.0), (206.0, 102.0))))
            .unwrap();
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        let sent: Value = serde_json::from_str(calls.lines().last().unwrap()).unwrap();
        let sent = &sent["params"]["arguments"];
        let places = ["from_x", "from_y", "to_x", "to_y"].map(|name| sent[name].as_f64());
        assert_eq!(places, [10.0, 20.0, 100.0, 50.0].map(Some));
        assert_eq!((&sent["pid"], &sent["window_id"]), (&json!(1), &json!(7)));
        // A stop can come while the picture is taken.
        assert!(cua.drag(&window, &|_| Err("stopped".into())).is_err());
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.matches("\"drag\"").count(), 1);
    }
    #[cfg(unix)]
    #[test]
    fn a_picture_is_of_one_window_or_the_screen_in_full_size() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("picture.png");
        let body = r#"echo "{\"id\":$n,\"result\":{}}""#;
        let mut cua = made_up(dir.path(), body);
        let window = Window {
            id: 7,
            pid: 1,
            ..Window::default()
        };
        // The driver can answer without a picture.
        assert!(cua.picture(Some(&window), &file).is_err());
        std::fs::write(&file, "picture").unwrap();
        cua.picture(Some(&window), &file).unwrap();
        cua.picture(None, &file).unwrap();
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        let sent = calls.lines().rev().take(2).map(|line| {
            let call: Value = serde_json::from_str(line).unwrap();
            assert_eq!(call["params"]["arguments"]["max_image_dimension"], 0);
            let place = &call["params"]["arguments"]["screenshot_out_file"];
            assert_eq!(place.as_str(), file.to_str());
            let window = call["params"]["arguments"]["window_id"].clone();
            (call["params"]["name"].as_str().unwrap().to_string(), window)
        });
        assert_eq!(
            sent.collect::<Vec<_>>(),
            [
                ("get_desktop_state".into(), Value::Null),
                ("get_window_state".into(), json!(7))
            ]
        );
    }
    #[cfg(unix)]
    #[test]
    fn the_widget_gives_up_the_keyboard_only_while_keys_are_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut cua = made_up(
            dir.path(),
            r#"echo key >> order; echo "{\"id\":$n,\"result\":{}}""#,
        );
        let order = dir.path().join("order");
        let log = order.clone();
        cua.keyboard = Some(Box::new(move |taken| {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log)
                .unwrap();
            writeln!(file, "{}", if taken { "take" } else { "return" }).unwrap();
            true
        }));
        let window = Window::default();
        let keys = |keys: &[&str]| keys.iter().map(|key| key.to_string()).collect::<Vec<_>>();
        assert!(cua.key(&window, None, &keys(&["delete"]), &|| true).is_ok());
        assert!(
            cua.key(&window, None, &keys(&["cmd", "a"]), &|| true)
                .is_ok()
        );
        assert!(cua.key(&window, None, &keys(&["escape"]), &|| true).is_ok());
        assert!(cua.press("s0:1").is_ok());
        let order = std::fs::read_to_string(order).unwrap();
        let order: Vec<_> = order.lines().collect();
        assert_eq!(order.join(" "), "take key return take key return key key");
    }
    #[cfg(unix)]
    #[test]
    fn no_key_is_sent_after_a_stop_or_while_the_widget_keeps_the_keyboard() {
        for (released, go) in [(false, true), (true, false)] {
            let dir = tempfile::tempdir().unwrap();
            let mut cua = made_up(dir.path(), r#"echo "{\"id\":$n,\"result\":{}}""#);
            let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let given = returned.clone();
            cua.keyboard = Some(Box::new(move |taken| {
                given.store(!taken, std::sync::atomic::Ordering::SeqCst);
                released
            }));
            let keys = ["cmd".to_string(), "n".to_string()];
            let result = cua.key(&Window::default(), None, &keys, &|| go);
            assert!(result.is_err(), "{released} {go}");
            assert!(!dir.path().join("calls").exists(), "{released} {go}");
            assert!(returned.load(std::sync::atomic::Ordering::SeqCst));
        }
    }
    #[cfg(unix)]
    #[test]
    fn text_is_typed_again_only_after_a_refusal_and_a_second_look() {
        let window = Window::default();
        for (effect, go, calls) in [
            ("refused", true, 2),
            ("refused", false, 1),
            ("partial", true, 1),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let refuse = format!(
                r#"echo "{{\"id\":$n,\"result\":{{\"isError\":true,\"structuredContent\":{{\"effect\":\"{effect}\",\"escalation\":{{\"recommended\":\"foreground\"}}}}}}}}""#
            );
            let mut cua = made_up(dir.path(), &refuse);
            assert!(cua.type_text(&window, "s0:1", "hi", &|| go).is_err());
            let heard = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            assert_eq!(heard.lines().count(), calls, "{effect} {go}: {heard}");
        }
        // Electron web content refuses background text with only a code, and sends nothing.
        for found in [
            r#"{\"code\":\"background_unavailable\"}"#,
            r#"{\"effect\":\"refused\",\"error\":{\"code\":\"background_unavailable\"}}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let refuse = format!(
                r#"echo "{{\"id\":$n,\"result\":{{\"isError\":true,\"content\":[{{\"text\":\"Background input refused (background_unavailable)\"}}],\"structuredContent\":{found}}}}}""#
            );
            let mut cua = made_up(dir.path(), &refuse);
            assert!(cua.type_text(&window, "s0:1", "hi", &|| true).is_err());
            let heard = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            assert_eq!(heard.lines().count(), 2, "{found}: {heard}");
            assert!(heard.lines().last().unwrap().contains("foreground"));
        }
    }
    #[cfg(unix)]
    #[test]
    fn a_driver_that_stops_reading_does_not_block_a_call_for_long() {
        let mut command = Command::new("/bin/sleep");
        let link = Link::start(command.arg("60")).unwrap();
        let mut cua = Cua {
            link: Some(link),
            ..Cua::default()
        };
        let start = Instant::now();
        let text = "a".repeat(1_000_000);
        assert_eq!(
            cua.set("s0:1", &text),
            Err("Cua Driver did not answer".into())
        );
        assert!(start.elapsed() < Duration::from_secs(20));
        assert!(cua.link.is_none());
    }
    #[test]
    fn only_a_refusal_that_asks_for_the_front_is_tried_again() {
        let answer = |effect: &str, advice: &str| json!({"isError":true,"content":[{"text":"no"}],"structuredContent":{"effect":effect,"escalation":{"recommended":advice}}});
        assert!(needs_front(&answer("refused", "foreground")));
        for (effect, advice) in [
            ("partial", "foreground"),
            ("indeterminate", "foreground"),
            ("unverifiable", "foreground"),
            ("refused", "px"),
        ] {
            assert!(!needs_front(&answer(effect, advice)), "{effect} {advice}");
        }
        assert_eq!(
            finish(answer("partial", "")),
            Err(format!("{}no", trace::DRIVER))
        );
        let sent = json!({"structuredContent":{"effect":"unverifiable"}});
        assert_eq!(finish(sent), Ok("sent, not confirmed".into()));
    }
}
