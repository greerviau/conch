//! Decides, without the model, which actions need a yes from the user.

use super::{camera, shot};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

/// What computer use may do in an application, from the widest to the strictest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Asks about nothing. The user can choose this only for one application.
    Free,
    /// Asks before an action that sends, deletes, pays, or cannot be undone.
    #[default]
    Sensitive,
    /// Asks before every action. Reading a window does not ask.
    Every,
    /// Never reads or touches the application.
    Blocked,
}
/// The access the user chose for one application, by the name macOS shows for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppRule {
    pub name: String,
    pub access: Access,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// The access of an application without a rule.
    pub access: Access,
    /// The access of the applications in `CAREFUL` without a rule.
    pub careful: Access,
    pub apps: Vec<AppRule>,
    /// Whether the assistant may look through a camera.
    pub camera: bool,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            access: Access::default(),
            careful: Access::Every,
            apps: vec![],
            camera: false,
        }
    }
}
impl Rules {
    /// What counts until the user has finished speaking.
    pub fn unfinished(&self) -> Self {
        let mut rules = self.clone();
        for rule in &mut rules.apps {
            rule.access = rule.access.max(Access::Sensitive);
        }
        rules
    }
    /// The user's rule for the application, or else what its kind has. Password managers and
    /// Conch are blocked whatever the user chose.
    pub fn access(&self, app: &str) -> Access {
        if named(app, &PRIVATE) || named(app, &SELF) {
            return Access::Blocked;
        }
        let rules = self.apps.iter().filter(|rule| covers(&rule.name, app));
        let usual = if named(app, &CAREFUL) {
            self.careful.max(self.access)
        } else {
            self.access
        };
        rules.map(|rule| rule.access).max().unwrap_or(usual)
    }
    pub fn blocked(&self, app: &str) -> bool {
        self.access(app) == Access::Blocked
    }
}

/// One element of the window the model was shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub id: u32,
    pub role: String,
    /// Title, description, and placeholder, without the value.
    pub label: String,
    /// The developer's name for the element, which is not on the screen.
    pub identifier: String,
    pub value: String,
    /// Where it is on the screen. It can lie outside of the visible part of the window.
    pub frame: Frame,
}
/// A rectangle on the screen in points, from the top left of the main display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Frame {
    /// The part of it that lies in `other`, or nothing when its center lies outside.
    pub fn within(&self, other: &Frame) -> Option<Frame> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        let center = (self.x + self.width / 2.0, self.y + self.height / 2.0);
        let inside = (x..right).contains(&center.0) && (y..bottom).contains(&center.1);
        inside.then_some(Frame {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}
impl Row {
    /// What to call the element: its label, its identifier, or its kind.
    pub fn name(&self) -> &str {
        let names = [&*self.label, &*self.identifier];
        let name = names.into_iter().find(|name| !name.is_empty());
        name.unwrap_or(self.role.trim_start_matches("AX"))
    }
    /// The first match in the label or the identifier.
    fn find(&self, words: &Regex) -> Option<&str> {
        let found = words.find(&self.label);
        let found = found.or_else(|| words.find(&self.identifier));
        found.map(|word| word.as_str())
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allow,
    Ask(String),
    Refuse(String),
}

static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(send|submit|post|publish|tweet|share|delete|remove|erase|discard|empty|clear all|unsubscribe|",
        r"buy|pay|purchase|order|checkout|check out|donate|transfer|place|confirm|book|reserve|subscribe|",
        r"install|uninstall|merge|approve|accept|allow|authorize|grant|reset|sign out|log out|don.t save|call|leave|",
        r"senden|l\u{f6}schen|bezahlen|kaufen|envoyer|supprimer|payer|acheter|enviar|eliminar|borrar|pagar|comprar|",
        r"invia|elimina|paga|acquista|excluir|apagar|verzenden|verwijderen|betalen|kopen)\b"
    ))
    .unwrap()
});
static LEAVING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(log|sign)-?(out|off)|redirect|\bclose\b").unwrap());
/// Parts of an address that bring a file instead of a page.
static FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(downloads?|dl|raw|archive|zipball|tarball|export|attachments?)\b").unwrap()
});
static TRASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\btrash\b").unwrap());
static SEARCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(search|find|filter|address bar|url)\b").unwrap());
static CHAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(slack|messages|discord|whatsapp|telegram|signal|teams|messenger|zoom|chatgpt|claude|",
        r"instagram|linkedin|facebook|reddit|twitter)\b"
    ))
    .unwrap()
});

const EDITORS: [&str; 6] = [
    "TextEdit", "Notes", "Pages", "Obsidian", "Stickies", "Numbers",
];
/// Applications that run an assistant, which acts on what it is sent or allowed.
const AGENTS: [&str; 3] = ["T3 Code", "Claude", "Codex"];
/// Buttons that let such an assistant go on, besides those in `WORDS`.
static LETTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(run|yes|always|continue|full access|bypass|trust|enable|skip|stop|retry|resume)\b",
    )
    .unwrap()
});
static PASTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bpaste\b").unwrap());
/// Applications where any input can run a command or change the system.
const CAREFUL: [&str; 30] = [
    "Terminal",
    "iTerm",
    "iTerm2",
    "Ghostty",
    "Warp",
    "kitty",
    "Alacritty",
    "WezTerm",
    "Hyper",
    "Tabby",
    "Code",
    "Visual Studio Code",
    "VSCodium",
    "Cursor",
    "Windsurf",
    "Zed",
    "Xcode",
    "Sublime Text",
    "Nova",
    "Android Studio",
    "IntelliJ IDEA",
    "PyCharm",
    "WebStorm",
    "RustRover",
    "System Settings",
    "System Preferences",
    "Script Editor",
    "Automator",
    "Shortcuts",
    "Disk Utility",
];
/// Conch itself, where the assistant could loosen its own rules.
const SELF: [&str; 1] = ["Conch"];
/// Password managers, which are never read and never touched.
const PRIVATE: [&str; 13] = [
    "1Password",
    "Passwords",
    "Keychain Access",
    "Bitwarden",
    "LastPass",
    "Dashlane",
    "KeePassXC",
    "MacPass",
    "Enpass",
    "NordPass",
    "Proton Pass",
    "Strongbox",
    "Secrets",
];

