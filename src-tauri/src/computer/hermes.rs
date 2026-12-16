//! Hermes Agent on the user's own server, reached through its HTTP interface.
//!
//! Hermes answers with the next actions like the other assistants. It also keeps its own tools,
//! which run on its server: Conch shows their names and passes on the approvals that Hermes asks
//! for, but cannot check what they do.

use super::brain::{Brain, Follow, INTERRUPTED, Lines, Message, SILENCE, prompt};
use super::{ComputerUse, keys};
use crate::lock::Locked;
use reqwest::{Client, RequestBuilder, Response};
use serde_json::{Value, json};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::async_runtime::{JoinHandle, block_on, spawn};

const VARIABLE: &str = "HERMES_API_KEY";
/// The longest wait for an answer that needs no model.
const ANSWER: Duration = Duration::from_secs(10);
/// What `prompt` cannot say for an assistant with tools of its own.
const OWN_TOOLS: &str = "You also have tools of your own, such as search and smart home control. They run on your server, not on the user's Mac. Use the actions above for anything on this Mac, and your own tools only when the user asks for something outside of it. A browser of your own does not show what the user sees, so never use it to look at their screen. When you are finished, end with a \"done\" line.";

const OUTSIDE: &str = "Hermes outside of your network needs an https address";

/// Whether `ip` belongs to this Mac or to the user's own network.
fn near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            // 100.64.0.0/10 is what Tailscale uses, which encrypts by itself.
            let shared = ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]);
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}
/// The addresses in the user's network among those that a name has.
fn within(found: impl IntoIterator<Item = SocketAddr>) -> Result<Vec<SocketAddr>, String> {
    let near: Vec<_> = found.into_iter().filter(|at| near(at.ip())).collect();
    if near.is_empty() {
        Err(OUTSIDE.into())
    } else {
        Ok(near)
    }
}
/// The address without its last slash, when Conch may send the key and window text there.
pub fn address(text: &str) -> Result<String, String> {
    let url = tauri::Url::parse(text.trim()).map_err(|_| "Enter the address of Hermes")?;
    let host = url.host_str().ok_or("Enter the address of Hermes")?;
    let private = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => near(ip),
        // `Server` looks up where the name leads.
        Err(_) => {
            !host.contains('.')
                || [".local", ".lan", ".home.arpa", ".internal", ".ts.net"]
                    .iter()
                    .any(|end| host.ends_with(end))
        }
    };
    match url.scheme() {
        "https" => {}
        "http" if private => {}
        "http" => return Err(OUTSIDE.into()),
        _ => return Err("Enter the address of Hermes".into()),
    }
    Ok(url.as_str().trim_end_matches('/').into())
}

