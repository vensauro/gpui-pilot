//! The app: building, starting and stopping it, its output, and its port.

use crate::config::Config;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Lines of the app's output kept for `app_logs`.
const LOG_LINES: usize = 3000;
/// Lines of compiler errors given back.
const ERROR_LINES: usize = 80;

pub struct App {
    config: PathBuf,
    child: Option<Child>,
    port: Option<u16>,
    /// What cargo built last.
    built: Option<PathBuf>,
    /// The app quits when this connection ends, even if this server is killed.
    _hold: Option<TcpStream>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

fn command(words: &[String]) -> Command {
    let mut cmd = Command::new(&words[0]);
    cmd.args(&words[1..]).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn connect(port: u16) -> std::io::Result<TcpStream> {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2))
}

fn tail(lines: &[&str], n: usize) -> String {
    lines[lines.len().saturating_sub(n)..].join("\n")
}

impl App {
    pub fn new(config: PathBuf) -> Self {
        Self {
            config,
            child: None,
            port: None,
            built: None,
            _hold: None,
            logs: Default::default(),
        }
    }

    /// Builds the app; the program to start, if cargo said.
    fn build(config: &Config) -> Result<Option<PathBuf>, String> {
        let words = config.build_command();
        let out = command(&words)
            .current_dir(&config.dir)
            .output()
            .map_err(|e| format!("cannot run {} in {}: {e}", words[0], config.dir.display()))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            // A build command of the app's own may complain on either.
            let said = if config.build.is_some() {
                format!("{stdout}\n{stderr}")
            } else {
                stderr.into_owned()
            };
            let progress = ["Compiling ", "Checking ", "Downloaded ", "Downloading ", "Blocking "];
            let lines: Vec<&str> = said
                .lines()
                .filter(|l| !progress.iter().any(|p| l.trim_start().starts_with(p)))
                .collect();
            return Err(format!(
                "the build failed ({}):\n{}",
                out.status,
                tail(&lines, ERROR_LINES)
            ));
        }
        Ok(program(&stdout))
    }

    pub fn start(&mut self, args: &Value) -> Result<String, String> {
        // Read each time, so changes to it count at once.
        let config = Config::read(&self.config)?;
        let extra: Vec<String> = match &args["args"] {
            Value::Null => Vec::new(),
            list => serde_json::from_value(list.clone()).map_err(|_| "`args` is a list of strings")?,
        };
        self.stop();
        let needs_program = config.run.is_none() && self.built.is_none();
        if args["build"].as_bool() != Some(false) || needs_program {
            self.built = Self::build(&config)?;
        }
        let mut words = match (&config.run, &self.built) {
            (Some(run), _) => run.clone(),
            (None, Some(exe)) => vec![exe.to_string_lossy().into_owned()],
            (None, None) => return Err("cargo built no program; say which with `package` and `bin`".into()),
        };
        words.extend(config.args);
        words.extend(extra);

        let port = match config.port {
            Some(port) if connect(port).is_ok() => {
                return Err(format!(
                    "something else is already on port {port}; close it, or leave `port` out"
                ));
            }
            Some(port) => port,
            None => {
                let free = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr());
                free.map_err(|e| format!("no free port: {e}"))?.port()
            }
        };
        let mut child = command(&words)
            .envs(&config.env)
            .env("GPUI_PILOT_PORT", port.to_string())
            .env("GPUI_PILOT_HOLD", "1")
            .current_dir(&config.dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", words[0]))?;
        self.logs.lock().unwrap().clear();
        self.keep(child.stdout.take());
        self.keep(child.stderr.take());
        let pid = child.id();
        self.child = Some(child);

        // The port opens once the window is up.
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(60) {
            if let Some(Ok(Some(status))) = self.child.as_mut().map(Child::try_wait) {
                self.child = None;
                std::thread::sleep(Duration::from_millis(100)); // the last of its output
                return Err(format!(
                    "the app ended ({status}) before its window opened:\n{}",
                    self.logs(40)
                ));
            }
            if let Some(hold) = connect(port).ok().and_then(held) {
                self._hold = Some(hold);
                self.port = Some(port);
                return Ok(format!("started (pid {pid}, port {port}). Next: app_snapshot."));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let logs = self.logs(40);
        self.stop();
        Err(format!(
            "the app did not open its control port within a minute, so it was closed:\n{logs}"
        ))
    }

    fn keep(&self, pipe: Option<impl Read + Send + 'static>) {
        let (Some(pipe), logs) = (pipe, self.logs.clone()) else {
            return;
        };
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                let mut logs = logs.lock().unwrap();
                if logs.len() == LOG_LINES {
                    logs.pop_front();
                }
                logs.push_back(String::from_utf8_lossy(&line).trim_end().to_string());
            }
        });
    }

    /// Closes the app this server started, and no other.
    pub fn stop(&mut self) -> bool {
        let Some(mut child) = self.child.take() else {
            return false;
        };
        let asked = self.send(&json!({ "cmd": "quit" })).is_ok();
        let since = Instant::now();
        while asked && since.elapsed() < Duration::from_secs(5) && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if matches!(child.try_wait(), Ok(None)) {
            _ = child.kill();
        }
        _ = child.wait();
        self.port = None;
        self._hold = None;
        true
    }

    pub fn logs(&self, n: usize) -> String {
        let logs = self.logs.lock().unwrap();
        if logs.is_empty() {
            return "(no output)".into();
        }
        logs.iter()
            .skip(logs.len().saturating_sub(n))
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// One request to the app, and its answer. An app someone else started
    /// answers too, if the config has its port.
    pub fn send(&mut self, req: &Value) -> Result<Value, String> {
        if let Some(Ok(Some(status))) = self.child.as_mut().map(Child::try_wait) {
            self.child = None;
            self.port = None;
            return Err(format!("the app has ended ({status}):\n{}", self.logs(40)));
        }
        let port = self.port.or_else(|| Config::read(&self.config).ok()?.port);
        let mut conn = port
            .and_then(|p| connect(p).ok())
            .ok_or("the app is not running; use app_start")?;
        // Longer than anything the request itself asks to wait for.
        let asked: u64 = ["timeout_ms", "wait_ms", "duration_ms"]
            .iter()
            .filter_map(|k| req[*k].as_u64())
            .sum();
        let patience = Duration::from_millis(30_000 + asked.min(700_000));
        conn.set_read_timeout(Some(patience)).map_err(|e| e.to_string())?;
        writeln!(conn, "{req}").map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(conn)
            .read_line(&mut line)
            .map_err(|e| format!("no answer from the app within {} s: {e}", patience.as_secs()))?;
        let v: Value = serde_json::from_str(&line).map_err(|_| match self.child.as_mut().map(Child::try_wait) {
            Some(Ok(Some(status))) => format!("the app ended ({status}):\n{}", self.logs(40)),
            _ => format!("the app hung up; its output:\n{}", self.logs(40)),
        })?;
        match v["error"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(v),
        }
    }
}

/// Ties the app to a connection. Waits for the answer: before that, the app may
/// not have read it, and this server being killed would go unnoticed.
fn held(mut conn: TcpStream) -> Option<TcpStream> {
    conn.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    writeln!(conn, "{}", json!({ "cmd": "hold" })).ok()?;
    let read = BufReader::new(&conn).read_line(&mut String::new()).ok()?;
    (read > 0).then_some(conn)
}

/// The last program in cargo's JSON messages.
fn program(messages: &str) -> Option<PathBuf> {
    let messages = messages.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    messages
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program() {
        let messages = r#"{"reason":"compiler-artifact","executable":null}
not json
{"reason":"compiler-artifact","executable":"/x/app"}
{"reason":"build-finished","success":true}"#;
        assert_eq!(program(messages), Some("/x/app".into()));
        assert_eq!(program(""), None);
    }

    #[test]
    fn says_so_when_nothing_runs() {
        let mut app = App::new("no/such.json".into());
        assert!(!app.stop());
        assert!(
            app.send(&json!({ "cmd": "snapshot" }))
                .unwrap_err()
                .contains("app_start")
        );
        assert!(app.start(&json!({})).unwrap_err().contains("such.json"));
    }
}