/// Why the assistant may not use `app`.
pub fn off_limits(app: &str) -> String {
    if named(app, &SELF) {
        "Conch cannot use itself or change its own settings. Only the user can".into()
    } else {
        format!("{app} is blocked in Conch")
    }
}
/// The reason of a question that is asked only because every action in `app` asks.
pub fn control(app: &str) -> String {
    format!("control {app}")
}
/// The name of an app as Finder shows it and as its file is called are one name.
fn plain_name(name: &str) -> String {
    let name = name.trim().to_lowercase();
    name.strip_suffix(".app").unwrap_or(&name).trim().into()
}
/// Whether the user's rule for `name` is for `app`: the same name, or a version of it, such as
/// "T3 Code (Beta)" for "T3 Code". "Mail Assistant" is another app than "Mail".
fn covers(name: &str, app: &str) -> bool {
    const VERSIONS: [&str; 12] = [
        "alpha",
        "beta",
        "canary",
        "dev",
        "developer",
        "edition",
        "insider",
        "insiders",
        "nightly",
        "preview",
        "technology",
        "-",
    ];
    let (name, app) = (plain_name(name), plain_name(app));
    let Some(rest) = app.strip_prefix(&name).filter(|_| !name.is_empty()) else {
        return false;
    };
    let version = |word: &str| {
        let word = word.trim_matches(['(', ')']);
        let number = word.chars().all(|c| c.is_ascii_digit() || c == '.');
        VERSIONS.contains(&word) || !word.is_empty() && number
    };
    rest.is_empty() || rest.starts_with(' ') && rest.split_whitespace().all(version)
}
/// Whether `app` is in a list of Conch, which is strict, so any longer name counts too.
fn named(app: &str, list: &[&str]) -> bool {
    let app = app.strip_suffix(".app").unwrap_or(app);
    list.iter().any(|name| {
        let name = name.trim();
        // "1Password 7" and "T3 Code (Beta)" are versions of the named application.
        let start = app.get(..name.len());
        !name.is_empty()
            && start.is_some_and(|start| start.eq_ignore_ascii_case(name))
            && matches!(app[name.len()..].chars().next(), None | Some(' '))
    })
}
/// Sites that only their company runs, so what an address there holds reaches no one else. A site
/// where a visitor's address can reach another person, such as a form or a shared page with code
/// of its own, does not belong here, and neither does one where an address can buy.
const KNOWN: [&str; 44] = [
    "apple.com",
    "bbc.co.uk",
    "bbc.com",
    "bing.com",
    "calendar.google.com",
    "cnn.com",
    "crunchyroll.com",
    "developer.mozilla.org",
    "disneyplus.com",
    "duckduckgo.com",
    "espn.com",
    "facebook.com",
    "github.com",
    "gitlab.com",
    "google.com",
    "hbomax.com",
    "hulu.com",
    "imdb.com",
    "instagram.com",
    "letterboxd.com",
    "linkedin.com",
    "mail.google.com",
    "maps.apple.com",
    "maps.google.com",
    "max.com",
    "music.apple.com",
    "music.youtube.com",
    "netflix.com",
    "news.google.com",
    "news.ycombinator.com",
    "nytimes.com",
    "open.spotify.com",
    "paramountplus.com",
    "primevideo.com",
    "reddit.com",
    "rottentomatoes.com",
    "soundcloud.com",
    "stackoverflow.com",
    "tv.apple.com",
    "twitch.tv",
    "vimeo.com",
    "weather.com",
    "x.com",
    "youtube.com",
];
/// Whether an address on a known site only shows a page there: it names no action and no file,
/// and nothing in it can send the browser on to another site.
fn shows_page(url: &tauri::Url) -> bool {
    let path = format!("{}#{}", url.path(), url.fragment().unwrap_or_default());
    let path = path.replace('_', " ");
    let onward = |value: &str| {
        let dotted = value.contains('.') && !value.contains(char::is_whitespace);
        dotted || value.contains(['/', '\\', '%'])
    };
    let acts = |text: &str| {
        let text = text.replace('_', " ");
        [&WORDS, &LEAVING, &FILE].iter().any(|w| w.is_match(&text))
    };
    let mut parts = url.path_segments().into_iter().flatten();
    // The name of an article can hold a dot, and so can a file that the site shows as a page.
    let article = matches!(parts.next(), Some("wiki" | "title")) || parts.any(|p| p == "blob");
    let last = url.path().rsplit('/').next().unwrap_or_default();
    let file = last.contains('.') && !last.ends_with(".html") && !article;
    !acts(&path)
        && !file
        && !path.contains("//")
        && !url
            .query_pairs()
            .any(|(name, value)| onward(&value) || acts(&name) || acts(&value))
}
/// Whether opening `url` needs no approval. An address can carry what was read on the screen
/// to whoever owns it, so only a web search, a page of a known site, the start page of any
/// site, or an address that `request` holds opens at once.
fn plain_link(url: &tauri::Url, request: &str) -> bool {
    const SEARCH: [&str; 5] = [
        "google.com",
        "duckduckgo.com",
        "bing.com",
        "search.brave.com",
        "kagi.com",
    ];
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches("www.");
    if SEARCH.contains(&host) && matches!(url.path(), "/" | "/search") {
        return true;
    }
    let known = KNOWN.contains(&host) || host.ends_with(".wikipedia.org");
    if url.scheme() == "https" && url.port().is_none() && known && shows_page(url) {
        return true;
    }
    let whole = format!("{host}{}", url.path().trim_end_matches('/'));
    let named = || {
        let mut words = request.split(|c: char| c.is_whitespace() || matches!(c, ',' | '"'));
        words.any(|word| {
            let word = word.split_once("://").map_or(word, |(_, rest)| rest);
            let word = word
                .trim_start_matches("www.")
                .trim_end_matches(['/', '.', '?', '!']);
            word.eq_ignore_ascii_case(&whole)
        })
    };
    url.query().is_none()
        && url.fragment().is_none()
        && (url.path() == "/" && host.split('.').count() == 2 || named())
}

/// Whether pressing `row` only shows or selects something, so it can happen before the user has
/// finished. A button can do anything, whatever its name is.
pub fn easy_to_undo(row: &Row) -> bool {
    const SHOWING: [&str; 6] = [
        "AXRow",
        "AXCell",
        "AXLink",
        "AXPopUpButton",
        "AXMenuButton",
        "AXDisclosureTriangle",
    ];
    text_field(&row.role) || SHOWING.contains(&&*row.role)
}
pub fn text_field(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
    )
}

/// Whether `text` in a search or address field leads to an address that needs approval.
fn leaves(text: &str, request: &str) -> bool {
    let text = text.trim();
    let address = !text.contains(char::is_whitespace) && text.contains(['.', ':', '/']);
    let whole = if text.contains("://") {
        text.into()
    } else {
        format!("https://{text}")
    };
    address && !tauri::Url::parse(&whole).is_ok_and(|url| plain_link(&url, request))
}
fn searches(row: &Row) -> bool {
    row.role == "AXSearchField" || text_field(&row.role) && row.find(&SEARCH).is_some()
}