/// A server and the key for it.
#[derive(Clone)]
struct Server {
    address: String,
    key: String,
    client: Client,
}
impl Server {
    fn new(address: &str, key: String) -> Result<Self, String> {
        let address = self::address(address)?;
        let silent = || format!("Hermes does not answer at {address}");
        let mut client = Client::builder()
            // The key goes to no other address.
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(ANSWER);
        let url = tauri::Url::parse(&address).map_err(|_| silent())?;
        if url.scheme() == "http"
            && let Some(name) = url.domain()
        {
            // A name that looks local can still lead out of the network, where anyone on the
            // way could read the key.
            let port = url.port_or_known_default().unwrap_or(80);
            let found = (name, port).to_socket_addrs().map_err(|_| silent())?;
            client = client.resolve_to_addrs(name, &within(found)?);
        }
        let client = client.build().map_err(|_| "Cannot connect to Hermes")?;
        Ok(Self {
            address,
            key,
            client,
        })
    }
    fn find(address: &str) -> Result<Self, String> {
        // The address comes first, because reading the key can take seconds.
        self::address(address)?;
        let key = keys::find(VARIABLE).ok_or(format!(
            "Set {VARIABLE} in your shell profile to the API_SERVER_KEY of your Hermes server, then quit Conch and open it again"
        ))?;
        Self::new(address, key)
    }
    async fn send(&self, request: RequestBuilder) -> Result<Response, String> {
        let response = request
            .bearer_auth(&self.key)
            .send()
            .await
            .map_err(|_| format!("Hermes does not answer at {}", self.address))?;
        match response.status().as_u16() {
            200..300 => Ok(response),
            401 | 403 => Err(format!("Hermes refused the key in {VARIABLE}")),
            404 => Err("Hermes has no such interface. Update Hermes".into()),
            429 | 503 => Err("Hermes is busy. Try again".into()),
            code => Err(format!("Hermes answered with error {code}")),
        }
    }
    /// Waits for an answer that needs no model. An answer that is no JSON counts as empty.
    fn call(&self, request: RequestBuilder) -> Result<Value, String> {
        block_on(async {
            let response = self.send(request.timeout(ANSWER)).await?;
            Ok(response.json().await.unwrap_or_default())
        })
    }
    fn post(&self, path: &str, body: &Value) -> RequestBuilder {
        let url = format!("{}{path}", self.address);
        self.client.post(url).json(body)
    }
    fn check(&self) -> Result<(), String> {
        let url = format!("{}/v1/capabilities", self.address);
        let found = self.call(self.client.get(url))?;
        let features = &found["features"];
        if features["session_chat_streaming"] == true && features["run_stop"] == true {
            Ok(())
        } else {
            Err("This version of Hermes is too old. Update Hermes".into())
        }
    }
}
/// Why Hermes at `address` cannot work, if it cannot.
pub fn problem(address: &str) -> Option<String> {
    Server::find(address)
        .and_then(|server| server.check())
        .err()
}

