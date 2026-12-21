//! One long-lived `claude` process, signed in with the user's own account.

use super::ComputerUse;
use super::brain::{Brain, Follow, INTERRUPTED, Lines, Message, Process, prompt};
use crate::assistant::Assistant;
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Default)]
pub struct Claude {
    model: String,
    prompt: String,
    process: Option<Process>,
}

impl Claude {
    fn start(&self) -> Result<Process, String> {
        Process::start(
            Assistant::Claude,
            &[
                "--print",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--model",
                &self.model,
                "--effort",
                "low",
                "--system-prompt",
                &self.prompt,
                "--tools",
                "",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--no-session-persistence",
            ],
        )
    }
    fn ensure(&mut self) -> Result<(), String> {
        if self.process.is_none() {
            self.process = Some(self.start()?);
        }
        Ok(())
    }
}

impl Brain for Claude {
    fn rest(&mut self) {
        self.process = None;
    }
    fn choose(&mut self, settings: &ComputerUse) {
        let prompt = prompt(settings);
        if self.model != settings.model || self.prompt != prompt {
            self.model = settings.model.clone();
            self.prompt = prompt;
            self.process = None;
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
        let mut content = vec![json!({"type":"text","text":message.text})];
        if let Some(data) = message.image {
            content.push(json!({"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":data}}));
        }
        let process = self.process.as_ref().ok_or("Claude Code stopped running")?;
        let result = (|| {
            process.send(&json!({"type":"user","message":{"role":"user","content":content}}))?;
            let (mut text, mut heard) = (Lines::default(), Instant::now());
            let mut stopped: Option<Instant> = None;
            loop {
                if stopped.is_none() && !follow.alive() {
                    stopped = Some(Instant::now());
                    process.send(&interrupt())?;
                }
                if stopped.is_some_and(|at| at.elapsed() > INTERRUPTED) {
                    return Err("Claude Code did not stop".to_string());
                }
                let Some(event) = process.next(&mut heard)? else {
                    continue;
                };
                if event["type"] == "result" {
                    if stopped.is_some() {
                        return Ok(());
                    }
                    if event["api_error"] == "no_credential" {
                        return Err("Sign in to Claude Code to use it here".into());
                    }
                    if event["is_error"] == true {
                        return Err(event["result"]
                            .as_str()
                            .map_or("Claude Code failed".into(), |error| {
                                format!("Claude Code: {error}")
                            }));
                    }
                    text.end(follow);
                    return Ok(());
                }
                if stopped.is_none()
                    && let Some(part) = event["event"]["delta"]["text"].as_str()
                    && !text.push(part, follow)
                {
                    stopped = Some(Instant::now());
                    process.send(&interrupt())?;
                }
            }
        })();
        if result.is_err() {
            self.process = None;
        }
        result
    }
}

