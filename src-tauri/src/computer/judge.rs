//! Jev, a model of TypeSafe that answers questions with probabilities. It decides which words in
//! the room are meant for Conch, and when a request is finished.

use super::keys;
use super::voice::Verdict;
use reqwest::Client;
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Duration;
use tauri::async_runtime::block_on;

const VARIABLE: &str = "JEV_API_KEY";
const ADDRESS: &str = "https://api.typesafe.ai/v1";
/// A verdict that takes longer is of no use, because the user waits for it.
const PATIENCE: Duration = Duration::from_millis(1500);

fn client() -> Option<&'static Client> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let make = || {
        let client = Client::builder().redirect(reqwest::redirect::Policy::none());
        client.timeout(PATIENCE).build().ok()
    };
    CLIENT.get_or_init(make).as_ref()
}
/// What Jev is asked about `words`. `before` is the request that came before them.
fn question(words: &str, before: &str) -> Value {
    let noul = |instructions: &str| json!({"type": "noul", "instructions": instructions});
    json!({
        "model": "jev-latest",
        "state": {"utterance": words, "previous_request": before},
        "questions": {
            "meant": noul("Is this utterance addressed to the voice assistant on the user's computer, as a request, question, or correction for it?"),
            "finished": noul("Has the speaker finished this request, so that nothing more has to follow?"),
        },
    })
}
fn verdict(answer: &Value) -> Option<Verdict> {
    let noul = |name: &str| answer["answers"][name]["noul"].as_f64().map(|p| p as f32);
    noul("meant")
        .zip(noul("finished"))
        .map(|(meant, finished)| Verdict { meant, finished })
}
/// What Jev says about `words`, or nothing when it does not answer in time. Nothing is sent
/// unless the words are still `wanted` once the key is found.
pub fn ask(words: &str, before: &str, wanted: &dyn Fn() -> bool) -> Option<Verdict> {
    ask_at(ADDRESS, &keys::known(VARIABLE)?, words, before, wanted)
}
fn ask_at(
    address: &str,
    key: &str,
    words: &str,
    before: &str,
    wanted: &dyn Fn() -> bool,
) -> Option<Verdict> {
    if !wanted() {
        return None;
    }
    let request = client()?.post(format!("{address}/systemone"));
    let request = request.bearer_auth(key).json(&question(words, before));
    let answer = block_on(async {
        let response = request.send().await.ok()?.error_for_status().ok()?;
        response.json::<Value>().await.ok()
    });
    verdict(&answer?)
}
/// Why Jev cannot be used, if it cannot.
pub fn problem() -> Option<String> {
    let Some(key) = keys::find(VARIABLE) else {
        return Some(format!(
            "Set {VARIABLE} in your shell profile, then quit Conch and open it again"
        ));
    };
    problem_at(ADDRESS, &key)
}
fn problem_at(address: &str, key: &str) -> Option<String> {
    let request = client()?.get(format!("{address}/models")).bearer_auth(key);
    let request = request.timeout(Duration::from_secs(10));
    // The timer starts in here, because it needs the runtime.
    match block_on(async { request.send().await }) {
        Ok(response) if response.status().is_success() => None,
        Ok(response) if matches!(response.status().as_u16(), 401 | 403) => {
            Some(format!("TypeSafe refused the key in {VARIABLE}"))
        }
        _ => Some("TypeSafe does not answer. Try again later".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    /// A server that gives one answer and returns what it was asked.
    fn serve(
        status: u16,
        answer: Option<&'static str>,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut seen = vec![];
            let mut part = [0; 4096];
            loop {
                let count = stream.read(&mut part).unwrap_or(0);
                seen.extend_from_slice(&part[..count]);
                let text = String::from_utf8_lossy(&seen).into_owned();
                let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    let head = head.to_lowercase();
                    let length = head.split("content-length: ").nth(1);
                    let length = length.and_then(|rest| rest.lines().next()?.parse().ok());
                    body.len() >= length.unwrap_or(0)
                });
                if whole || count == 0 {
                    let Some(answer) = answer else {
                        std::thread::sleep(PATIENCE * 2);
                        return text;
                    };
                    let length = answer.len();
                    let head = format!("HTTP/1.1 {status} OK\r\nContent-Length: {length}\r\n\r\n");
                    let _ = stream.write_all(format!("{head}{answer}").as_bytes());
                    return text;
                }
            }
        });
        (address, asked)
    }
    #[test]
    fn a_verdict_is_two_probabilities_about_the_words() {
        let answer = r#"{"answers":{"meant":{"type":"noul","noul":0.9},"finished":{"type":"noul","noul":0.25}}}"#;
        let (address, asked) = serve(200, Some(answer));
        let found = ask_at(&address, "secret", "open it", "find the invoice", &|| true);
        let expected = Verdict {
            meant: 0.9,
            finished: 0.25,
        };
        assert_eq!(found, Some(expected));
        let asked = asked.join().unwrap();
        assert!(asked.contains("Bearer secret"));
        assert!(asked.contains(r#""utterance":"open it""#), "{asked}");
        assert!(asked.contains("find the invoice"));
    }
    #[test]
    fn no_verdict_comes_from_a_failure_or_a_slow_answer() {
        for (status, answer) in [(500, Some("{}")), (200, Some("{}")), (200, None)] {
            let (address, _) = serve(status, answer);
            let start = Instant::now();
            assert_eq!(ask_at(&address, "secret", "open it", "", &|| true), None);
            assert!(start.elapsed() < PATIENCE * 2);
        }
    }
    #[test]
    fn words_that_were_called_off_are_never_sent() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        assert_eq!(ask_at(&address, "secret", "open it", "", &|| false), None);
        assert!(listener.accept().is_err());
    }
    #[test]
    fn a_refused_key_is_named() {
        let (address, _) = serve(401, Some("{}"));
        let problem = problem_at(&address, "secret").unwrap();
        assert!(problem.contains(VARIABLE), "{problem}");
        let (address, _) = serve(200, Some("{}"));
        assert_eq!(problem_at(&address, "secret"), None);
        let gone = problem_at("http://127.0.0.1:1", "secret").unwrap();
        assert!(gone.contains("does not answer"), "{gone}");
    }
}
