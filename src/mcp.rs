//! Model Context Protocol server over standard input and output.
//!
//! The assistant sees where the errors are, never what the declaration says.
//! The client asks the user directly before a line is shared and before a
//! declaration is corrected.
use crate::{groups::grouped, print, printable, read, review, year};
use anyhow::{Context, Result, bail, ensure};
use dsn_validator::{
    Action, Correction, Diagnostic, Edit, Norm, Report, decode, describe, replace_if_unchanged,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::VecDeque,
    io::{self, BufRead},
    path::{Path, PathBuf},
};

/// Versions with the initialize handshake and questions to the user.
const LATEST: &str = "2025-11-25";
const EARLIER: &str = "2025-06-18";
/// Lines listed for each error.
const LINES: usize = 20;
/// Changes that a person can review in one question.
const REVIEWED: usize = 40;

const INSTRUCTIONS: &str = "\
Checks and corrects French DSN payroll declarations offline. Results are partial: only \
DSN-Val is authoritative, so never call a file compliant.

Tools return error locations and official messages, not the declared values. Workflow: \
check, then describe for the fields involved, then ask the user for the facts you need, then edit.

When lines contradict each other, the check cannot tell which one is right, and neither can you: \
stop and ask the user in your reply, before edit. Most lines agreeing is not an answer. A rule \
may report only the first of the lines concerned.

Never invent or guess a value. If a fact is missing, ask the user. Call show only if the \
current value is needed to go further. Do not read the declaration file with other tools: it \
holds personal data. The edit tool asks the user to approve every change, then corrects the file.

Reply in two or three short sentences, without tables or lists: what is wrong and the one \
question to answer, or what you changed and what is left. Details can wait until the user asks.";

const NO_QUESTIONS: &str = "This client cannot ask the user for approval (MCP elicitation), so \
    nothing was shared or written. The user can edit the file, then run: dsn check FILE";

/// A call from the assistant. The tools file describes each of them.
#[derive(Deserialize)]
#[serde(tag = "name", content = "arguments", rename_all = "snake_case")]
enum Tool {
    Check { path: PathBuf },
    Describe { field: String },
    Show { path: PathBuf, lines: Vec<usize>, reason: String },
    Edit { path: PathBuf, edits: Vec<RequestedEdit> },
}

