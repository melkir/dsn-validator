//! The language server with a scripted editor. Synthetic values only.
use lsp_server::{Message, Notification, Request};
use serde_json::{Value, json};
use std::{
    fs,
    io::BufReader,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const VALID: &str = include_str!("cases/valid.dsn");

struct Editor {
    process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    uri: String,
}

impl Editor {
    fn start(command: &mut Command, uri: &str) -> Self {
        let command = command.arg("lsp").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = command.spawn().unwrap();
        let mut editor = Self {
            input: process.stdin.take().unwrap(),
            output: BufReader::new(process.stdout.take().unwrap()),
            process,
            uri: uri.into(),
        };
        editor.ask("initialize", json!({"capabilities": {}}));
        editor.tell("initialized", json!({}));
        editor
    }

    fn new() -> Self {
        Self::start(&mut Command::new(env!("CARGO_BIN_EXE_dsn")), "untitled:june.dsn")
    }

    fn send(&mut self, message: impl Into<Message>) {
        message.into().write(&mut self.input).unwrap();
    }

    fn receive(&mut self) -> Message {
        Message::read(&mut self.output).unwrap().expect("the server stopped")
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.send(Notification::new(method.into(), params));
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.send(Request::new(1.into(), method.into(), params));
        loop {
            if let Message::Response(response) = self.receive() {
                return response.response_result.unwrap();
            }
        }
    }

    /// The next message of a kind.
    fn wait(&mut self, wanted: &str) -> Value {
        loop {
            match self.receive() {
                Message::Notification(Notification { method, params })
                | Message::Request(Request { method, params, .. })
                    if method == wanted =>
                {
                    return params;
                }
                Message::Notification(_) | Message::Request(_) | Message::Response(_) => (),
            }
        }
    }

    fn diagnostics(&mut self) -> Vec<Value> {
        let shown = self.wait("textDocument/publishDiagnostics");
        shown["diagnostics"].as_array().unwrap().clone()
    }

    fn open(&mut self, text: &str) -> Vec<Value> {
        let document = json!({"uri": self.uri, "languageId": "dsn", "version": 1, "text": text});
        self.tell("textDocument/didOpen", json!({ "textDocument": document }));
        self.diagnostics()
    }

    fn change(&mut self, version: i32, text: &str) {
        let document = json!({"uri": self.uri, "version": version});
        let params = json!({"textDocument": document, "contentChanges": [{"text": text}]});
        self.tell("textDocument/didChange", params);
    }

    fn at(&self, line: usize, character: usize) -> Value {
        let position = json!({"line": line, "character": character});
        json!({"textDocument": {"uri": self.uri}, "position": position})
    }

    fn actions(&mut self, line: usize) -> Vec<Value> {
        let at = json!({"line": line, "character": 0});
        let params = json!({
            "textDocument": {"uri": self.uri},
            "range": {"start": at, "end": at},
            "context": {"diagnostics": []},
        });
        self.ask("textDocument/codeAction", params).as_array().unwrap().clone()
    }

    fn stop(mut self) {
        self.ask("shutdown", Value::Null);
        self.tell("exit", Value::Null);
        assert!(self.process.wait().unwrap().success());
    }
}

/// The text after the action whose title starts so. All characters are ASCII.
fn apply(text: &str, actions: &[Value], title: &str) -> String {
    let named = |action: &&Value| action["title"].as_str().unwrap().starts_with(title);
    let action = actions.iter().find(named).unwrap_or_else(|| panic!("{title} in {actions:?}"));
    let edits = action["edit"]["documentChanges"][0]["edits"].as_array().unwrap();
    let mut starts: Vec<_> = text.match_indices('\n').map(|(at, _)| at + 1).collect();
    starts.insert(0, 0);
    let offset = |at: &Value| {
        let number = |name| usize::try_from(at[name].as_u64().unwrap()).unwrap();
        starts[number("line")] + number("character")
    };
    let mut text = text.to_string();
    for edit in edits.iter().rev() {
        let range = offset(&edit["range"]["start"])..offset(&edit["range"]["end"]);
        text.replace_range(range, edit["newText"].as_str().unwrap());
    }
    text
}

fn line_of(text: &str, field: &str) -> usize {
    text.lines().position(|line| line.starts_with(field)).unwrap()
}

#[test]
fn errors_follow_the_text() {
    let mut editor = Editor::new();
    let shown = editor.open(VALID);
    // Even a file without errors says that the check is partial.
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["severity"], 3);
    assert_eq!(shown[0]["range"]["start"]["line"], line_of(VALID, "S10.G00.00.006"));
    assert!(shown[0]["message"].as_str().unwrap().contains("Contrôle partiel"));

    editor.change(2, &VALID.replace("test@example.org", "nobody"));
    let shown = editor.diagnostics();
    let line = line_of(VALID, "S10.G00.02.004");
    let range = json!({
        "start": {"line": line, "character": 15}, "end": {"line": line, "character": 23},
    });
    assert!(shown.iter().any(|d| d["severity"] == 1 && d["range"] == range), "{shown:?}");

    // Another year has no norm at all.
    editor.change(3, &VALID.replace("P26V01", "P25V01"));
    let shown = editor.diagnostics();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["severity"], 2);
    editor.stop();
}

