//! The MCP server with a scripted client. Synthetic values only.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const VALID: &str = include_str!("cases/valid.dsn");
const MAIL: &str = "S10.G00.02.004";
const SECRET: &str = "secret-value";

struct Client {
    process: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    folder: tempfile::TempDir,
    /// Everything the assistant can see.
    seen: String,
}

impl Client {
    fn new(capabilities: &Value) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_dsn"))
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut client = Self {
            input: process.stdin.take(),
            output: BufReader::new(process.stdout.take().unwrap()),
            process,
            folder: tempfile::tempdir().unwrap(),
            seen: String::new(),
        };
        // The mail is invalid, one value has spaces and the total is wrong.
        let file = VALID
            .replace("test@example.org", SECRET)
            .replace("S10.G00.02.002,'TEST'", "S10.G00.02.002,' TEST'")
            .replace("90.001,'39'", "90.001,'12'");
        std::fs::write(client.path("in.dsn"), file).unwrap();
        let params = json!({"protocolVersion": "2025-06-18", "capabilities": capabilities});
        client.send(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params}));
        let result = client.receive()["result"].clone();
        assert_eq!(result["protocolVersion"], "2025-06-18");
        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn asking() -> Self {
        Self::new(&json!({"elicitation": {"form": {}, "url": {}}}))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    /// Call a tool and answer the questions. Returns the result and the questions.
    fn call(&mut self, tool: &str, arguments: Value, answers: &[Value]) -> (Value, Vec<Value>) {
        let mut arguments = arguments;
        arguments["path"] = self.path("in.dsn").to_str().unwrap().into();
        let params = json!({"name": tool, "arguments": arguments});
        self.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}));
        let mut answers = answers.iter();
        let mut questions = Vec::new();
        loop {
            let message = self.receive();
            if message["method"] == "elicitation/create" {
                let answer = answers.next().expect("an unexpected question");
                self.send(&json!({"jsonrpc": "2.0", "id": message["id"], "result": answer}));
                questions.push(message["params"].clone());
                continue;
            }
            assert_eq!(message["id"], 1);
            assert!(answers.next().is_none(), "missing question");
            self.seen += &message.to_string();
            return (message["result"].clone(), questions);
        }
    }

    fn json(result: &Value) -> Value {
        assert_eq!(result["isError"], false, "{result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing its input stops the server.
        self.input.take();
        let status = self.process.wait().unwrap();
        assert!(status.success() || std::thread::panicking());
    }
}