/// Only the actions advertised in tools.json are available to an assistant.
#[derive(Deserialize)]
struct RequestedEdit {
    line: usize,
    field: String,
    #[serde(flatten)]
    action: RequestedAction,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum RequestedAction {
    Replace { value: String },
    Insert { value: String },
    Delete,
}

impl From<RequestedEdit> for Edit {
    fn from(edit: RequestedEdit) -> Self {
        let action = match edit.action {
            RequestedAction::Replace { value } => Action::Replace { value },
            RequestedAction::Insert { value } => Action::Insert { value },
            RequestedAction::Delete => Action::Delete,
        };
        Self { line: edit.line, field: Some(edit.field), action }
    }
}

/// A request, a notification or an answer.
#[derive(Deserialize)]
struct Message {
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Value,
    result: Option<Answer>,
}

/// What the user did with a question.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Answer {
    Accept,
    Decline,
    Cancel,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Client {
    protocol_version: String,
    capabilities: Capabilities,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Capabilities {
    /// The kinds of question. None at all means forms, which are used here.
    elicitation: Option<Map<String, Value>>,
}

struct Server {
    input: io::Split<io::StdinLock<'static>>,
    /// Whether the client can ask the user a question.
    asks: bool,
    questions: usize,
    /// Messages received while waiting for an answer.
    pending: VecDeque<Message>,
}

pub fn run() -> Result<()> {
    let mut server = Server {
        input: io::stdin().lock().split(b'\n'),
        asks: false,
        questions: 0,
        pending: VecDeque::new(),
    };
    while let Some(message) = server.next()? {
        server.handle(message)?;
    }
    Ok(())
}

fn send(message: &Value) -> io::Result<()> {
    print(&format!("{message}\n"))
}

fn fail(id: &Value, code: i32, message: &str) -> io::Result<()> {
    send(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
}

/// Read a declaration. A device or a pipe could block the server.
fn declaration(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.is_file(), "{} is not a file", path.display());
    read(path)
}

fn line(input: &[u8], number: usize) -> Result<String> {
    let mut lines = input.split(|b| *b == b'\n');
    let line = number.checked_sub(1).and_then(|index| lines.nth(index));
    let line = line.with_context(|| format!("line {number} does not exist"))?;
    Ok(printable(&decode(line.trim_ascii_end())))
}

/// The changed lines, without their values.
fn changes(correction: &Correction<'_>) -> Value {
    let first = correction.changes.iter().take(REVIEWED);
    let first = first.map(|c| json!({"line": c.line, "field": c.field, "automatic": c.reason}));
    json!({"count": correction.changes.len(), "first": first.collect::<Value>()})
}

/// A correction without any declared value.
fn summary(correction: &Correction<'_>) -> Value {
    let list = |found: &[Diagnostic]| {
        let first = found.get(..REVIEWED).unwrap_or(found);
        json!({"count": found.len(), "first": first})
    };
    json!({
        "outcome": correction.after.outcome,
        "changes": changes(correction),
        "resolved": list(&correction.resolved),
        "introduced": list(&correction.introduced),
    })
}

/// Every problem, with its first lines.
fn problems(report: &Report) -> Value {
    let groups = grouped(&report.diagnostics);
    let groups = groups.iter().map(|group| {
        let (d, lines) = (group.first, group.lines().take(LINES).collect::<Vec<_>>());
        json!({
            "code": d.code, "field": d.field, "message": d.message, "severity": d.severity,
            "name": d.name, "count": group.all.len(), "first_lines": lines,
        })
    });
    groups.collect()
}

/// Apply the edits of the assistant, or without any, what needs no choice.
fn correct<'a>(input: &'a [u8], edits: &[Edit]) -> Result<Correction<'a>> {
    let (norm, year) = (Norm::of(input), year());
    norm.correct(input, norm.check(input, year), edits, year)
}

/// The errors of a file, without its values.
fn check(path: &Path) -> Result<Value> {
    let input = declaration(path)?;
    let fixes = correct(&input, &[])?;
    let report = &fixes.before;
    Ok(json!({
        "outcome": report.outcome,
        "notice": report.notice,
        "norm": report.norm,
        "diagnostics": report.diagnostics.len(),
        "groups": problems(report),
        "skipped_rules": report.skipped,
        "automatic_corrections": changes(&fixes),
    }))
}

impl Server {
    fn next(&mut self) -> Result<Option<Message>> {
        match self.pending.pop_front() {
            Some(message) => Ok(Some(message)),
            None => self.receive(),
        }
    }

    /// A new message, or None when the client is gone.
    fn receive(&mut self) -> Result<Option<Message>> {
        while let Some(text) = self.input.next().transpose()? {
            match serde_json::from_slice(&text) {
                Ok(message) => return Ok(Some(message)),
                Err(_) if text.trim_ascii().is_empty() => (),
                Err(_) => fail(&Value::Null, -32700, "Parse error")?,
            }
        }
        Ok(None)
    }

