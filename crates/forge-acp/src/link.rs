//! The running agent program and the messages passed with it: one line
//! of JSON each way per message, numbered so answers find their questions.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, anyhow, bail};
use futures::channel::{mpsc, oneshot};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdin, Command};

/// The version of the protocol this speaks.
const VERSION: u64 = 1;

/// Something the agent sent about a session.
pub(crate) enum Inbound {
    /// News of what it is doing.
    Update(Value),
    /// A question that must be answered: may it do this?
    Permission { id: Value, params: Value },
}

/// Why a request failed, kept apart so the code can be read.
#[derive(Debug)]
struct Refused {
    code: i64,
    message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refused {}

type Answer = oneshot::Sender<anyhow::Result<Value>>;

pub(crate) struct Link {
    label: String,
    stdin: tokio::sync::Mutex<ChildStdin>,
    asked: Mutex<HashMap<u64, Answer>>,
    next: AtomicU64,
    sessions: Mutex<HashMap<String, mpsc::UnboundedSender<Inbound>>>,
    alive: AtomicBool,
    /// The last of what the program wrote to its error output, which is
    /// usually where it says why it could not start.
    complaints: Mutex<String>,
    images: AtomicBool,
    /// How the agent says its user signs in, if it said.
    sign_in: Mutex<Vec<String>>,
    generation: usize,
    /// Held so the program ends when this does.
    _child: Mutex<Child>,
}

static GENERATION: AtomicUsize = AtomicUsize::new(1);

/// Writes an argument so that a shell reads it as one word.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

impl Link {
    pub(crate) async fn start(label: &str, program: &str, args: &[String], line: Option<&str>, env: &[(String, String)], cwd: &Path, through_shell: bool) -> anyhow::Result<Arc<Self>> {
        let mut command = if cfg!(unix) && (through_shell || line.is_some()) {
            // The user's own shell, as at login, knows where their programs are.
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            let line = match line {
                Some(line) => line.to_owned(),
                None => std::iter::once(program).chain(args.iter().map(String::as_str)).map(quoted).collect::<Vec<_>>().join(" "),
            };
            let mut command = Command::new(shell);
            command.arg("-l").arg("-c").arg(format!("exec {line}"));
            command
        } else if let Some(line) = line {
            let mut command = Command::new("cmd");
            command.arg("/C").arg(line);
            command
        } else {
            let mut command = Command::new(program);
            command.args(args);
            command
        };
        command.envs(env.iter().cloned()).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = command.spawn().with_context(|| format!("could not start {label} (`{program}`)"))?;
        let (stdin, stdout, stderr) = (child.stdin.take().context("no input")?, child.stdout.take().context("no output")?, child.stderr.take().context("no error output")?);
        let link = Arc::new(Self {
            label: label.to_owned(),
            stdin: tokio::sync::Mutex::new(stdin),
            asked: Mutex::default(),
            next: AtomicU64::new(1),
            sessions: Mutex::default(),
            alive: AtomicBool::new(true),
            complaints: Mutex::default(),
            images: AtomicBool::new(false),
            sign_in: Mutex::default(),
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
            _child: Mutex::new(child),
        });

        // The listeners hold the link only while they use it: when the
        // last agent using the program is dropped, so is the program.
        let listening = Arc::downgrade(&link);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Some(link) = listening.upgrade() else { return };
                // Anything that is not a message, such as a banner, is passed over.
                if let Ok(message) = serde_json::from_str::<Value>(&line) {
                    link.receive(message).await;
                }
            }
            if let Some(link) = listening.upgrade() {
                link.ended();
            }
        });
        let noting = Arc::downgrade(&link);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Some(noting) = noting.upgrade() else { return };
                let mut kept = noting.complaints.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                kept.push_str(&line);
                kept.push('\n');
                // Only the end of it is of any use.
                if kept.len() > 2000 {
                    let cut = kept.len() - 2000;
                    let cut = (cut..kept.len()).find(|&at| kept.is_char_boundary(at)).unwrap_or(0);
                    kept.drain(..cut);
                }
            }
        });

        let hello = json!({
            "protocolVersion": VERSION,
            // The agent reads, writes and runs things itself, asking first.
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
            "clientInfo": { "name": "forge", "title": "Forge", "version": env!("CARGO_PKG_VERSION") },
        });
        let agreed = link.request("initialize", hello).await.map_err(|error| link.explain(error))?;
        if agreed["protocolVersion"].as_u64() != Some(VERSION) {
            bail!("{label} speaks version {} of the agent protocol and this app speaks version {VERSION}", agreed["protocolVersion"]);
        }
        link.images.store(agreed["agentCapabilities"]["promptCapabilities"]["image"] == true, Ordering::Relaxed);
        *link.sign_in.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            agreed["authMethods"].as_array().into_iter().flatten().filter_map(|method| method["name"].as_str().or(method["id"].as_str()).map(str::to_owned)).collect();
        Ok(link)
    }

    pub(crate) fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    pub(crate) fn generation(&self) -> usize {
        self.generation
    }

    pub(crate) fn takes_images(&self) -> bool {
        self.images.load(Ordering::Relaxed)
    }

    /// Sorts a message from the agent to whoever it is for.
    async fn receive(&self, message: Value) {
        let Some(method) = message["method"].as_str() else {
            // An answer to something asked.
            let Some(id) = message["id"].as_u64() else { return };
            let Some(answer) = self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&id) else { return };
            let _ = answer.send(match message.get("error") {
                Some(error) => Err(anyhow!(Refused { code: error["code"].as_i64().unwrap_or(0), message: error["message"].as_str().unwrap_or("the request failed").to_owned() })),
                None => Ok(message["result"].clone()),
            });
            return;
        };
        let params = message["params"].clone();
        let to_session = |inbound: Inbound| {
            let sessions = self.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match sessions.get(params["sessionId"].as_str().unwrap_or_default()) {
                Some(listener) => listener.unbounded_send(inbound).is_ok(),
                None => false,
            }
        };
        match (method, message.get("id").filter(|id| !id.is_null()).cloned()) {
            ("session/update", None) => drop(to_session(Inbound::Update(params["update"].clone()))),
            ("session/request_permission", Some(id)) => {
                // With nobody listening, it is not allowed.
                if !to_session(Inbound::Permission { id: id.clone(), params: params.clone() }) {
                    self.respond(id, json!({ "outcome": { "outcome": "cancelled" } })).await;
                }
            }
            // Files and terminals were not offered, and nothing else is known.
            (_, Some(id)) => self.send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("this app does not do `{method}`") } })).await,
            _ => {}
        }
    }

    /// The program has gone: everyone waiting on it is told.
    fn ended(&self) {
        self.alive.store(false, Ordering::Relaxed);
        for (_, answer) in self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).drain() {
            let _ = answer.send(Err(anyhow!("{} stopped running", self.label)));
        }
        self.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
    }

    async fn send(&self, message: Value) {
        let mut line = message.to_string();
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        // A failure here shows up as the program having ended.
        let _ = stdin.write_all(line.as_bytes()).await;
        let _ = stdin.flush().await;
    }

    pub(crate) async fn request(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(id, answer);
        if !self.alive() {
            self.asked.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&id);
            bail!("{} stopped running", self.label);
        }
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await;
        answered.await.unwrap_or_else(|_| Err(anyhow!("{} stopped running", self.label)))
    }

    pub(crate) async fn notify(&self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params })).await;
    }

    pub(crate) async fn respond(&self, id: Value, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result })).await;
    }

    /// Hears what the agent sends about a session from now on.
    pub(crate) fn listen(&self, session: &str) -> mpsc::UnboundedReceiver<Inbound> {
        let (tx, rx) = mpsc::unbounded();
        self.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(session.to_owned(), tx);
        rx
    }

    pub(crate) fn forget(&self, session: &str) {
        self.sessions.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(session);
    }

    /// Says what went wrong in terms the user can act on.
    pub(crate) fn explain(&self, error: anyhow::Error) -> anyhow::Error {
        let label = &self.label;
        // The agent's own code for "sign in first".
        if error.downcast_ref::<Refused>().is_some_and(|refused| refused.code == -32000) {
            let ways = self.sign_in.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).join(", ");
            let how = if ways.is_empty() { String::new() } else { format!(" ({ways})") };
            return anyhow!("{label} needs you to sign in first{how}. Run it once in a terminal to do that, then try again.");
        }
        if self.alive() {
            return anyhow!("{label}: {error:#}");
        }
        let said = self.complaints.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).trim().to_owned();
        let last = said.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" ");
        if last.contains("not found") || last.contains("No such file") {
            anyhow!("{label} could not be started: its program is not installed, or not where your shell finds programs. ({last})")
        } else if last.is_empty() {
            anyhow!("{label} stopped running")
        } else {
            anyhow!("{label} stopped running: {last}")
        }
    }
}