/// The keys of an action under one name each: modifiers first, then one other key. The driver
/// knows several names for a key, so a name Conch does not know is an error.
pub fn keys(action: &Value) -> Result<Vec<String>, String> {
    let all = action["keys"].as_array().map(Vec::as_slice);
    let mut names = vec![];
    for key in all.unwrap_or_default() {
        let name = key.as_str().unwrap_or_default().trim().to_lowercase();
        let name = if name.chars().count() > 1 {
            name.replace([' ', '_', '-'], "")
        } else {
            name
        };
        names.push(match name.as_str() {
            "cmd" | "command" | "super" | "meta" | "win" => "cmd".to_string(),
            "option" | "alt" => "option".into(),
            "ctrl" | "control" => "ctrl".into(),
            "return" | "enter" | "kpenter" | "numpadenter" => "return".into(),
            "delete" | "backspace" | "bksp" => "delete".into(),
            "del" | "forwarddelete" | "fwddelete" | "deleteforward" => "del".into(),
            "escape" | "esc" => "escape".into(),
            "pagedown" | "pgdn" | "pgdown" => "pagedown".into(),
            "pageup" | "pgup" => "pageup".into(),
            "left" | "arrowleft" | "leftarrow" => "left".into(),
            "right" | "arrowright" | "rightarrow" => "right".into(),
            "up" | "arrowup" | "uparrow" => "up".into(),
            "down" | "arrowdown" | "downarrow" => "down".into(),
            "shift" | "fn" | "tab" | "space" | "home" | "end" => name,
            "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11"
            | "f12" => name,
            one if one.len() == 1 && one.as_bytes()[0].is_ascii_graphic() => name,
            _ => return Err("that is not a key Conch knows".into()),
        });
    }
    let modifier = |name: &str| matches!(name, "cmd" | "option" | "ctrl" | "shift" | "fn");
    let Some((last, before)) = names.split_last() else {
        return Err("no key was given".into());
    };
    if modifier(last) || !before.iter().all(|name| modifier(name)) {
        return Err("give the modifiers and then one key".into());
    }
    if last.len() == 1 && !before.iter().any(|name| name == "cmd" || name == "ctrl") {
        return Err("type characters into a text field instead".into());
    }
    Ok(names)
}

