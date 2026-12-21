//! One long-lived `codex app-server` process, signed in with the user's own account.
//!
//! The app server brings the tools that the user gave Codex. Conch turns them all off, because
//! their actions would pass none of its checks, and ends a turn that uses one anyway.

use super::ComputerUse;
use super::brain::{Brain, Follow, INTERRUPTED, Lines, Message, Process, prompt};
use crate::assistant::{Assistant, AssistantModel};
use serde_json::{Map, Value, json};
use std::time::Instant;

/// The models that computer use offers, the default first. GPT-6 Luna is not among them: it
/// looked for tools of its own instead of naming the next action.
pub const MODELS: [AssistantModel; 2] = [
    AssistantModel {
        id: "gpt-6.2-sol",
        label: "GPT-6.2 Sol",
    },
    AssistantModel {
        id: "gpt-6.3-astra",
        label: "GPT-6.3 Astra",
    },
];
/// Everything that gives the model a tool or runs a command of the user.
const FEATURES: [&str; 20] = [
    "shell_tool",
    "unified_exec",
    "apps",
    "plugins",
    "remote_plugin",
    "hooks",
    "computer_use",
    "browser_use",
    "browser_use_external",
    "in_app_browser",
    "multi_agent",
    "goals",
    "image_generation",
    "view_image",
    "sleep_tool",
    "tool_suggest",
    "memories",
    "shell_snapshot",
    "skill_mcp_dependency_install",
    "workspace_dependencies",
];
/// What a turn may consist of. Anything else is a tool.
const ITEMS: [&str; 4] = [
    "userMessage",
    "agentMessage",
    "reasoning",
    "contextCompaction",
];

struct Link {
    process: Process,
    thread: String,
    /// The number of the last request.
    last: u64,
}
#[derive(Default)]
pub struct Codex {
    model: String,
    prompt: String,
    link: Option<Link>,
}

impl Link {
    fn start(model: &str, prompt: &str) -> Result<Self, String> {
        let mut arguments = vec!["app-server", "-c", "web_search=\"disabled\""];
        arguments.extend(["-c", "project_doc_max_bytes=0"]);
        for feature in FEATURES {
            arguments.extend(["--disable", feature]);
        }
        let mut link = Self {
            process: Process::start(Assistant::Codex, &arguments)?,
            thread: String::new(),
            last: 0,
        };
        let client = json!({"name":"conch","title":"Conch","version":env!("CARGO_PKG_VERSION")});
        link.ask("initialize", json!({"clientInfo":client}))?;
        link.process.send(&json!({"method":"initialized"}))?;
        let account = link.ask("account/read", json!({}))?;
        if account["account"].is_null() && account["requiresOpenaiAuth"] == true {
            return Err("Sign in to Codex to use it here".into());
        }
        // An empty list of servers would only be merged with the user's, so each is turned off.
        let config = link.ask("config/read", json!({}))?;
        let servers = config["config"]["mcp_servers"].as_object();
        let off: Map<String, Value> = servers
            .into_iter()
            .flatten()
            .map(|(name, _)| (format!("mcp_servers.{name}.enabled"), json!(false)))
            .collect();
        let started = link.ask(
            "thread/start",
            json!({
                "model": model, "approvalPolicy": "never", "sandbox": "read-only",
                "ephemeral": true, "baseInstructions": prompt, "config": off,
            }),
        )?;
        let thread = started["thread"]["id"].as_str();
        link.thread = thread.ok_or("Codex started no conversation")?.into();
        let status = link.ask("mcpServerStatus/list", json!({"threadId":link.thread}))?;
        let servers = status["data"].as_array().map(Vec::as_slice);
        let off = |server: &Value| server["runtimeStatus"] == "disabled";
        if !servers.unwrap_or_default().iter().all(off) {
            return Err("Conch could not turn off the tools that Codex has of its own".into());
        }
        Ok(link)
    }
    fn send(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.last += 1;
        let request = json!({"id":self.last,"method":method,"params":params});
        self.process.send(&request)?;
        Ok(self.last)
    }
    /// Sends a request and waits for its answer.
    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send(method, params)?;
        let mut heard = Instant::now();
        loop {
            let Some(event) = self.process.next(&mut heard)? else {
                continue;
            };
            if answers(&event, id) {
                return answer(event);
            }
        }
    }
    /// Refuses what Codex asks of Conch, such as an approval.
    fn refuse(&self, request: &Value) -> Result<(), String> {
        let error = json!({"code":-32601,"message":"not available"});
        self.process
            .send(&json!({"id":request["id"],"error":error}))
    }
}
fn answers(event: &Value, id: u64) -> bool {
    event["id"] == id && event["method"].is_null()
}
fn answer(mut event: Value) -> Result<Value, String> {
    match event["error"]["message"].as_str() {
        Some(message) => Err(format!("Codex: {message}")),
        None => Ok(event["result"].take()),
    }
}