fn interrupt() -> Value {
    json!({"type":"control_request","request_id":"stop","request":{"subtype":"interrupt"}})
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::brain::tests::{Listener, message};
    use super::*;
    use crate::assistant::tests::fake;
    use std::path::Path;
    use std::time::Duration;

    /// Installs a fake `claude` that records its arguments and each message, and answers a
    /// message with `body`.
    fn install(dir: &Path, body: &str) -> Claude {
        script(
            dir,
            &format!("while read -r line; do\nprintf '%s\\n' \"$line\" >> input\n{body}\ndone"),
        )
    }
    fn script(dir: &Path, body: &str) -> Claude {
        let record = r#"echo start >> starts
for a in "$@"; do printf '%s\n' "$a"; done > args"#;
        fake(dir, "claude", &format!("{record}\n{body}"));
        let mut claude = Claude::default();
        claude.choose(&ComputerUse::default());
        claude
    }
    fn part(text: &str) -> String {
        let delta = json!({"type":"stream_event","event":{"delta":{"text":text}}});
        format!("echo '{delta}'")
    }
    const END: &str = r#"echo '{"type":"result","is_error":false}'"#;
    fn ask(claude: &mut Claude, keep: usize) -> (Result<(), String>, Vec<String>) {
        let mut listener = Listener::new(|| true, keep);
        let result = claude.turn(message("Open Mail"), &mut listener);
        (result, listener.lines)
    }
    fn starts(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("starts"))
            .unwrap()
            .lines()
            .count()
    }
    #[test]
    fn each_line_of_a_reply_arrives_whole_and_the_next_request_continues_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let body = [part("{\\\"do\\\":"), part("1}\\n{2"), part("}"), END.into()].join("\n");
        let mut claude = install(dir.path(), &body.replace("\\\\\\\"", "\\\""));
        let (result, lines) = ask(&mut claude, 9);
        assert_eq!(result, Ok(()));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1], "{2}");
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        assert_eq!(starts(dir.path()), 1);
        claude.rest();
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        assert_eq!(starts(dir.path()), 2);
        let arguments = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert!(arguments.contains("--tools\n\n"), "{arguments}");
        assert!(arguments.contains("--setting-sources\n\n"));
        assert!(arguments.contains("--model\nclaude-opus-5-5\n"));
    }
    #[test]
    fn a_line_that_ends_the_turn_interrupts_the_reply() {
        let dir = tempfile::tempdir().unwrap();
        // It ends the reply only when it is told to.
        let body = format!(
            "case \"$line\" in *interrupt*) {END} ;; *) {} ;; esac",
            part("{1}\\n{2}\\n")
        );
        let mut claude = install(dir.path(), &body);
        let (result, lines) = ask(&mut claude, 1);
        assert_eq!((result, lines), (Ok(()), vec!["{1}".to_string()]));
        let heard = std::fs::read_to_string(dir.path().join("input")).unwrap();
        assert!(heard.contains(r#""subtype":"interrupt""#), "{heard}");
        assert!(heard.contains("Open Mail"));
    }
    #[test]
    fn a_process_that_stops_reading_does_not_hold_up_a_stop() {
        let dir = tempfile::tempdir().unwrap();
        let mut claude = script(dir.path(), "exec sleep 60");
        let start = Instant::now();
        let alive = || start.elapsed() < Duration::from_millis(200);
        let long = message(&"a".repeat(1_000_000));
        let mut listener = Listener::new(alive, 9);
        let error = claude.turn(long, &mut listener).unwrap_err();
        assert_eq!(error, "Claude Code did not stop");
        assert!(start.elapsed() < Duration::from_secs(20));
    }
    #[test]
    fn a_process_that_keeps_talking_does_not_hold_up_a_stop() {
        let dir = tempfile::tempdir().unwrap();
        let talk = format!("while true; do {}; sleep 0.1; done", part("{"));
        let mut claude = install(dir.path(), &talk);
        let start = Instant::now();
        let alive = || start.elapsed() < Duration::from_millis(200);
        let mut listener = Listener::new(alive, usize::MAX);
        let error = claude
            .turn(message("Open Mail"), &mut listener)
            .unwrap_err();
        assert_eq!(error, "Claude Code did not stop");
    }
    #[test]
    fn a_request_that_ended_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut claude = install(dir.path(), END);
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        let mut gone = Listener::new(|| false, 9);
        assert_eq!(claude.turn(message("a private draft"), &mut gone), Ok(()));
        assert_eq!(ask(&mut claude, 9).0, Ok(()));
        let heard = std::fs::read_to_string(dir.path().join("input")).unwrap();
        assert!(!heard.contains("private"), "{heard}");
    }
    #[test]
    fn failures_name_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let signed_out = r#"echo '{"type":"result","is_error":true,"api_error":"no_credential","result":"Not logged in"}'"#;
        let mut claude = install(dir.path(), signed_out);
        let error = ask(&mut claude, 9).0.unwrap_err();
        assert_eq!(error, "Sign in to Claude Code to use it here");
        let mut claude = install(dir.path(), "exit 1");
        let error = ask(&mut claude, 9).0.unwrap_err();
        assert_eq!(error, "Claude Code stopped running");
        std::fs::remove_file(dir.path().join("claude")).unwrap();
        let error = ask(&mut claude, 9).0.unwrap_err();
        assert_eq!(error, "Claude Code is not installed");
    }
}
