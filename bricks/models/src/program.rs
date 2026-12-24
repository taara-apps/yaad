//! A model that is a program: one JSON object per line, a request on its
//! standard input and an answer on its standard output.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::Answer;

/// An answer longer than this is a mistake.
const LINE: u64 = 4 << 20;

pub struct Program {
    child: Child,
    lines: Receiver<String>,
    next: u64,
}

#[derive(Deserialize)]
struct Reply {
    id: u64,
    ok: bool,
    #[serde(default)]
    data: Answer,
    #[serde(default)]
    error: String,
}

impl Program {
    pub fn start(run: &Path, dir: &Path) -> Result<Program, String> {
        let mut cmd = Command::new(run);
        cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().map_err(|e| format!("The model didn't start: {e}"))?;
        let out = child.stdout.take().ok_or("no output")?;
        let (send, lines) = channel();
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            loop {
                let mut line = String::new();
                match (&mut out).take(LINE).read_line(&mut line) {
                    Ok(n) if n > 0 && line.ends_with('\n') => {
                        if send.send(line).is_err() {
                            return;
                        }
                    }
                    _ => return,
                }
            }
        });
        Ok(Program { child, lines, next: 1 })
    }

    pub fn look(&mut self, photo: &Path, patience: Duration, stop: &AtomicBool) -> Result<Answer, String> {
        let id = self.next;
        self.next += 1;
        let ask = serde_json::json!({"id": id, "cmd": "look", "arg": {"path": photo}});
        self.child
            .stdin
            .as_mut()
            .ok_or("no input")?
            .write_all(format!("{ask}\n").as_bytes())
            .map_err(|_| "The model stopped.")?;
        let start = Instant::now();
        let line = loop {
            if stop.load(Ordering::Relaxed) {
                return Err("Stopped.".into());
            }
            match self.lines.recv_timeout(Duration::from_millis(100).min(patience)) {
                Ok(line) => break line,
                Err(RecvTimeoutError::Disconnected) => return Err("The model stopped.".into()),
                Err(RecvTimeoutError::Timeout) if start.elapsed() >= patience => {
                    return Err("The model took too long.".into());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let reply: Reply = serde_json::from_str(&line)
            .map_err(|e| format!("The model's answer has a mistake: {e}"))?;
        if reply.id != id {
            return Err("The model answered another question.".into());
        }
        if reply.ok { Ok(reply.data) } else { Err(reply.error) }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // Its input closes first: a polite program ends by itself.
        drop(self.child.stdin.take());
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