impl Codex {
    fn ensure(&mut self) -> Result<(), String> {
        if self.link.is_none() {
            self.link = Some(Link::start(&self.model, &self.prompt)?);
        }
        Ok(())
    }
}
impl Brain for Codex {
    fn rest(&mut self) {
        self.link = None;
    }
    fn choose(&mut self, settings: &ComputerUse) {
        let prompt = prompt(settings);
        if self.model != settings.codex_model || self.prompt != prompt {
            self.model = settings.codex_model.clone();
            self.prompt = prompt;
            self.link = None;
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
        let mut input = vec![json!({"type":"text","text":message.text,"text_elements":[]})];
        if let Some(data) = message.image {
            let url = format!("data:image/jpeg;base64,{data}");
            input.push(json!({"type":"image","url":url}));
        }
        let link = self.link.as_mut().ok_or("Codex stopped running")?;
        let result = (|| {
            let params = json!({"threadId":link.thread,"effort":"low","input":input});
            let started = link.send("turn/start", params)?;
            let (mut text, mut heard) = (Lines::default(), Instant::now());
            let mut turn: Option<String> = None;
            let (mut stopped, mut told): (Option<Instant>, bool) = (None, false);
            loop {
                if stopped.is_none() && !follow.alive() {
                    stopped = Some(Instant::now());
                }
                // A turn can be interrupted only once its name is known.
                if stopped.is_some()
                    && !told
                    && let Some(turn) = &turn
                {
                    told = true;
                    let params = json!({"threadId":link.thread,"turnId":turn});
                    link.send("turn/interrupt", params)?;
                }
                if stopped.is_some_and(|at| at.elapsed() > INTERRUPTED) {
                    return Err("Codex did not stop".to_string());
                }
                let Some(event) = link.process.next(&mut heard)? else {
                    continue;
                };
                if answers(&event, started) {
                    turn = answer(event)?["turn"]["id"].as_str().map(str::to_string);
                    continue;
                }
                let params = &event["params"];
                let go_on = match event["method"].as_str() {
                    Some("turn/completed") => {
                        return match params["turn"]["status"].as_str() {
                            _ if stopped.is_some() => Ok(()),
                            Some("completed") => {
                                text.end(follow);
                                Ok(())
                            }
                            _ => Err(params["turn"]["error"]["message"]
                                .as_str()
                                .map_or("Codex failed".into(), |error| format!("Codex: {error}"))),
                        };
                    }
                    Some("item/started") if stopped.is_none() => {
                        let kind = params["item"]["type"].as_str().unwrap_or_default();
                        if !ITEMS.contains(&kind) {
                            return Err(
                                "Codex tried to use a tool of its own, so Conch stopped it".into(),
                            );
                        }
                        true
                    }
                    Some("item/agentMessage/delta") if stopped.is_none() => {
                        text.push(params["delta"].as_str().unwrap_or_default(), follow)
                    }
                    // Each message of a reply starts on a new line, but Codex does not say so.
                    Some("item/completed") if stopped.is_none() => text.end(follow),
                    Some(_) if !event["id"].is_null() => {
                        link.refuse(&event)?;
                        true
                    }
                    _ => true,
                };
                if !go_on {
                    stopped = Some(Instant::now());
                }
            }
        })();
        if result.is_err() {
            self.link = None;
        }
        result
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::brain::tests::{Listener, message};
    use super::*;
    use crate::assistant::tests::fake;
    use std::path::Path;

    /// A `codex` that answers the start of a conversation, with `servers` as the state of its
    /// tool servers, and then runs `turn` for each turn.
    fn codex(dir: &Path, account: &str, servers: &str, turn: &str) -> Codex {
        let body = format!(
            r#"for a in "$@"; do printf '%s\n' "$a"; done > args
echo start >> starts
while read -r line; do
printf '%s\n' "$line" >> input
id=$(printf '%s' "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
reply() {{ echo "{{\"id\":$id,\"result\":$1}}"; }}
case "$line" in
*'"initialize"'*) reply '{{}}' ;;
*'"account/read"'*) reply '{account}' ;;
*'"config/read"'*) reply '{{"config":{{"mcp_servers":{{"repl":{{}}}}}}}}' ;;
*'"thread/start"'*) reply '{{"thread":{{"id":"t1"}}}}' ;;
*'"mcpServerStatus/list"'*) reply '{{"data":[{servers}]}}' ;;
*'"turn/start"'*) reply '{{"turn":{{"id":"u1"}}}}'
{turn}
;;
*'"turn/interrupt"'*) echo '{{"method":"turn/completed","params":{{"turn":{{"status":"interrupted"}}}}}}' ;;
esac
done"#
        );
        fake(dir, "codex", &body);
        let mut codex = Codex::default();
        codex.choose(&ComputerUse::default());
        codex
    }
    const ACCOUNT: &str = r#"{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}"#;
    const OFF: &str = r#"{"name":"repl","runtimeStatus":"disabled"}"#;
    const END: &str =
        r#"echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}'"#;
    fn event(method: &str, params: Value) -> String {
        format!("echo '{}'\n", json!({"method":method,"params":params}))
    }
    fn says(text: &str) -> String {
        event("item/agentMessage/delta", json!({"delta":text}))
    }
    fn item(state: &str, kind: &str) -> String {
        event(&format!("item/{state}"), json!({"item":{"type":kind}}))
    }
    fn ask(codex: &mut Codex, keep: usize) -> (Result<(), String>, Vec<String>) {
        let mut listener = Listener::new(|| true, keep);
        let mut message = message("Open Mail");
        message.image = Some("aW1n".into());
        let result = codex.turn(message, &mut listener);
        (result, listener.lines)
    }
    fn read(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn each_message_of_a_reply_arrives_as_lines_and_the_conversation_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let turn = [
            item("started", "agentMessage"),
            says("{1"),
            says("}"),
            item("completed", "agentMessage"),
            item("started", "reasoning"),
            says("{2}"),
            END.into(),
        ];
        let mut codex = codex(dir.path(), ACCOUNT, OFF, &turn.concat());
        let expected = (Ok(()), vec!["{1}".to_string(), "{2}".into()]);
        assert_eq!(ask(&mut codex, 9), expected);
        assert_eq!(ask(&mut codex, 9), expected);
        assert_eq!(read(dir.path(), "starts").lines().count(), 1);
        let input = read(dir.path(), "input");
        assert!(input.contains("data:image/jpeg;base64,aW1n"), "{input}");
        assert!(input.contains(r#""model":"gpt-6.2-sol""#));
    }
    #[test]
    fn the_tools_that_the_user_gave_codex_are_off() {
        let dir = tempfile::tempdir().unwrap();
        let mut off = codex(dir.path(), ACCOUNT, OFF, END);
        assert_eq!(ask(&mut off, 9).0, Ok(()));
        let input = read(dir.path(), "input");
        assert!(
            input.contains(r#""mcp_servers.repl.enabled":false"#),
            "{input}"
        );
        assert!(read(dir.path(), "args").contains("--disable\nshell_tool\n"));
        std::fs::remove_file(dir.path().join("input")).unwrap();

        let on = r#"{"name":"repl","runtimeStatus":"ready"}"#;
        let mut on = codex(dir.path(), ACCOUNT, on, END);
        let error = ask(&mut on, 9).0.unwrap_err();
        assert!(error.contains("could not turn off"), "{error}");
        assert!(!read(dir.path(), "input").contains("turn/start"));
    }
    #[test]
    fn a_turn_that_uses_a_tool_ends() {
        let dir = tempfile::tempdir().unwrap();
        let turn = [item("started", "mcpToolCall"), says("{1}\\n"), END.into()];
        let mut codex = codex(dir.path(), ACCOUNT, OFF, &turn.concat());
        let (result, lines) = ask(&mut codex, 9);
        assert!(result.unwrap_err().contains("a tool of its own"));
        assert!(lines.is_empty() && codex.link.is_none());
    }
    #[test]
    fn what_codex_asks_of_conch_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let request = json!({"id":77,"method":"item/permissions/requestApproval","params":{}});
        let turn = format!("echo '{request}'\n{END}");
        let mut codex = codex(dir.path(), ACCOUNT, OFF, &turn);
        assert_eq!(ask(&mut codex, 9).0, Ok(()));
        // The answer is written by another thread.
        let start = Instant::now();
        while !read(dir.path(), "input").contains(r#""id":77"#) {
            assert!(start.elapsed() < INTERRUPTED, "no answer");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(read(dir.path(), "input").contains(r#"{"error":{"code":-32601"#));
    }
    #[test]
    fn a_line_that_ends_the_turn_interrupts_the_reply() {
        let dir = tempfile::tempdir().unwrap();
        let turn = [says("{1}"), item("completed", "agentMessage"), says("{2}")].concat();
        let mut codex = codex(dir.path(), ACCOUNT, OFF, &turn);
        assert_eq!(ask(&mut codex, 1), (Ok(()), vec!["{1}".to_string()]));
        assert!(read(dir.path(), "input").contains(r#""turnId":"u1""#));
    }
    #[test]
    fn failures_name_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let signed_out = r#"{"account":null,"requiresOpenaiAuth":true}"#;
        let mut out = codex(dir.path(), signed_out, OFF, END);
        assert_eq!(
            ask(&mut out, 9).0.unwrap_err(),
            "Sign in to Codex to use it here"
        );
        let failed = event(
            "turn/completed",
            json!({"turn":{"status":"failed","error":{"message":"usage limit"}}}),
        );
        let mut failing = codex(dir.path(), ACCOUNT, OFF, &failed);
        assert_eq!(ask(&mut failing, 9).0.unwrap_err(), "Codex: usage limit");
        std::fs::remove_file(dir.path().join("codex")).unwrap();
        failing.rest();
        assert_eq!(
            ask(&mut failing, 9).0.unwrap_err(),
            "Codex is not installed"
        );
    }
}