    fn handle(&mut self, message: Message) -> Result<()> {
        // Notifications and late answers need no reply.
        let (Some(id), Some(method)) = (message.id, message.method) else {
            return Ok(());
        };
        let result = match method.as_str() {
            "initialize" => {
                self.initialize(&serde_json::from_value(message.params).unwrap_or_default())
            }
            "ping" => json!({}),
            "tools/list" => {
                let tools: Value = serde_json::from_str(include_str!("mcp/tools.json"))?;
                json!({ "tools": tools })
            }
            "tools/call" => {
                let tool = serde_json::from_value(message.params).context("invalid call");
                let result = tool.and_then(|tool| self.call(&id, tool));
                let failed = result.is_err();
                let text = match result {
                    Ok(value) => value.to_string(),
                    Err(error) => format!("{error:#}"),
                };
                json!({"content": [{"type": "text", "text": text}], "isError": failed})
            }
            _ => return Ok(fail(&id, -32601, "Method not found")?),
        };
        Ok(send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))?)
    }

    fn initialize(&mut self, client: &Client) -> Value {
        let kinds = client.capabilities.elicitation.as_ref();
        self.asks = kinds.is_some_and(|kinds| kinds.is_empty() || kinds.contains_key("form"));
        let earlier = client.protocol_version == EARLIER;
        json!({
            "protocolVersion": if earlier { EARLIER } else { LATEST },
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "dsn-validator", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS,
        })
    }

    fn call(&mut self, id: &Value, tool: Tool) -> Result<Value> {
        match tool {
            Tool::Check { path } => check(&path),
            Tool::Describe { field } => {
                let found = describe(&field);
                ensure!(!found.is_empty(), "this field is not in the norm");
                Ok(json!({ "descriptions": found }))
            }
            Tool::Show { path, lines, reason } => self.show(id, &path, &lines, &reason),
            Tool::Edit { path, edits } => {
                let edits: Vec<_> = edits.into_iter().map(Edit::from).collect();
                self.edit(id, &path, &edits)
            }
        }
    }

    /// Ask the user, not the assistant, to accept. Anything else is an error.
    fn ask(&mut self, call: &Value, message: &str) -> Result<()> {
        ensure!(self.asks, NO_QUESTIONS);
        self.questions += 1;
        let id = Value::from(format!("question-{}", self.questions));
        let schema = json!({"type": "object", "properties": {}});
        let params = json!({"message": message, "requestedSchema": schema});
        send(
            &json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create", "params": params}),
        )?;
        while let Some(message) = self.receive()? {
            match message.method.as_deref() {
                None if message.id.as_ref() == Some(&id) => {
                    return match message.result {
                        Some(Answer::Accept) => Ok(()),
                        _ => bail!("The user refused."),
                    };
                }
                Some("notifications/cancelled")
                    if message.params.get("requestId") == Some(call) =>
                {
                    break;
                }
                Some("ping") => self.handle(message)?,
                _ => self.pending.push_back(message),
            }
        }
        bail!("The question was cancelled.")
    }

    fn show(&mut self, id: &Value, path: &Path, lines: &[usize], reason: &str) -> Result<Value> {
        ensure!((1..=REVIEWED).contains(&lines.len()), "ask for 1 to {REVIEWED} lines");
        let input = declaration(path)?;
        let lines =
            lines.iter().map(|number| Ok(format!("{number}: {}\n", line(&input, *number)?)));
        let text: String = lines.collect::<Result<_>>()?;
        let (path, reason) = (printable(&path.display().to_string()), printable(reason));
        let question = format!(
            "Partager ces lignes de {path} avec l'assistant ? Elles seront envoyées à son \
             fournisseur.\n\n{text}\nRaison donnée par l'assistant : {reason}"
        );
        self.ask(id, &question)?;
        Ok(json!({ "lines": text }))
    }

    fn edit(&mut self, id: &Value, path: &Path, edits: &[Edit]) -> Result<Value> {
        let input = declaration(path)?;
        let correction = correct(&input, edits)?;
        let count = correction.changes.len();
        ensure!(count > 0, "there is nothing to change");
        ensure!(
            count <= REVIEWED,
            "{count} changes are too many to approve in one question (at most {REVIEWED}). Save \
             fewer edits at a time. The user can apply the automatic ones with: dsn check --fix FILE"
        );
        let name = printable(&path.display().to_string());
        let question = format!("Corriger {name} ?\n\n{}", review(&correction)?);
        self.ask(id, &question)?;
        // The user approved changes to what was read, not to a newer version.
        replace_if_unchanged(path, &input, &correction.output)?;
        Ok(summary(&correction))
    }
}