/// What arrives of a reply.
enum News {
    /// The name of an event and what it says. Both are empty for a sign of life.
    Event(String, Value),
    /// The server refused the message or cannot be reached.
    Failed(String),
}
/// A reply on its way. Dropping it closes the connection, so a server that sends nothing holds
/// up neither a stop nor a thread.
struct Reply {
    news: Receiver<News>,
    task: JoinHandle<()>,
}
impl Reply {
    fn to(server: &Server, request: RequestBuilder) -> Self {
        let (send, news) = channel();
        let server = server.clone();
        let task = spawn(async move {
            let mut response = match server.send(request).await {
                Ok(response) => response,
                Err(error) => {
                    let _ = send.send(News::Failed(error));
                    return;
                }
            };
            let (mut name, mut rest) = (String::new(), vec![]);
            while let Ok(Some(part)) = response.chunk().await {
                rest.extend_from_slice(&part);
                while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
                    let line: Vec<u8> = rest.drain(..=end).collect();
                    let line = String::from_utf8_lossy(&line);
                    let news = if let Some(next) = line.strip_prefix("event:") {
                        name = next.trim().into();
                        continue;
                    } else if let Some(data) = line.strip_prefix("data:") {
                        let data = serde_json::from_str(data.trim()).unwrap_or_default();
                        News::Event(std::mem::take(&mut name), data)
                    } else if line.starts_with(':') {
                        // Hermes sends a comment while a long step runs.
                        News::Event(String::new(), Value::Null)
                    } else {
                        continue;
                    };
                    if send.send(news).is_err() {
                        return;
                    }
                }
            }
        });
        Self { news, task }
    }
}
impl Drop for Reply {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A conversation on a server.
struct Talk {
    server: Server,
    id: String,
    /// The reply that Hermes works on.
    run: Mutex<Option<String>>,
}
/// The conversations that still exist. They hold window text, so none may stay on the server
/// when Conch quits.
static OPEN: Mutex<Vec<Arc<Talk>>> = Mutex::new(vec![]);
/// Tells Hermes to stop what it works on now, if anything. What it begins later goes on, however
/// long this takes.
fn stop(talk: &Talk) -> impl Future<Output = ()> + Send + use<> {
    let (run, server) = (talk.run.locked().take(), talk.server.clone());
    async move {
        if let Some(run) = run {
            let request = server.post(&format!("/v1/runs/{run}/stop"), &json!({}));
            let _ = server.send(request.timeout(ANSWER)).await;
        }
    }
}
async fn end(talk: Arc<Talk>) {
    stop(&talk).await;
    let url = format!("{}/api/sessions/{}", talk.server.address, talk.id);
    let request = talk.server.client.delete(url).timeout(ANSWER);
    let _ = talk.server.send(request).await;
    OPEN.locked().retain(|open| !Arc::ptr_eq(open, &talk));
}
/// Ends every conversation before Conch quits, and waits for that no longer than `patience`.
pub fn shutdown(patience: Duration) {
    close(|_| true, patience);
}
fn close(chosen: impl Fn(&Talk) -> bool, patience: Duration) {
    let open = OPEN.locked().clone();
    let open: Vec<_> = open.into_iter().filter(|talk| chosen(talk)).collect();
    if open.is_empty() {
        return;
    }
    block_on(async {
        let tasks: Vec<_> = open.into_iter().map(|talk| spawn(end(talk))).collect();
        let all = async {
            for task in tasks {
                let _ = task.await;
            }
        };
        let _ = tokio::time::timeout(patience, all).await;
    });
}

#[derive(Default)]
pub struct Hermes {
    address: String,
    prompt: String,
    session: Option<Arc<Talk>>,
    #[cfg(test)]
    key: Option<String>,
}
impl Hermes {
    fn server(&self) -> Result<Server, String> {
        #[cfg(test)]
        if let Some(key) = &self.key {
            return Server::new(&self.address, key.clone());
        }
        Server::find(&self.address)
    }
    fn ensure(&mut self) -> Result<(), String> {
        if self.session.is_some() {
            return Ok(());
        }
        let server = self.server()?;
        let request = server.post(
            "/api/sessions",
            &json!({"title":format!("Conch {}", uuid::Uuid::new_v4())}),
        );
        let made = server.call(request)?;
        let id = made["session"]["id"].as_str().or(made["id"].as_str());
        let id = id.ok_or("Hermes started no conversation")?.to_string();
        let run = Mutex::default();
        let talk = Arc::new(Talk { server, id, run });
        OPEN.locked().push(talk.clone());
        self.session = Some(talk);
        Ok(())
    }
}
/// What the user has to know about an approval, in one line.
fn question(request: &Value) -> String {
    let part = |key: &str| request[key].as_str().unwrap_or_default().trim().to_string();
    let parts = [part("description"), part("command")];
    let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    if parts.is_empty() {
        "Let Hermes go on".into()
    } else {
        format!("Let Hermes do this on its server: {}", parts.join(": "))
    }
}

impl Brain for Hermes {
    fn rest(&mut self) {
        // The conversation holds window text, so it does not stay on the server.
        if let Some(talk) = self.session.take() {
            spawn(end(talk));
        }
    }
    fn choose(&mut self, settings: &ComputerUse) {
        let prompt = format!("{}\n\n{OWN_TOOLS}", prompt(settings));
        if self.address != settings.hermes || self.prompt != prompt {
            self.rest();
            self.address = settings.hermes.clone();
            self.prompt = prompt;
        }
    }
    fn warm(&mut self) {
        // A failure shows when the request comes.
        let _ = self.ensure();
    }
    fn turn(&mut self, message: Message, follow: &mut dyn Follow) -> Result<(), String> {
        if follow.alive() {
            self.ensure()?;
        }
        // Nothing of a request that ended leaves the Mac.
        if !follow.alive() {
            return Ok(());
        }
        let talk = self.session.clone().ok_or("Hermes stopped answering")?;
        let server = &talk.server;
        let input = match message.image {
            Some(data) => json!([
                {"type":"text","text":message.text},
                {"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{data}")}},
            ]),
            None => json!(message.text),
        };
        let body = json!({"input":input,"instructions":self.prompt});
        let result = (|| {
            let path = format!("/api/sessions/{}/chat/stream", talk.id);
            let reply = Reply::to(server, server.post(&path, &body));
            let (mut text, mut heard) = (Lines::default(), Instant::now());
            let (mut stopped, mut told): (Option<Instant>, bool) = (None, false);
            loop {
                if stopped.is_none() && !follow.alive() {
                    stopped = Some(Instant::now());
                }
                if stopped.is_some() && !told && talk.run.locked().is_some() {
                    told = true;
                    spawn(stop(&talk));
                }
                if stopped.is_some_and(|at| at.elapsed() > INTERRUPTED) {
                    return Err("Hermes did not stop".to_string());
                }
                let (name, data) = match reply.news.recv_timeout(Duration::from_millis(20)) {
                    Ok(News::Event(name, data)) => (name, data),
                    Ok(News::Failed(_)) if stopped.is_some() => return Ok(()),
                    Ok(News::Failed(error)) => return Err(error),
                    Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENCE => continue,
                    Err(RecvTimeoutError::Timeout) => return Err("Hermes did not answer".into()),
                    Err(RecvTimeoutError::Disconnected) if stopped.is_some() => return Ok(()),
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err("Hermes ended the connection".into());
                    }
                };
                heard = Instant::now();
                if let Some(id) = data["run_id"].as_str()
                    && !told
                {
                    *talk.run.locked() = Some(id.into());
                }
                let go_on = match name.as_str() {
                    "run.completed" | "run.cancelled" | "done" if stopped.is_some() => {
                        return Ok(());
                    }
                    "run.completed" | "done" => {
                        *talk.run.locked() = None;
                        text.end(follow);
                        return Ok(());
                    }
                    "run.failed" | "run.cancelled" | "run.interrupted" | "error" => {
                        *talk.run.locked() = None;
                        let error = data["error"]["message"].as_str();
                        let error = error
                            .or(data["error"].as_str())
                            .or(data["message"].as_str());
                        return match error {
                            _ if stopped.is_some() => Ok(()),
                            Some(error) => Err(format!("Hermes: {error}")),
                            None => Err("Hermes did not finish".into()),
                        };
                    }
                    _ if stopped.is_some() => true,
                    "assistant.delta" => {
                        text.push(data["delta"].as_str().unwrap_or_default(), follow)
                    }
                    "tool.started" => {
                        let go_on = text.end(follow);
                        follow.uses(data["tool_name"].as_str().unwrap_or("a tool"));
                        go_on
                    }
                    "approval.request" => {
                        // A stop can come at the same moment as the yes.
                        let yes = follow.ask(&question(&data)) && follow.alive();
                        let mut answer = json!({"choice": if yes { "once" } else { "deny" }});
                        for key in ["request_id", "execution_generation"] {
                            if !data[key].is_null() {
                                answer[key] = data[key].clone();
                            }
                        }
                        if data["request_id"].is_null() && !data["prompt_id"].is_null() {
                            answer["request_id"] = data["prompt_id"].clone();
                        }
                        let run = talk.run.locked().clone().unwrap_or_default();
                        server.call(server.post(&format!("/v1/runs/{run}/approval"), &answer))?;
                        // The user can take longer than Hermes is allowed to be silent.
                        heard = Instant::now();
                        yes
                    }
                    _ => true,
                };
                if !go_on {
                    stopped = Some(Instant::now());
                }
            }
        })();
        if result.is_err() {
            self.rest();
        }
        result
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::brain::tests::{Listener, message};
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    type Seen = Arc<Mutex<Vec<(String, String)>>>;
    /// Not even the start of an answer, and an answer that stays open after its events.
    const SILENT: &str = ": open\n\n";
    const OPEN_RUN: &str = "event: run.started\ndata: {\"run_id\":\"r1\"}\n\n: open\n\n";
    /// A server that answers `turn` to each message and records each request with its body.
    fn serve(turn: &'static str, status: u16) -> (Hermes, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen = Seen::default();
        let record = seen.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let record = record.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let (mut head, mut length) = (String::new(), 0);
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) < 3 {
                            break;
                        }
                        if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                            length = size.trim().parse().unwrap();
                        }
                        head.push_str(&line);
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let body = String::from_utf8(body).unwrap();
                    let path = head.lines().next().unwrap_or_default().to_string();
                    let streams = path.contains("/chat/stream");
                    assert!(head.contains("Bearer secret"), "{head}");
                    record.locked().push((path, body));
                    let answer = if streams {
                        turn
                    } else {
                        r#"{"session":{"id":"s1"}}"#
                    };
                    let head = format!("HTTP/1.1 {status} OK\r\nConnection: close\r\n\r\n");
                    if answer != SILENT {
                        let _ = stream.write_all(format!("{head}{answer}").as_bytes());
                    }
                    if answer.ends_with(": open\n\n") {
                        // The connection stays open until Conch closes it.
                        let _ = reader.read(&mut [0]);
                        record.locked().push(("CLOSED".into(), String::new()));
                    }
                });
            }
        });
        let mut hermes = Hermes {
            key: Some("secret".into()),
            ..Hermes::default()
        };
        hermes.choose(&ComputerUse {
            hermes: address,
            ..ComputerUse::default()
        });
        (hermes, seen)
    }
    /// Waits for a request that another thread sends.
    fn wait(seen: &Seen, path: &str) -> String {
        let start = Instant::now();
        loop {
            let all = seen.locked();
            if let Some((_, body)) = all.iter().find(|(seen, _)| seen.starts_with(path)) {
                return body.clone();
            }
            assert!(start.elapsed() < ANSWER, "no {path} in {all:?}");
            drop(all);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_key_goes_only_to_an_address_that_keeps_it_private() {
        for (text, expected) in [
            ("http://10.0.0.4:8642/", Ok("http://10.0.0.4:8642")),
            (" http://127.0.0.1:8642", Ok("http://127.0.0.1:8642")),
            ("http://hermes.local:8642", Ok("http://hermes.local:8642")),
            ("http://100.70.1.2", Ok("http://100.70.1.2")),
            ("http://[::1]:8642", Ok("http://[::1]:8642")),
            (
                "https://hermes.example.com",
                Ok("https://hermes.example.com"),
            ),
            ("http://hermes.example.com", Err("https")),
            ("http://8.8.8.8:8642", Err("https")),
            ("ftp://10.0.0.4", Err("Enter")),
            ("hermes", Err("Enter")),
            ("", Err("Enter")),
        ] {
            match (address(text), expected) {
                (Ok(found), Ok(expected)) => assert_eq!(found, expected),
                (Err(found), Err(part)) => assert!(found.contains(part), "{text}: {found}"),
                (found, _) => panic!("{text}: {found:?}"),
            }
        }
    }
    #[test]
    fn a_reply_arrives_as_lines_and_the_conversation_is_deleted_at_the_end() {
        let turn = concat!(
            "event: run.started\ndata: {\"run_id\":\"r1\"}\n\n",
            ": keepalive\n\n",
            "event: assistant.delta\ndata: {\"run_id\":\"r1\",\"delta\":\"{1}\\n{2\"}\n\n",
            "event: tool.started\ndata: {\"tool_name\":\"web_search\"}\n\n",
            "event: assistant.delta\ndata: {\"delta\":\"{3}\"}\n\n",
            "event: run.completed\ndata: {}\n\n",
        );
        let (mut hermes, seen) = serve(turn, 200);
        let mut listener = Listener::new(|| true, 9);
        let mut picture = message("Open Mail");
        picture.image = Some("aW1n".into());
        assert_eq!(hermes.turn(picture, &mut listener), Ok(()));
        assert_eq!(listener.lines, ["{1}", "{2", "{3}"]);
        assert_eq!(listener.tools, ["web_search"]);
        assert_eq!(hermes.turn(message("More"), &mut listener), Ok(()));
        let sent = wait(&seen, "POST /api/sessions/s1/chat/stream");
        assert!(sent.contains("data:image/jpeg;base64,aW1n"), "{sent}");
        assert!(sent.contains("tools of your own"));
        let begun = |(path, _): &&(String, String)| path.starts_with("POST /api/sessions ");
        assert_eq!(seen.locked().iter().filter(begun).count(), 1);
        hermes.rest();
        wait(&seen, "DELETE /api/sessions/s1");
    }
    #[test]
    fn what_hermes_asks_is_answered_by_the_user() {
        const TURN: &str = concat!(
            "event: approval.request\ndata: {\"run_id\":\"r1\",\"request_id\":\"q1\",\"command\":\"reboot\",\"description\":\"restart the server\"}\n\n",
            "event: run.completed\ndata: {}\n\n",
        );
        for (yes, choice) in [(true, "once"), (false, "deny")] {
            let (mut hermes, seen) = serve(TURN, 200);
            let mut listener = Listener::new(|| true, 9);
            listener.yes = yes;
            assert_eq!(hermes.turn(message("Restart"), &mut listener), Ok(()));
            assert_eq!(
                listener.asked,
                ["Let Hermes do this on its server: restart the server: reboot"]
            );
            let answer = wait(&seen, "POST /v1/runs/r1/approval");
            let answer: Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(answer, json!({"choice":choice,"request_id":"q1"}));
        }
    }
    #[test]
    fn a_line_that_ends_the_turn_stops_the_run() {
        let turn =
            "event: assistant.delta\ndata: {\"run_id\":\"r1\",\"delta\":\"{1}\\n{2}\\n\"}\n\n";
        let (mut hermes, seen) = serve(turn, 200);
        let mut listener = Listener::new(|| true, 1);
        assert_eq!(hermes.turn(message("Open Mail"), &mut listener), Ok(()));
        assert_eq!(listener.lines, ["{1}"]);
        wait(&seen, "POST /v1/runs/r1/stop");
    }
    #[test]
    fn a_stop_ends_a_turn_whatever_the_server_does_and_closes_the_connection() {
        for turn in [SILENT, OPEN_RUN] {
            let (mut hermes, seen) = serve(turn, 200);
            let start = Instant::now();
            let mut listener = Listener::new(|| start.elapsed() < Duration::from_millis(300), 9);
            let _ = hermes.turn(message("Open Mail"), &mut listener);
            assert!(start.elapsed() < INTERRUPTED * 3);
            wait(&seen, "CLOSED");
            wait(&seen, "DELETE /api/sessions/s1");
            let stopped = |(path, _): &(String, String)| path.contains("/runs/r1/stop");
            assert_eq!(seen.locked().iter().any(stopped), turn == OPEN_RUN);
        }
    }
    #[test]
    fn a_stop_that_is_late_ends_only_the_run_it_was_for() {
        let (mut hermes, seen) = serve(SILENT, 200);
        hermes.ensure().unwrap();
        let talk = hermes.session.clone().unwrap();
        *talk.run.locked() = Some("r1".into());
        let late = stop(&talk);
        *talk.run.locked() = Some("r2".into());
        block_on(late);
        wait(&seen, "POST /v1/runs/r1/stop");
        let stopped = |(path, _): &(String, String)| path.contains("r2/stop");
        assert!(!seen.locked().iter().any(stopped));
        assert_eq!(talk.run.locked().as_deref(), Some("r2"));
    }
    #[test]
    fn a_yes_that_a_stop_overtook_is_not_passed_on() {
        /// Says yes and is stopped at the same moment.
        struct Overtaken(bool);
        impl Follow for Overtaken {
            fn alive(&self) -> bool {
                self.0
            }
            fn line(&mut self, _: &str) -> bool {
                true
            }
            fn ask(&mut self, _: &str) -> bool {
                self.0 = false;
                true
            }
            fn uses(&mut self, _: &str) {}
        }
        let asks = "event: approval.request\ndata: {\"run_id\":\"r1\",\"request_id\":\"q1\"}\n\n";
        let (mut hermes, seen) = serve(asks, 200);
        let _ = hermes.turn(message("Restart"), &mut Overtaken(true));
        let answer = wait(&seen, "POST /v1/runs/r1/approval");
        assert!(answer.contains("deny"), "{answer}");
    }
    #[test]
    fn quitting_stops_the_run_and_deletes_the_conversation_before_it_returns() {
        let (mut hermes, seen) = serve(OPEN_RUN, 200);
        let address = hermes.address.clone();
        let turn = std::thread::spawn(move || {
            let start = Instant::now();
            let mut listener = Listener::new(|| start.elapsed() < Duration::from_secs(1), 9);
            let _ = hermes.turn(message("Open Mail"), &mut listener);
        });
        wait(&seen, "POST /api/sessions/s1/chat/stream");
        std::thread::sleep(Duration::from_millis(200));
        close(|talk| talk.server.address == address, ANSWER);
        let paths: Vec<_> = seen.locked().iter().map(|(path, _)| path.clone()).collect();
        for path in ["POST /v1/runs/r1/stop", "DELETE /api/sessions/s1"] {
            assert!(paths.iter().any(|seen| seen.starts_with(path)), "{paths:?}");
        }
        turn.join().unwrap();

        // A server that does not answer holds up nothing.
        let (mut hermes, _) = serve("event: run.completed\ndata: {}\n\n", 200);
        let mut listener = Listener::new(|| true, 9);
        assert_eq!(hermes.turn(message("Open Mail"), &mut listener), Ok(()));
        let address = hermes.address.clone();
        let start = Instant::now();
        close(|talk| talk.server.address == address, Duration::ZERO);
        assert!(start.elapsed() < ANSWER);
    }
    #[test]
    fn a_name_without_https_counts_only_where_it_stays_in_the_network() {
        let at = |ip: &str| std::net::SocketAddr::new(ip.parse().unwrap(), 8642);
        let mixed = [at("2606:4700::1"), at("10.0.0.4"), at("fe80::1")];
        assert_eq!(within(mixed), Ok(vec![at("10.0.0.4"), at("fe80::1")]));
        assert!(within([at("8.8.8.8"), at("2606:4700::1")]).is_err());
        assert!(within([at("::ffff:8.8.8.8")]).is_err());
        assert!(within([at("::ffff:10.0.0.4")]).is_ok());
        // The name is looked up once, and the key goes only there.
        let server = Server::new("http://localhost:1", "secret".into()).unwrap();
        assert!(server.check().unwrap_err().contains("does not answer"));
        let unknown = Server::new("http://no-such-host.invalid", "secret".into());
        assert!(unknown.is_err());
    }
    #[test]
    fn a_request_that_ended_is_not_sent() {
        let (mut hermes, seen) = serve("", 200);
        let mut gone = Listener::new(|| false, 9);
        assert_eq!(hermes.turn(message("private"), &mut gone), Ok(()));
        assert!(seen.locked().is_empty());
    }
    #[test]
    fn failures_name_what_to_do() {
        let failed = "event: run.failed\ndata: {\"error\":\"no model\"}\n\n";
        for (turn, status, expected) in [
            (failed, 200, "Hermes: no model"),
            ("", 200, "Hermes ended the connection"),
            ("", 401, "Hermes refused the key in HERMES_API_KEY"),
            ("", 500, "Hermes answered with error 500"),
        ] {
            let (mut hermes, _) = serve(turn, status);
            let mut listener = Listener::new(|| true, 9);
            let error = hermes.turn(message("Open Mail"), &mut listener);
            assert_eq!(error, Err(expected.into()));
        }
    }
}