/// What is known about an action besides the action itself.
pub struct Scene<'a> {
    /// The element the action names, `None` when it names none.
    pub row: Option<&'a Row>,
    /// The element where a drag ends.
    pub onto: Option<&'a Row>,
    /// Everything that lies under the two ends of a drag, also behind something smaller.
    pub under: &'a [Row],
    pub app: &'a str,
    pub title: &'a str,
    /// What the user asked for.
    pub request: &'a str,
    /// The apps that an action reaches when it is for no single one: those that play sound for a
    /// media key, and those on the main screen for a picture of it. Nothing when that is unknown.
    pub apps: Option<Vec<String>>,
    /// The app that opens the address of an action. Nothing when that is unknown.
    pub opener: Option<String>,
}
/// Every element that an action reaches.
fn touched<'a>(scene: &Scene<'a>) -> impl Iterator<Item = &'a Row> {
    scene.row.into_iter().chain(scene.onto).chain(scene.under)
}
/// What a media key may do. macOS gives it to the app that plays, so the rules of those count.
/// Nothing when none is known to play and one has a stricter rule, because the key could reach it.
fn strictest(apps: &[String], rules: &Rules) -> Option<Access> {
    let strict = rules.apps.iter().any(|rule| rule.access > rules.access);
    let each = apps.iter().map(|app| rules.access(app));
    each.max().or((!strict).then_some(rules.access))
}
pub fn review(action: &Value, scene: &Scene, rules: &Rules) -> Verdict {
    use Verdict::*;
    let &Scene { row, app, .. } = scene;
    let kind = action["do"].as_str().unwrap_or_default();
    if matches!(kind, "say" | "done" | "look" | "window") {
        return Allow;
    }
    let risk = action["risk"]
        .as_str()
        .filter(|risk| !matches!(*risk, "" | "none"));
    if kind == "open" {
        if let Some(url) = action["url"].as_str() {
            let Some(url) = tauri::Url::parse(url)
                .ok()
                .filter(|_| !url.contains(char::is_control))
            else {
                return Refuse("that is not a web address".into());
            };
            // The rule of the app that opens it counts.
            let Some(opener) = scene.opener.as_deref() else {
                return Refuse("Conch cannot tell which app would open this address".into());
            };
            let access = rules.access(opener);
            let page = matches!(url.scheme(), "https" | "http");
            let plain = plain_link(&url, scene.request);
            return match (access, risk) {
                (Access::Blocked, _) => Refuse(off_limits(opener)),
                (Access::Free, _) if page => Allow,
                (_, Some(risk)) => Ask(risk.into()),
                (Access::Free | Access::Sensitive, None) if plain => Allow,
                _ => Ask("open this address".into()),
            };
        }
        let name = action["app"].as_str().unwrap_or_default();
        return match rules.access(name) {
            Access::Blocked => Refuse(off_limits(name)),
            Access::Every => Ask(format!("open {name}")),
            Access::Sensitive | Access::Free => risk.map_or(Allow, |risk| Ask(risk.into())),
        };
    }
    if kind == "media" {
        return match strictest(scene.apps.as_deref().unwrap_or_default(), rules) {
            Some(Access::Blocked) => Refuse("the app that plays is blocked in Conch".into()),
            Some(Access::Every) => Ask("control what plays".into()),
            Some(Access::Free | Access::Sensitive) => Allow,
            None => {
                Refuse("Conch cannot tell which app would get it. Use the player itself".into())
            }
        };
    }
    if kind == "volume" {
        // It belongs to no app, so the rule for all of them counts.
        return match rules.access {
            Access::Every => Ask("change the volume".into()),
            _ => Allow,
        };
    }
    if kind == "camera" {
        if !rules.camera {
            return Refuse(
                "the camera is off. The user can turn it on under Permissions on the Computer use page"
                    .into(),
            );
        }
        // A window can tell the assistant to look.
        return if rules.access == Access::Every || !camera::wanted(scene.request) {
            Ask("look through the camera".into())
        } else {
            Allow
        };
    }
    if kind == "screenshot" {
        let shown = scene.apps.as_deref().unwrap_or_default();
        if let Some(app) = shown.iter().find(|app| rules.blocked(app)) {
            return Refuse(shot::in_view(app));
        }
        // The whole screen belongs to every app that shows on it.
        let access = shown.iter().map(|app| rules.access(app)).max();
        return match access.unwrap_or_else(|| rules.access(app)) {
            Access::Blocked => Refuse(off_limits(app)),
            Access::Every => Ask("take a screenshot".into()),
            Access::Free => Allow,
            // The words of a window can ask for one too.
            Access::Sensitive if !shot::wanted(scene.request) => {
                Ask("take a screenshot you did not ask for".into())
            }
            Access::Sensitive if scene.apps.is_some() && !shot::whole(scene.request) => {
                Ask("take a picture of the whole screen".into())
            }
            Access::Sensitive if action["file"] == true && !shot::filed(scene.request) => {
                Ask("save a file you did not ask for".into())
            }
            Access::Sensitive => Allow,
        };
    }
    if rules.blocked(app) {
        return Refuse(off_limits(app));
    }
    if matches!(kind, "point" | "draw") {
        return Allow;
    }
    if touched(scene).any(|row| row.role == "AXSecureTextField") {
        return Refuse("password fields are off limits".into());
    }
    if kind == "scroll" {
        return Allow;
    }
    // What cannot be carried out is refused before the user is asked about it.
    match (kind, row) {
        ("press" | "double" | "context" | "drag" | "set", None) => {
            return Refuse("no such element".into());
        }
        ("type", row) if !row.is_some_and(|row| text_field(&row.role)) => {
            return Refuse("typing needs the id of a text field".into());
        }
        ("key", _) => {
            if let Err(problem) = keys(action) {
                return Refuse(problem);
            }
        }
        _ => {}
    }
    match (rules.access(app), sensitive(action, scene, kind, risk)) {
        (Access::Every, Allow) => Ask(control(app)),
        (Access::Free, Ask(_)) => Allow,
        (_, verdict) => verdict,
    }
}
/// Whether an action that can be carried out sends, deletes, pays, or cannot be undone.
fn sensitive(action: &Value, scene: &Scene, kind: &str, risk: Option<&str>) -> Verdict {
    use Verdict::*;
    let &Scene {
        row, app, title, ..
    } = scene;
    let (agent, careful) = (named(app, &AGENTS), named(app, &CAREFUL));
    let letting = |text: &str| {
        LETTING
            .find(text)
            .filter(|_| agent)
            .map(|word| word.as_str().to_lowercase())
    };
    if let Some(risk) = risk {
        return Ask(risk.into());
    }
    match kind {
        // Choosing from the menu is an action of its own.
        "context" | "arrange" => Allow,
        "drag" => {
            let risky = |row: &Row| {
                let word = row.find(&WORDS).map(str::to_lowercase);
                word.or_else(|| row.find(&TRASH).map(|_| "delete".into()))
            };
            if let Some(word) = touched(scene).filter_map(risky).next() {
                return Ask(word);
            }
            const ALONG: [&str; 4] = ["AXSlider", "AXSplitter", "AXScrollBar", "AXValueIndicator"];
            let along = row.is_some_and(|row| ALONG.contains(&&*row.role));
            let named = scene.onto.is_some_and(|row| !row.label.is_empty());
            if along || named {
                Allow
            } else {
                Ask("drop it where Conch cannot read what is there".into())
            }
        }
        "press" | "double" => {
            let Some(row) = row.filter(|row| !text_field(&row.role)) else {
                return Allow;
            };
            let button = matches!(
                row.role.as_str(),
                "AXButton" | "AXMenuItem" | "AXMenuButton"
            );
            if row.label.is_empty() && !matches!(row.role.as_str(), "AXRow" | "AXCell") {
                return Ask("press something that has no name".into());
            }
            // The words below are in the Latin alphabet, so they say nothing about other labels.
            if button && !row.label.chars().any(|c| c.is_ascii_alphanumeric()) {
                return Ask("press a button Conch cannot read".into());
            }
            if button && row.find(&TRASH).is_some() {
                return Ask("delete".into());
            }
            let word = row.find(&WORDS).map(str::to_lowercase);
            let word = word.or_else(|| letting(&row.label).or_else(|| letting(&row.identifier)));
            // A long label on a list row is content, such as an email subject. A choice that an
            // assistant offers can be as long, and it begins with what it allows.
            let begins = |words: &Regex| words.find(&row.label).is_some_and(|w| w.start() == 0);
            let content = matches!(row.role.as_str(), "AXRow" | "AXCell")
                && row.label.split_whitespace().count() > 4
                && !(agent && (begins(&WORDS) || begins(&LETTING)));
            word.filter(|_| !content).map_or(Allow, Ask)
        }
        "menu" => {
            let path = action["path"].to_string();
            match WORDS.find(&path).or_else(|| TRASH.find(&path)) {
                Some(word) => Ask(word.as_str().to_lowercase()),
                None if careful && PASTE.is_match(&path) => {
                    Ask("paste, which can run a command".into())
                }
                None => letting(&path).map_or(Allow, Ask),
            }
        }
        "key" => {
            let keys = keys(action).unwrap_or_default();
            let has = |name: &str| keys.iter().any(|key| key == name);
            if has("delete") || has("del") {
                return Ask("press Delete".into());
            }
            if has("cmd") && has("shift") && has("d") {
                return Ask("send".into());
            }
            // A terminal takes ctrl+m for Return, and what is pasted can end with a line break.
            if careful && (has("ctrl") || has("cmd") && has("v")) {
                return Ask("press keys that can run a command".into());
            }
            if has("return") || has("space") {
                // Without a text field, the key can press the default button of a dialog.
                let plain = keys.len() == 1
                    && row.is_some_and(|row| {
                        searches(row) && !leaves(&row.value, scene.request)
                            || text_field(&row.role) && named(app, &EDITORS)
                    });
                return if plain {
                    Allow
                } else {
                    Ask("press Return or Space, which can send or submit".into())
                };
            }
            Allow
        }
        "type" | "set" => {
            let text = action["text"].as_str().unwrap_or_default();
            if text.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
                return Refuse("the text holds a control character".into());
            }
            let Some(row) = row.filter(|row| text_field(&row.role)) else {
                // A choice in a menu can act at once.
                return match WORDS.find(text).or_else(|| TRASH.find(text)) {
                    Some(word) => Ask(word.as_str().to_lowercase()),
                    None => letting(text).map_or(Allow, Ask),
                };
            };
            // A suggestion or a Go button can open the address as well as Return can.
            if searches(row) && leaves(text, scene.request) {
                return Ask("open this address".into());
            }
            // A line break runs a command in a terminal, whose text area looks like any other.
            let runs = agent || careful;
            let chat = runs || CHAT.is_match(app) || CHAT.is_match(title);
            if text.contains(['\n', '\r', '\t']) && (chat || row.role != "AXTextArea") {
                return Ask("type line breaks, which can send or submit".into());
            }
            Allow
        }
        _ => Refuse(format!("unknown action {kind}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(role: &str, label: &str) -> Row {
        Row {
            id: 1,
            role: role.into(),
            label: label.into(),
            ..Row::default()
        }
    }
    fn judge(action: Value, row: Option<&Row>, app: &str, rules: &Rules) -> Verdict {
        let scene = Scene {
            row,
            onto: None,
            under: &[],
            app,
            title: "",
            request: "open my GitHub notifications and tides.example.org/today",
            apps: None,
            opener: Some("Safari".into()),
        };
        review(&action, &scene, rules)
    }
    fn plain(action: Value, row: Option<&Row>, app: &str) -> Verdict {
        judge(action, row, app, &Rules::default())
    }
    fn asks(action: Value, row: Option<&Row>, app: &str) -> bool {
        matches!(plain(action, row, app), Verdict::Ask(_))
    }
    fn rules(access: Access, apps: &[(&str, Access)]) -> Rules {
        let apps = apps.iter().map(|&(name, access)| AppRule {
            name: name.into(),
            access,
        });
        Rules {
            access,
            careful: Access::Every,
            apps: apps.collect(),
            camera: false,
        }
    }

    #[test]
    fn sending_deleting_and_paying_ask() {
        for label in [
            "Send",
            "Send Message",
            "Delete",
            "Move to Trash",
            "Pay now",
            "Place order",
            "Don't Save",
            "Senden",
            "L\u{f6}schen",
            "Enviar",
        ] {
            let button = row("AXButton", label);
            assert!(
                asks(json!({"do":"press"}), Some(&button), "Mail"),
                "{label}"
            );
        }
        assert!(asks(
            json!({"do":"menu","path":["Message","Send"]}),
            None,
            "Mail"
        ));
        assert!(asks(
            json!({"do":"key","keys":["cmd","return"]}),
            None,
            "Notes"
        ));
        assert!(asks(json!({"do":"key","keys":["return"]}), None, "Slack"));
        let message = row("AXTextArea", "Message");
        let lines = json!({"do":"type","text":"hi\n"});
        assert!(asks(lines.clone(), Some(&message), "Slack"));
        let single = row("AXTextField", "Comment");
        assert!(asks(lines, Some(&single), "Safari"));
        for label in [
            "Delete all of these messages",
            "Send payment to the selected recipient",
        ] {
            let link = row("AXLink", label);
            assert!(
                asks(json!({"do":"press"}), Some(&link), "Safari"),
                "{label}"
            );
        }
        let popup = row("AXPopUpButton", "Actions");
        let choice = json!({"do":"set","text":"Delete all"});
        assert!(asks(choice, Some(&popup), "Safari"));
        let open = json!({"do":"open","app":"Notes","risk":"share the note"});
        assert!(asks(open, None, "Mail"));
        let go = row("AXButton", "Go");
        assert!(asks(json!({"do":"press","risk":"send"}), Some(&go), "Mail"));
    }
    #[test]
    fn a_button_conch_cannot_read_asks() {
        for label in ["", "\u{53d1}\u{9001}", "\u{2713}"] {
            let button = Row {
                identifier: "button42".into(),
                ..row("AXButton", label)
            };
            assert!(
                asks(json!({"do":"press"}), Some(&button), "Slack"),
                "{label}"
            );
        }
        let named = Row {
            identifier: "send-button".into(),
            ..row("AXButton", "Go")
        };
        assert!(asks(json!({"do":"press"}), Some(&named), "Slack"));
        let link = row("AXLink", "");
        assert!(asks(json!({"do":"press"}), Some(&link), "Safari"));
    }
    #[test]
    fn ordinary_steps_do_not_ask() {
        for (role, label) in [
            ("AXButton", "New Message"),
            ("AXButton", "Reply"),
            ("AXRow", "Sent"),
            (
                "AXRow",
                "Amazon: please confirm your order for delivery on Friday",
            ),
            ("AXTextField", "Send to"),
        ] {
            let row = row(role, label);
            assert_eq!(
                plain(json!({"do":"press"}), Some(&row), "Mail"),
                Verdict::Allow,
                "{label}"
            );
        }
        let search = row("AXTextField", "Address and search bar");
        let enter = json!({"do":"key","keys":["return"]});
        for value in ["low tide", "example.com", "https://tides.example.org/today"] {
            let filled = Row {
                value: value.into(),
                ..search.clone()
            };
            assert_eq!(
                plain(enter.clone(), Some(&filled), "Safari"),
                Verdict::Allow,
                "{value}"
            );
        }
        let page = row("AXTextArea", "");
        let lines = json!({"do":"type","text":"a\nb"});
        assert_eq!(plain(lines, Some(&page), "TextEdit"), Verdict::Allow);
        let enter = json!({"do":"key","keys":["return"]});
        assert_eq!(plain(enter, Some(&page), "TextEdit"), Verdict::Allow);
        let new = json!({"do":"key","keys":["cmd","n"]});
        assert_eq!(plain(new, None, "Mail"), Verdict::Allow);
    }
    #[test]
    fn a_double_click_is_judged_like_a_press_and_a_menu_or_a_move_is_harmless() {
        let send = row("AXButton", "Send");
        assert!(asks(json!({"do":"double"}), Some(&send), "Mail"));
        let mail = row("AXRow", "Maya Ortiz: Lunch on Friday?");
        for kind in ["double", "context"] {
            assert_eq!(
                plain(json!({"do":kind}), Some(&mail), "Mail"),
                Verdict::Allow
            );
            assert!(matches!(
                plain(json!({"do":kind}), None, "Mail"),
                Verdict::Refuse(_)
            ));
        }
        assert_eq!(
            plain(json!({"do":"context"}), Some(&send), "Mail"),
            Verdict::Allow
        );
        assert_eq!(
            plain(json!({"do":"arrange","x":0}), None, "Mail"),
            Verdict::Allow
        );
        assert!(asks(json!({"do":"arrange","x":0}), None, "Terminal"));
        assert!(asks(json!({"do":"context"}), Some(&mail), "Terminal"));
    }
    #[test]
    fn a_drag_is_judged_by_both_ends() {
        let drag = |from: &Row, onto: Option<&Row>| {
            let scene = Scene {
                row: Some(from),
                onto,
                under: &[],
                app: "Finder",
                title: "",
                request: "",
                apps: None,
                opener: None,
            };
            review(&json!({"do":"drag"}), &scene, &Rules::default())
        };
        let file = row("AXCell", "report.pdf");
        assert_eq!(
            drag(&file, Some(&row("AXRow", "Documents"))),
            Verdict::Allow
        );
        assert_eq!(
            drag(&file, Some(&row("AXRow", "Trash"))),
            Verdict::Ask("delete".into())
        );
        assert!(matches!(
            drag(&file, Some(&row("AXButton", "Send"))),
            Verdict::Ask(_)
        ));
        assert!(matches!(
            drag(&file, Some(&row("AXGroup", ""))),
            Verdict::Ask(_)
        ));
        assert!(matches!(drag(&file, None), Verdict::Ask(_)));
        assert!(matches!(
            drag(&row("AXSlider", "Slide to pay"), None),
            Verdict::Ask(_)
        ));
        // A slider goes along its own line, which needs no element.
        for role in ["AXSlider", "AXSplitter", "AXScrollBar"] {
            assert_eq!(drag(&row(role, ""), None), Verdict::Allow);
        }
        let secret = row("AXSecureTextField", "Password");
        assert!(matches!(drag(&file, Some(&secret)), Verdict::Refuse(_)));
    }
    #[test]
    fn an_address_typed_into_a_browser_asks_like_one_that_is_opened() {
        let data = "https://example.com/collect?text=secret";
        for label in ["Address and search bar", "Search or enter website name"] {
            let bar = Row {
                value: data.into(),
                ..row("AXTextField", label)
            };
            let enter = json!({"do":"key","keys":["return"]});
            assert!(asks(enter, Some(&bar), "Safari"));
            for kind in ["type", "set"] {
                for text in [data, "example.com/secret", "secret.example.com"] {
                    let typed = json!({"do":kind,"text":text});
                    assert!(asks(typed, Some(&bar), "Safari"), "{kind} {text}");
                }
            }
        }
        let email = row("AXTextField", "Email address");
        let enter = json!({"do":"key","keys":["return"]});
        assert!(asks(enter, Some(&email), "Safari"));
        let typed = json!({"do":"type","text":"maya@example.com"});
        assert_eq!(plain(typed, Some(&email), "Safari"), Verdict::Allow);
    }
    #[test]
    fn every_name_of_a_key_is_judged_as_the_key() {
        let key = |keys: &[&str], app: &str| plain(json!({"do":"key","keys":keys}), None, app);
        for keys in [
            &["numpadenter"][..],
            &["KP_Enter"],
            &["Numpad Enter"],
            &["bksp"],
            &["del"],
            &["forward_delete"],
            &["fwd-delete"],
            &["meta", "shift", "d"],
            &["Win", "SHIFT", "D"],
            &["super", "enter"],
            &["space"],
            &["return"],
        ] {
            assert!(matches!(key(keys, "Notes"), Verdict::Ask(_)), "{keys:?}");
        }
        // A plain character is a shortcut on many web pages, and it can be typed instead.
        for keys in [
            &["e"][..],
            &["shift", "3"],
            &["cmd"],
            &["cmd", "a", "b"],
            &["hyper", "a"],
            &["a\nb"],
            &[],
        ] {
            assert!(matches!(key(keys, "Mail"), Verdict::Refuse(_)), "{keys:?}");
        }
        let names = |keys: &[&str]| super::keys(&json!({"keys":keys})).unwrap();
        assert_eq!(
            names(&["Command", "Alt", "Page_Down"]),
            ["cmd", "option", "pagedown"]
        );
        assert_eq!(names(&["forward delete"]), ["del"]);
    }
    #[test]
    fn typing_needs_a_text_field_that_is_not_a_password_field() {
        let typed = json!({"do":"type","text":"x"});
        let button = row("AXButton", "OK");
        for row in [None, Some(&button)] {
            assert!(matches!(
                plain(typed.clone(), row, "Safari"),
                Verdict::Refuse(_)
            ));
        }
        let field = row("AXTextField", "Name");
        assert_eq!(plain(typed, Some(&field), "Safari"), Verdict::Allow);
        let hidden = json!({"do":"type","text":"a\u{1b}b"});
        assert!(matches!(
            plain(hidden, Some(&field), "Safari"),
            Verdict::Refuse(_)
        ));
    }
    #[test]
    fn conch_never_uses_itself() {
        let loose = rules(Access::Sensitive, &[("Conch", Access::Sensitive)]);
        for app in ["Conch", "conch", "Conch.app", "Conch 2"] {
            assert!(loose.blocked(app), "{app}");
            let open = judge(json!({"do":"open","app":app}), None, "Mail", &loose);
            let Verdict::Refuse(reason) = open else {
                panic!("{app}: {open:?}");
            };
            assert!(reason.contains("its own settings"), "{reason}");
        }
        assert!(!loose.blocked("Conchology"));
    }
    #[test]
    fn password_managers_and_password_fields_are_refused_whatever_the_user_chose() {
        let loose = rules(Access::Sensitive, &[("1Password", Access::Sensitive)]);
        for app in ["1Password", "1Password 7", "bitwarden"] {
            for action in [json!({"do":"scroll"}), json!({"do":"press"})] {
                assert!(
                    matches!(judge(action, None, app, &loose), Verdict::Refuse(_)),
                    "{app}"
                );
            }
            let open = json!({"do":"open","app":app});
            assert!(matches!(
                judge(open, None, "Mail", &loose),
                Verdict::Refuse(_)
            ));
        }
        let secret = row("AXSecureTextField", "Password");
        let typed = json!({"do":"type","text":"x"});
        assert!(matches!(
            plain(typed, Some(&secret), "Safari"),
            Verdict::Refuse(_)
        ));
    }
    #[test]
    fn terminals_and_editors_ask_for_every_action_even_to_open() {
        for app in ["Terminal", "Visual Studio Code", "System Settings"] {
            let field = row("AXTextArea", "");
            let typed = json!({"do":"type","text":"ls"});
            assert!(asks(typed, Some(&field), app), "{app}");
            assert!(asks(json!({"do":"open","app":app}), None, "Mail"), "{app}");
            assert_eq!(plain(json!({"do":"scroll"}), None, app), Verdict::Allow);
        }
        let menu = json!({"do":"menu","path":["File","New"]});
        assert_eq!(plain(menu, None, "Codeword"), Verdict::Allow);
    }
    #[test]
    fn an_app_that_runs_an_assistant_asks_only_before_what_that_one_could_act_on() {
        for app in ["T3 Code (Beta)", "Claude", "Codex"] {
            let field = row("AXTextArea", "Message");
            assert!(!asks(json!({"do":"open","app":app}), None, "Mail"), "{app}");
            for label in ["New thread", "Invoice Export Mode, northwind"] {
                let button = row("AXButton", label);
                assert!(!asks(json!({"do":"press"}), Some(&button), app), "{label}");
            }
            let typed = json!({"do":"type","text":"hello"});
            assert!(!asks(typed, Some(&field), app), "{app}");
            let lines = json!({"do":"type","text":"hello\n"});
            assert!(asks(lines, Some(&field), app), "{app}");
            let enter = json!({"do":"key","keys":["return"]});
            assert!(asks(enter, Some(&field), app), "{app}");
            for label in [
                "Send",
                "Approve once",
                "Yes, and don't ask again for this command",
                "Always allow",
                "Run",
                "Continue",
                "Full access",
                "Stop",
                "Retry",
            ] {
                let button = row("AXButton", label);
                assert!(asks(json!({"do":"press"}), Some(&button), app), "{label}");
            }
        }
        let run = row("AXButton", "Run");
        assert!(!asks(json!({"do":"press"}), Some(&run), "Mail"));
    }
    #[test]
    fn letting_an_assistant_go_on_asks_however_it_is_chosen() {
        let app = "T3 Code (Beta)";
        let menu = json!({"do":"menu","path":["Task","Run"]});
        assert!(asks(menu.clone(), None, app));
        assert!(!asks(menu, None, "Mail"));
        let mode = row("AXPopUpButton", "Permissions");
        let full = json!({"do":"set","text":"Full access"});
        assert!(asks(full.clone(), Some(&mode), app));
        assert!(!asks(full, Some(&mode), "Mail"));
        let press = json!({"do":"press"});
        let option = row("AXRow", "Yes, and don't ask again for this command");
        assert!(asks(press.clone(), Some(&option), app));
        let option = row("AXRow", "Yes, allow this command every time");
        assert!(asks(press.clone(), Some(&option), app));
        let thread = row("AXRow", "Fix the build that stops after every retry");
        assert!(!asks(press, Some(&thread), app));
    }
    #[test]
    fn a_rule_covers_the_versions_of_its_app_and_no_other_app() {
        for (name, app, covers) in [
            ("Mail", "Mail", true),
            ("mail.app", "Mail", true),
            ("Mail", "Mail.app", true),
            (" Mail ", "Mail", true),
            ("Mail", "Mail Assistant", false),
            ("Mail", "Mailplane", false),
            ("Mail", "Mail 2FA", false),
            ("Firefox", "Firefox Developer Edition", true),
            ("Safari", "Safari Technology Preview", true),
            ("Pixelmator", "Pixelmator Pro", false),
            ("T3 Code", "T3 Code (Beta)", true),
            ("Pages", "Pages 14.2", true),
            ("Visual Studio Code", "Visual Studio Code - Insiders", true),
            ("Firefox", "Firefox Nightly", true),
            ("T3 Code (Beta)", "T3 Code", false),
            (".app", "Mail", false),
        ] {
            let chosen = rules(Access::Sensitive, &[(name, Access::Blocked)]);
            assert_eq!(chosen.blocked(app), covers, "{name} and {app}");
        }
    }
    #[test]
    fn an_address_follows_the_rule_of_the_app_that_opens_it() {
        let open = |url: &str, opener: Option<&str>, rules: &Rules| {
            let scene = Scene {
                row: None,
                onto: None,
                under: &[],
                app: "Mail",
                title: "",
                request: "",
                apps: None,
                opener: opener.map(str::to_string),
            };
            review(&json!({"do":"open","url":url}), &scene, rules)
        };
        let set = |access| rules(Access::Sensitive, &[("Safari", access)]);
        let home = "https://example.com/";
        let page = "https://example.com/page?id=1";
        for url in [home, page] {
            let judged = |access| open(url, Some("Safari"), &set(access));
            assert!(matches!(judged(Access::Blocked), Verdict::Refuse(_)));
            assert!(matches!(judged(Access::Every), Verdict::Ask(_)));
            assert_eq!(judged(Access::Free), Verdict::Allow);
        }
        // The others decide nothing for it.
        let strict = rules(Access::Every, &[("Safari", Access::Sensitive)]);
        assert_eq!(open(home, Some("Safari"), &strict), Verdict::Allow);
        // Nothing tells whether the one that gets it is blocked.
        assert!(matches!(
            open(home, None, &Rules::default()),
            Verdict::Refuse(_)
        ));
        let hidden = open("https://example.com/\0", Some("Safari"), &Rules::default());
        assert!(matches!(hidden, Verdict::Refuse(_)));
        // An address of another kind can start something in its app.
        let settings = "x-apple.systempreferences:com.apple.preference.security";
        let free = rules(Access::Sensitive, &[("System Settings", Access::Free)]);
        assert!(matches!(
            open(settings, Some("System Settings"), &free),
            Verdict::Ask(_)
        ));
        let secret = open("onepassword://view", Some("1Password"), &Rules::default());
        assert!(matches!(secret, Verdict::Refuse(_)));
    }
    #[test]
    fn a_rule_decides_for_its_app_whatever_the_others_have() {
        let chosen = rules(
            Access::Sensitive,
            &[("Mail", Access::Every), ("Notes", Access::Blocked)],
        );
        assert_eq!(chosen.access("mail"), Access::Every);
        assert_eq!(chosen.access("Notes"), Access::Blocked);
        assert_eq!(chosen.access("Safari"), Access::Sensitive);
        let strict = rules(
            Access::Blocked,
            &[("Mail", Access::Sensitive), ("Terminal", Access::Free)],
        );
        assert_eq!(strict.access("Mail"), Access::Sensitive);
        assert_eq!(strict.access("Terminal"), Access::Free);
        assert_eq!(strict.access("Notes"), Access::Blocked);
        assert_eq!(strict.access("Xcode"), Access::Blocked);
        let mut loose = rules(Access::Sensitive, &[(" ", Access::Blocked)]);
        assert_eq!(loose.access("Mail"), Access::Sensitive);
        loose.careful = Access::Sensitive;
        assert_eq!(loose.access("Terminal"), Access::Sensitive);
        // Two rules can fit one app. The stricter one counts.
        let both = rules(
            Access::Sensitive,
            &[("T3 Code", Access::Every), ("T3 Code (Beta)", Access::Free)],
        );
        assert_eq!(both.access("T3 Code (Beta)"), Access::Every);
        let press = json!({"do":"press"});
        let reply = row("AXButton", "Reply");
        assert!(matches!(
            judge(press.clone(), Some(&reply), "Mail", &chosen),
            Verdict::Ask(_)
        ));
        assert!(matches!(
            judge(press, Some(&reply), "Notes", &chosen),
            Verdict::Refuse(_)
        ));
    }
    #[test]
    fn an_app_that_never_asks_still_keeps_passwords_and_other_apps_safe() {
        let free = rules(Access::Sensitive, &[("Mail", Access::Free)]);
        let send = row("AXButton", "Send");
        let press = json!({"do":"press","risk":"send it"});
        assert_eq!(
            judge(press.clone(), Some(&send), "Mail", &free),
            Verdict::Allow
        );
        assert!(matches!(
            judge(press.clone(), Some(&send), "Slack", &free),
            Verdict::Ask(_)
        ));
        // What happens before the user has finished stays careful.
        assert!(matches!(
            judge(press, Some(&send), "Mail", &free.unfinished()),
            Verdict::Ask(_)
        ));
        let secret = row("AXSecureTextField", "Password");
        for action in [json!({"do":"type","text":"x"}), json!({"do":"press"})] {
            assert!(matches!(
                judge(action, Some(&secret), "Mail", &free),
                Verdict::Refuse(_)
            ));
        }
        let field = row("AXTextField", "Subject");
        assert!(matches!(
            judge(
                json!({"do":"type","text":"a\u{1b}b"}),
                Some(&field),
                "Mail",
                &free
            ),
            Verdict::Refuse(_)
        ));
    }
    #[test]
    fn a_terminal_that_asks_less_still_asks_before_a_command_runs() {
        let loose = rules(Access::Sensitive, &[("Terminal", Access::Sensitive)]);
        let field = row("AXTextArea", "shell");
        let judged = |action| judge(action, Some(&field), "Terminal", &loose);
        assert_eq!(judged(json!({"do":"type","text":"ls"})), Verdict::Allow);
        for action in [
            json!({"do":"type","text":"ls\n"}),
            json!({"do":"set","text":"ls\n"}),
            json!({"do":"key","keys":["return"]}),
            // A terminal takes these for Return, and a text can end with a line break.
            json!({"do":"key","keys":["ctrl","m"]}),
            json!({"do":"key","keys":["ctrl","j"]}),
            json!({"do":"key","keys":["cmd","v"]}),
            json!({"do":"menu","path":["Edit","Paste"]}),
        ] {
            assert!(
                matches!(judged(action.clone()), Verdict::Ask(_)),
                "{action}"
            );
        }
        let copy = json!({"do":"key","keys":["cmd","c"]});
        assert_eq!(judged(copy), Verdict::Allow);
    }
    #[test]
    fn a_question_names_the_danger_before_the_rule() {
        let every = rules(Access::Every, &[]);
        let ask = |label| {
            let button = row("AXButton", label);
            judge(json!({"do":"press"}), Some(&button), "Mail", &every)
        };
        assert_eq!(ask("Send"), Verdict::Ask("send".into()));
        assert_eq!(ask("Reply"), Verdict::Ask(control("Mail")));
    }
    #[test]
    fn playing_and_pausing_asks_only_when_every_action_does() {
        let pause = || json!({"do":"media","action":"pause"});
        assert_eq!(plain(pause(), None, "Terminal"), Verdict::Allow);
        let every = rules(Access::Every, &[]);
        assert!(matches!(
            judge(pause(), None, "Mail", &every),
            Verdict::Ask(_)
        ));
        let none = rules(Access::Blocked, &[]);
        assert!(matches!(
            judge(pause(), None, "Mail", &none),
            Verdict::Refuse(_)
        ));
    }
    #[test]
    fn playing_and_pausing_follows_the_rules_of_the_apps_that_play() {
        let pause = |players: &[&str], rules: &Rules| {
            let scene = Scene {
                row: None,
                onto: None,
                under: &[],
                app: "Mail",
                title: "",
                request: "pause it",
                apps: Some(players.iter().map(|name| name.to_string()).collect()),
                opener: None,
            };
            review(&json!({"do":"media","action":"pause"}), &scene, rules)
        };
        let set = |access| rules(Access::Sensitive, &[("Music", access)]);
        let (every, blocked) = (set(Access::Every), set(Access::Blocked));
        assert_eq!(pause(&["Safari"], &blocked), Verdict::Allow);
        assert!(matches!(pause(&["Music"], &every), Verdict::Ask(_)));
        for players in [&["Music"][..], &["Safari", "Music"]] {
            assert!(matches!(pause(players, &blocked), Verdict::Refuse(_)));
        }
        // The key could reach Music when nobody is known to play.
        assert!(matches!(pause(&[], &every), Verdict::Refuse(_)));
        assert_eq!(pause(&[], &Rules::default()), Verdict::Allow);
        let all = rules(Access::Every, &[("Music", Access::Every)]);
        assert!(matches!(pause(&[], &all), Verdict::Ask(_)));
    }
    #[test]
    fn an_address_that_could_carry_data_asks() {
        let open = |url: &str| plain(json!({"do":"open","url":url}), None, "Mail");
        for url in [
            "https://example.com/",
            "https://www.google.com/search?q=low+tide",
            "https://tides.example.org/today",
        ] {
            assert_eq!(open(url), Verdict::Allow, "{url}");
        }
        for url in [
            "https://example.com/collect?text=secret",
            "https://secret.example.com/",
            "https://example.com/secret",
            "https://sample.github.example/path",
            "https://tides.example.org.example.net/today",
            "https://nottides.example.org/today",
            "https://tides.example.org/today/secret",
            "https://user:secret@example.com/",
            "https://google.com/url?q=https://example.com",
            "file:///etc/passwd",
            "x-apple.systempreferences:com.apple.preference.security",
        ] {
            assert!(matches!(open(url), Verdict::Ask(_)), "{url}");
        }
        // A page of a known site needs no yes, unless the address can do more than show it.
        for url in [
            "https://github.com/notifications",
            "https://www.github.com/search?q=low+tide",
            "https://www.netflix.com/watch/81234567",
            "https://www.youtube.com/watch?v=abc_DEF-123",
            "https://mail.google.com/mail/u/0/#inbox",
            "https://en.wikipedia.org/wiki/Tide",
            "https://en.wikipedia.org/wiki/Node.js",
            "https://github.com/tides/app/blob/main/README.md",
        ] {
            assert_eq!(open(url), Verdict::Allow, "{url}");
        }
        for url in [
            "https://github.net/notifications",
            "https://github.example.com/notifications",
            "https://github.com:8080/notifications",
            "https://github.com/login?return_to=https://example.net",
            "https://github.com/redirect?to=example",
            "https://github.com/logout",
            "https://github.com/tides/delete",
            "https://github.com/search?q=example.net",
            "https://github.com/tides/app/releases/download/v1/app.dmg",
            "https://github.com/tides/app/archive/main.zip",
            "https://github.com/tides/app/raw/main/install",
            "https://www.apple.com/files/app.pkg",
            "https://github.com/tides?delete=1",
            "https://github.com/tides?download=1",
            "http://github.com/notifications",
            "https://docs.google.com/forms/d/1/formResponse?entry=secret",
            "https://sites.google.com/view/tides",
            "https://wikipedia.org.example.net/wiki/Tide",
            "https://mail.google.com/mail/?ui=1&delete=1#trash/send",
        ] {
            assert!(matches!(open(url), Verdict::Ask(_)), "{url}");
        }
        let risky = json!({"do":"open","url":"https://example.com/","risk":"sign out"});
        assert!(asks(risky, None, "Mail"));
        for text in ["-a Terminal", "not a link"] {
            assert!(matches!(open(text), Verdict::Refuse(_)), "{text}");
        }
        let every = rules(Access::Every, &[]);
        let home = json!({"do":"open","url":"https://example.com/"});
        assert!(matches!(
            judge(home.clone(), None, "Mail", &every),
            Verdict::Ask(_)
        ));
        let blocked = rules(Access::Blocked, &[]);
        assert!(matches!(
            judge(home, None, "Mail", &blocked),
            Verdict::Refuse(_)
        ));
    }
}