#[test]
fn corrections_give_a_valid_file() {
    for ending in ["\n", "\r\n"] {
        let valid = VALID.replace('\n', ending);
        let mut editor = Editor::new();
        let broken = valid.replace("'TEST'", "' TEST'").replace("90.001,'39'", "90.001,'12'");
        editor.open(&broken);
        let total = line_of(&broken, "S90.G00.90.001");
        let actions = editor.actions(total);
        assert_eq!(actions[0]["edit"]["documentChanges"][0]["textDocument"]["version"], 1);
        let one = apply(&broken, &actions, "Remplacer par 39");
        assert_eq!(one, broken.replace("90.001,'12'", "90.001,'39'"));
        assert_eq!(apply(&broken, &actions, "Appliquer toutes"), valid);
        let spaces = editor.actions(line_of(&broken, "S10.G00.02.002"));
        let one = apply(&broken, &spaces, "Supprimer les espaces superflus");
        assert_eq!(one, broken.replace("02.002,' TEST'", "02.002,'TEST'"));

        // The actions follow the last text, even before it is checked.
        let field = "S10.G00.02.001";
        let wrong = valid.replace(&format!("{field},'01'"), &format!("{field},'77'"));
        editor.change(2, &wrong);
        let line = line_of(&wrong, field);
        let actions = editor.actions(line);
        assert_eq!(apply(&wrong, &actions, "Remplacer par 01 ("), valid);

        let name = "S10.G00.01.003";
        let missing = valid.replace(&format!("{name},'TEST'{ending}"), "");
        editor.change(3, &missing);
        let shown = editor.diagnostics();
        let named = |d: &Value| d["message"].as_str().unwrap().starts_with(name);
        assert!(shown.iter().any(named), "{shown:?}");
        let actions = editor.actions(line_of(&missing, "S10.G00.01.001"));
        let filled = apply(&missing, &actions, &format!("Ajouter {name}"));
        assert_eq!(filled, valid.replace(&format!("{name},'TEST'"), &format!("{name},''")));

        let unknown =
            valid.replace("S10.G00.02.001", &format!("S10.G00.01.099,'1'{ending}{field}"));
        editor.change(4, &unknown);
        let actions = editor.actions(line);
        assert_eq!(apply(&unknown, &actions, "Supprimer S10.G00.01.099"), valid);
        editor.stop();
    }
}

#[test]
fn hover_and_completion_explain_the_values() {
    let mut editor = Editor::new();
    let line = line_of(VALID, "S10.G00.02.001");
    editor.open(VALID);
    let at = editor.at(line, 3);
    let hover = editor.ask("textDocument/hover", at);
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.contains("- `01` monsieur"), "{text}");
    let at = editor.at(line, 16);
    let items = editor.ask("textDocument/completion", at);
    assert_eq!(items[0]["label"], "01");
    assert_eq!(items[0]["textEdit"]["newText"], "'01'");
    let at = editor.at(line, 3);
    assert_eq!(editor.ask("textDocument/completion", at), Value::Null);
    editor.stop();
}

#[test]
fn a_wrong_encoding_is_reported() {
    let mut editor = Editor::new();
    let shown = editor.open(&VALID.replace("PARIS", "PAR\u{fffd}S"));
    assert_eq!(shown.len(), 1);
    assert!(shown[0]["message"].as_str().unwrap().contains("ISO-8859-1"));
    editor.change(2, &VALID.replace("PARIS", "É’S"));
    let shown = editor.diagnostics();
    let line = line_of(VALID, "S10.G00.01.006");
    let range =
        json!({"start": {"line": line, "character": 17}, "end": {"line": line, "character": 18}});
    assert_eq!(shown[0]["range"], range);
    editor.stop();

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("été 1.dsn");
    let text = VALID.replace("PARIS", "ÉVRY");
    fs::write(&file, &text).unwrap();
    let uri = format!("file://{}/%C3%A9t%C3%A9%201.dsn", folder.path().display());
    let mut editor = Editor::start(&mut Command::new(env!("CARGO_BIN_EXE_dsn")), &uri);
    assert!(editor.open(&text)[0]["message"].as_str().unwrap().contains("UTF-8"));
    let latin: Vec<u8> = text.chars().map(|c| u8::try_from(c).unwrap()).collect();
    fs::write(&file, latin).unwrap();
    editor.tell("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
    assert!(!editor.diagnostics()[0]["message"].as_str().unwrap().contains("UTF-8"));
    editor.stop();
}