fn accept(content: &Value) -> Value {
    json!({"action": "accept", "content": content})
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn errors_are_described_without_values() {
    let mut client = Client::asking();
    let (result, _) = client.call("check", json!({}), &[]);
    let report = Client::json(&result);
    assert_eq!(report["outcome"], "errors");
    let groups = report["groups"].as_array().unwrap();
    let mail = groups.iter().find(|g| g["field"] == MAIL).unwrap();
    assert_eq!((&mail["count"], &mail["first_lines"]), (&1.into(), &json!([16])));
    assert_eq!(report["automatic_corrections"]["count"], 2);
    let (result, _) = client.call("describe", json!({"field": MAIL}), &[]);
    assert_eq!(
        Client::json(&result)["descriptions"][0]["rules"][0]["code"],
        format!("{MAIL}/CSL-11")
    );
    let unnamed = json!({"action": "replace", "line": 16, "value": "a@example.org"});
    let (result, _) = client.call("edit", json!({"edits": [unnamed]}), &[]);
    assert_eq!(result["isError"], true);
    assert!(!client.seen.contains(SECRET) && !client.seen.contains("TEST"));
    assert_eq!(std::fs::read_dir(client.folder.path()).unwrap().count(), 1);
}

#[test]
fn lines_are_shared_only_with_consent() {
    let mut client = Client::asking();
    let arguments = json!({"lines": [16], "reason": "test"});
    let refusal = json!({"action": "decline"});
    let (result, questions) = client.call("show", arguments.clone(), &[refusal]);
    assert_eq!(result["isError"], true);
    assert!(questions[0]["message"].as_str().unwrap().contains(SECRET));
    assert!(!client.seen.contains(SECRET));
    let (result, _) = client.call("show", arguments, &[accept(&json!({}))]);
    let lines = Client::json(&result)["lines"].clone();
    assert_eq!(lines, format!("16: {MAIL},'{SECRET}'\n"));
}

#[test]
fn the_file_is_corrected_only_after_approval() {
    let mut client = Client::asking();
    let original = text(&client.path("in.dsn"));
    let unfinished = json!({"action": "replace", "line": 16, "field": MAIL});
    let (result, _) = client.call("edit", json!({"edits": [unfinished]}), &[]);
    assert_eq!(result["isError"], true);
    let edit =
        json!({"action": "replace", "line": 16, "field": MAIL, "value": "typed@example.org"});
    let edits = json!({"edits": [edit]});
    let refusal = json!({"action": "cancel"});
    let (result, _) = client.call("edit", edits.clone(), &[refusal]);
    assert_eq!(result["isError"], true);
    assert_eq!(text(&client.path("in.dsn")), original);

    let (result, questions) = client.call("edit", edits, &[accept(&json!({}))]);
    let edited = Client::json(&result);
    assert_eq!((&edited["resolved"]["count"], &edited["changes"]["count"]), (&1.into(), &1.into()));
    let approval = questions[0]["message"].as_str().unwrap();
    for expected in [SECRET, "typed@example.org", "in.dsn"] {
        assert!(approval.contains(expected), "{approval}");
    }
    let corrected = VALID.replace("test@example.org", "typed@example.org");
    assert_eq!(text(&client.path("in.dsn")), original.replace(SECRET, "typed@example.org"));
    assert!(!client.seen.contains(SECRET));

    // Without edits, it makes the corrections that need no choice.
    let none = json!({"edits": []});
    let (result, questions) = client.call("edit", none, &[accept(&json!({}))]);
    assert_eq!(Client::json(&result)["outcome"], "no_errors");
    let approval = questions[0]["message"].as_str().unwrap();
    assert!(approval.contains("'12'") && approval.contains("'39'"), "{approval}");
    assert_eq!(text(&client.path("in.dsn")), corrected);

    // Nothing is left to correct, so the user is not even asked.
    let (result, _) = client.call("edit", json!({"edits": []}), &[]);
    assert_eq!(result["isError"], true);
    assert_eq!(std::fs::read_dir(client.folder.path()).unwrap().count(), 1);
}

#[test]
fn nothing_is_shared_or_written_without_a_way_to_ask() {
    let mut client = Client::new(&json!({}));
    for (tool, arguments) in
        [("edit", json!({"edits": []})), ("show", json!({"lines": [16], "reason": "test"}))]
    {
        let (result, _) = client.call(tool, arguments, &[]);
        assert_eq!(result["isError"], true);
    }
    assert!(!client.seen.contains(SECRET));
    assert_eq!(std::fs::read_dir(client.folder.path()).unwrap().count(), 1);
}

#[test]
fn protocol_errors_and_cancellation() {
    let mut client = Client::asking();
    client.send(&json!({"jsonrpc": "2.0", "id": 5, "method": "server/discover"}));
    assert_eq!(client.receive()["error"]["code"], -32601);
    writeln!(client.input.as_mut().unwrap(), "not json").unwrap();
    assert_eq!(client.receive()["error"]["code"], -32700);
    let path = client.path("in.dsn");
    let original = text(&path);
    let params = json!({"name": "edit", "arguments": {"path": path, "edits": []}});
    client.send(&json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": params}));
    assert_eq!(client.receive()["method"], "elicitation/create");
    // Other requests can arrive while the user is thinking.
    client.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list"}));
    client.send(&json!({"jsonrpc": "2.0", "id": 8, "method": "ping"}));
    assert_eq!(client.receive()["id"], 8);
    let cancelled = json!({"requestId": 6});
    client
        .send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": cancelled}));
    assert_eq!(client.receive()["result"]["isError"], true);
    let list = client.receive();
    assert_eq!(list["id"], 7);
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 4);
    assert_eq!(text(&client.path("in.dsn")), original);
}

#[test]
fn a_file_changed_during_the_question_is_kept() {
    let mut client = Client::asking();
    let path = client.path("in.dsn");
    let params = json!({"name": "edit", "arguments": {"path": path, "edits": []}});
    client.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}));
    let question = client.receive()["id"].clone();
    std::fs::write(&path, VALID).unwrap();
    client.send(&json!({"jsonrpc": "2.0", "id": question, "result": accept(&json!({}))}));
    assert_eq!(client.receive()["result"]["isError"], true);
    assert_eq!(text(&path), VALID);
}

#[test]
fn unadvertised_edits_are_rejected_before_approval() {
    let mut client = Client::asking();
    for action in ["rewrite", "append", "move"] {
        let edit = json!({"action": action, "field": MAIL, "line": 16,
            "text": "S10.G00.02.004,'test@example.org'", "value": "test@example.org", "after": 17});
        let (result, _) = client.call("edit", json!({"edits": [edit]}), &[]);
        assert_eq!(result["isError"], true);
        assert!(result["content"][0]["text"].as_str().unwrap().contains("invalid call"));
    }
}
