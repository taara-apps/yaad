//! A model in another app on this computer, asked over the web address scheme
//! that Ollama, LM Studio, llama.cpp and others share (`/v1/chat/completions`).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};
use ureq::http::Uri;

use crate::Answer;

const ASK: &str = "Look at this photo and answer in JSON. \
caption: one short, plain sentence. \
tags: up to 8 single English nouns for the things and the scene, such as Dog, Beach, Sunset, Food or Receipt. \
text: the words that can be read in the photo, or an empty string.";

pub struct Server {
    address: String,
    model: String,
}

/// The address without its end, if it is on this computer.
pub fn local(address: &str) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/').trim_end_matches("/v1");
    let uri: Uri = address.parse().map_err(|_| "This isn't a web address.")?;
    if uri.scheme_str() != Some("http") {
        return Err("The address has to start with http://".into());
    }
    if !matches!(uri.host(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        return Err("The server has to be on this computer: localhost or 127.0.0.1.".into());
    }
    Ok(address.to_owned())
}

fn agent(patience: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        // Straight there, and nowhere else.
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(patience))
        .build()
        .into()
}

impl Server {
    pub fn find(address: &str, model: &str) -> Result<Server, String> {
        let address = local(address)?;
        let mut model = model.to_owned();
        if model.is_empty() {
            let list: Value = agent(Duration::from_secs(10))
                .get(format!("{address}/v1/models"))
                .call()
                .and_then(|mut r| r.body_mut().read_json())
                .map_err(|e| format!("There is no model server at {address}: {e}"))?;
            model = list["data"][0]["id"].as_str().ok_or("The server has no models.")?.to_owned();
        }
        Ok(Server { address, model })
    }

    pub fn look(&self, photo: &Path, patience: Duration, stop: &AtomicBool) -> Result<Answer, String> {
        let bytes = std::fs::read(photo).map_err(|e| e.to_string())?;
        let kind = if bytes.starts_with(b"\x89PNG") { "png" } else { "jpeg" };
        let photo = format!("data:image/{kind};base64,{}", base64::prelude::BASE64_STANDARD.encode(bytes));
        let body = json!({
            "model": self.model,
            "stream": false,
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": ASK},
                {"type": "image_url", "image_url": {"url": photo}},
            ]}],
            "response_format": {"type": "json_schema", "json_schema": {"name": "photo", "strict": true, "schema": {
                "type": "object",
                "properties": {
                    "caption": {"type": "string"},
                    "tags": {"type": "array", "items": {"type": "string"}},
                    "text": {"type": "string"},
                },
                "required": ["caption", "tags", "text"],
                "additionalProperties": false,
            }}},
        });
        // On its own thread, so that `stop` is heard while the model thinks.
        let (send, answer) = channel();
        let url = format!("{}/v1/chat/completions", self.address);
        std::thread::spawn(move || {
            let said = agent(patience)
                .post(url)
                .send_json(body)
                .and_then(|mut r| r.body_mut().read_json::<Value>())
                .map_err(|e| format!("The server didn't answer: {e}"));
            let _ = send.send(said);
        });
        let start = Instant::now();
        loop {
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(said) => return understand(said?["choices"][0]["message"]["content"].as_str().unwrap_or_default()),
                Err(RecvTimeoutError::Disconnected) => return Err("The server didn't answer.".into()),
                Err(RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => return Err("stopped".into()),
                Err(RecvTimeoutError::Timeout) if start.elapsed() > patience => {
                    return Err("The server took too long.".into());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// The JSON in what a model said, with or without words around it.
fn understand(said: &str) -> Result<Answer, String> {
    let json = said.find('{').zip(said.rfind('}')).and_then(|(a, b)| said.get(a..=b));
    let v: Value = json
        .and_then(|j| serde_json::from_str(j).ok())
        .ok_or("The model didn't answer in JSON. Try another model.")?;
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let tags = v["tags"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let tags = tags
        .map(|t| {
            let mut c = t.trim().chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        })
        .collect();
    Ok(Answer { tags, caption: text("caption"), text: text("text") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn stays_on_this_computer() {
        assert_eq!(local(" http://localhost:11434/v1/ ").unwrap(), "http://localhost:11434");
        assert!(local("http://127.0.0.1:1234").is_ok() && local("http://[::1]:80").is_ok());
        for bad in ["", "localhost:11434", "https://localhost", "http://example.com", "http://localhost@example.com", "http://localhost.example.com"] {
            assert!(local(bad).is_err(), "{bad}");
        }
    }

    /// Answers each request with the next of `replies`; returns what was asked.
    fn serve(replies: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for body in replies {
                let (s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut head, mut size) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        size = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head += &line;
                }
                let mut sent = vec![0; size];
                r.read_exact(&mut sent).unwrap();
                asked.push(head + &String::from_utf8(sent).unwrap());
                write!(&s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            asked
        });
        (address, t)
    }

    #[test]
    fn asks_a_server() {
        let said = "Sure! {\"caption\":\"A dog\",\"tags\":[\"dog\",\"beach\"],\"text\":\"\"}";
        let (address, t) = serve(vec![
            json!({"data": [{"id": "llava"}]}).to_string(),
            json!({"choices": [{"message": {"content": said}}]}).to_string(),
        ]);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, b"photo").unwrap();
        let s = Server::find(&address, "").unwrap();
        let a = s.look(&p, Duration::from_secs(10), &AtomicBool::new(false)).unwrap();
        assert_eq!((a.tags, a.caption.as_str()), (vec!["Dog".to_owned(), "Beach".into()], "A dog"));
        let asked = t.join().unwrap();
        assert!(asked[0].starts_with("GET /v1/models"));
        assert!(asked[1].contains("\"llava\"") && asked[1].contains("data:image/jpeg;base64,cGhvdG8="));
    }

    #[test]
    fn no_server_is_an_error() {
        assert!(Server::find("http://127.0.0.1:1", "").is_err());
        assert!(understand("I can't see photos.").is_err());
    }
}
