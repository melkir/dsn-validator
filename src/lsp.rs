//! Language server over standard input and output, for editors.
//!
//! It checks a declaration while a person edits it. Corrections are only
//! offered, and the editor applies the one that the person chooses.
use crate::{LISTED, groups::hint, year};
use anyhow::Result;
use dsn_validator::{Action, Change, Edit, Norm, Outcome, Severity, Usage};
use lsp_server::{Connection, Message, Notification, Request, Response};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOptions, CodeActionParams, CodeActionProviderCapability,
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionParams, CompletionTextEdit,
    Diagnostic, DiagnosticSeverity, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentChanges, Hover, HoverContents,
    HoverParams, HoverProviderCapability, MarkupContent, MarkupKind, NumberOrString, OneOf,
    OptionalVersionedTextDocumentIdentifier, Position, PublishDiagnosticsParams, Range,
    SaveOptions, ServerCapabilities, TextDocumentEdit, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncOptions, TextDocumentSyncSaveOptions, TextEdit, Uri,
    WorkspaceEdit,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{cell::OnceCell, collections::BTreeMap, fs, time::Duration};

/// How long the person must stop typing before a check.
const PAUSE: Duration = Duration::from_millis(150);
/// What an editor shows for a byte that it could not read.
const LOST: char = char::REPLACEMENT_CHARACTER;

struct Document {
    uri: Uri,
    version: i32,
    text: String,
    /// The file on the disk is in UTF-8, not in Latin-1.
    utf8: bool,
    /// None until the current text is checked.
    checked: Option<Checked>,
}

#[derive(Default)]
struct Checked {
    year: i32,
    diagnostics: Vec<dsn_validator::Diagnostic>,
    /// The corrections with a single possible answer. They take a few more
    /// checks, so they wait until the editor asks for them.
    automatic: OnceCell<Vec<Change>>,
}

struct Server {
    connection: Connection,
    documents: BTreeMap<String, Document>,
}

pub fn run() -> Result<()> {
    let (connection, threads) = Connection::stdio();
    connection.initialize(serde_json::to_value(capabilities())?)?;
    Server { connection, documents: BTreeMap::new() }.serve()?;
    Ok(threads.join()?)
}

fn capabilities() -> ServerCapabilities {
    let sync = TextDocumentSyncOptions {
        open_close: Some(true),
        change: Some(TextDocumentSyncKind::FULL),
        save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions::default())),
        ..Default::default()
    };
    let actions = CodeActionOptions {
        code_action_kinds: Some(vec![CodeActionKind::QUICKFIX, CodeActionKind::SOURCE_FIX_ALL]),
        ..Default::default()
    };
    let completion = CompletionOptions {
        trigger_characters: Some(vec!["'".into(), ",".into()]),
        ..Default::default()
    };
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Options(sync)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        completion_provider: Some(completion),
        code_action_provider: Some(CodeActionProviderCapability::Options(actions)),
        ..Default::default()
    }
}

/// Columns are counted in UTF-16 units.
fn width(text: &str) -> u32 {
    text.encode_utf16().count().try_into().unwrap_or(u32::MAX)
}

fn position(line: usize, character: u32) -> Position {
    Position { line: line.try_into().unwrap_or(u32::MAX), character }
}

fn on_line(line: usize, start: u32, end: u32) -> Range {
    Range { start: position(line, start), end: position(line, end) }
}

/// A line without the end that Windows adds.
fn tidy(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

/// The part of a line that an error is about.
fn place(line: &str, d: &dsn_validator::Diagnostic) -> (u32, u32) {
    let whole = (0, width(line));
    let Some((id, _)) = line.split_once(',') else {
        return whole;
    };
    let value = (width(id) + 1, width(line));
    match (d.code.as_str(), d.field.as_deref()) {
        ("CV01", _) | (_, None) => whole,
        ("CV10" | "CV11" | "CST-01" | "CST-02" | "CST-04", _) => (0, width(id)),
        (_, Some(field)) if field == id.trim_ascii_end() && value.0 < value.1 => value,
        _ => (0, width(id)),
    }
}

fn diagnostic(range: Range, severity: DiagnosticSeverity, message: String) -> Diagnostic {
    let source = Some("dsn-validator".into());
    Diagnostic { range, severity: Some(severity), source, message, ..Default::default() }
}

/// Text that Markdown shows as it is.
fn plain(text: &str) -> String {
    let special = |c: char| c.is_ascii_punctuation() && !",.;:'()/%".contains(c);
    text.chars().flat_map(|c| special(c).then_some('\\').into_iter().chain([c])).collect()
}

/// What the norm says about a field, in Markdown.
fn describe(norm: &Norm, field: &str) -> Option<String> {
    const VALUES: usize = 40;
    let about = norm.describe(field)?;
    let usage = match about.default_usage {
        Usage::Mandatory => "obligatoire",
        Usage::Conditional => "conditionnelle",
        Usage::Optional => "facultative",
        Usage::Forbidden => "interdite",
    };
    let length = match (about.min_length, about.max_length) {
        (min, max) if min == max => format!("{min}"),
        (min, max) => format!("{min} à {max}"),
    };
    let title = format!("**{}** {}", about.field, plain(about.name));
    let block = format!("Bloc : {}", plain(about.block_name));
    let format = format!("Norme {}, rubrique {usage}, longueur {length}", about.norm);
    let values = about.allowed_values.iter().zip(about.meanings).take(VALUES);
    let mut values: Vec<_> =
        values.map(|(value, meaning)| format!("- `{value}` {}", plain(meaning))).collect();
    if about.allowed_values.len() > VALUES {
        values.push(format!("- et {} autres valeurs", about.allowed_values.len() - VALUES));
    }
    let rules = about.rules.iter();
    let rules = rules.map(|rule| format!("**{}** {}", rule.code, plain(rule.message)));
    let parts = [title, block, format, values.join("\n")].into_iter().chain(rules);
    Some(parts.collect::<Vec<_>>().join("\n\n"))
}

impl Document {
    /// The file as DSN-Val would read it, with one byte for each character.
    fn input(&self) -> Vec<u8> {
        self.text.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect()
    }

    fn line(&self, number: u32) -> Option<&str> {
        self.text.split('\n').nth(number.try_into().ok()?).map(tidy)
    }

    /// Compare with the file, because the encoding is lost in the editor.
    fn look_at_file(&mut self) {
        let path = self.uri.path().as_estr().decode().into_string_lossy();
        // A Windows path looks like /c:/folder.
        let path = path.strip_prefix('/').filter(|path| path.contains(':')).unwrap_or(&path);
        let local = self.uri.scheme().is_some_and(|scheme| scheme.as_str() == "file");
        self.utf8 = local
            && !self.text.is_ascii()
            && fs::read(path).is_ok_and(|bytes| bytes == self.text.as_bytes());
    }

    /// Problems with the characters, which the engine cannot see.
    fn encoding(&self) -> Vec<Diagnostic> {
        if self.utf8 {
            let text = "Le fichier est enregistré en UTF-8, mais une DSN se lit en ISO-8859-1. \
                        Enregistrez-le avec cet encodage.";
            return vec![diagnostic(Range::default(), DiagnosticSeverity::ERROR, text.into())];
        }
        let lines = self.text.split('\n').enumerate();
        let foreign = lines.flat_map(|(number, line)| {
            let foreign = line.char_indices().filter(|(_, c)| u8::try_from(*c).is_err());
            foreign.map(move |(at, c)| {
                let start = width(line.get(..at).unwrap_or_default());
                let range = on_line(number, start, start + width(c.encode_utf8(&mut [0; 4])));
                let text = format!("Le caractère {c} n'existe pas en ISO-8859-1.");
                diagnostic(range, DiagnosticSeverity::ERROR, text)
            })
        });
        foreign.collect()
    }

    /// The editor refuses it if the text changed since.
    fn edit(&self, edits: Vec<TextEdit>) -> WorkspaceEdit {
        let version = Some(self.version);
        let text_document =
            OptionalVersionedTextDocumentIdentifier { uri: self.uri.clone(), version };
        let edits = edits.into_iter().map(OneOf::Left).collect();
        let edits = DocumentChanges::Edits(vec![TextDocumentEdit { text_document, edits }]);
        WorkspaceEdit { document_changes: Some(edits), ..Default::default() }
    }

    /// The change of one line, whose number is the same before and after it.
    fn rewrite(&self, lines: &[&str], change: &Change) -> TextEdit {
        let ending = if self.text.contains("\r\n") { "\r\n" } else { "\n" };
        let at = change.line.saturating_sub(1);
        let end = lines.get(at).map_or(0, |line| width(tidy(line)));
        let (range, new_text) = match (&change.before, &change.after) {
            (Some(_), Some(after)) => (on_line(at, 0, end), tidy(after).into()),
            (Some(_), None) => {
                (Range { start: position(at, 0), end: position(at + 1, 0) }, String::new())
            }
            (None, after) => {
                let after = after.as_deref().unwrap_or_default();
                match lines.last() {
                    // After a last line that has no ending.
                    Some(last) if at >= lines.len() => {
                        let end = width(last);
                        (on_line(lines.len() - 1, end, end), format!("{ending}{after}"))
                    }
                    _ => (on_line(at, 0, 0), format!("{after}{ending}")),
                }
            }
        };
        TextEdit { range, new_text }
    }

    fn action(&self, title: String, edits: Vec<TextEdit>, preferred: bool) -> CodeAction {
        CodeAction {
            title,
            kind: Some(CodeActionKind::QUICKFIX),
            edit: Some(self.edit(edits)),
            is_preferred: Some(preferred),
            ..Default::default()
        }
    }

    /// The corrections of the chosen lines, then those of the whole file.
    fn actions(&self, norm: &Norm, checked: &Checked, chosen: Range) -> Vec<CodeAction> {
        let chosen = |line: Option<usize>| {
            let line = position(line.unwrap_or(1).saturating_sub(1), 0).line;
            (chosen.start.line..=chosen.end.line).contains(&line)
        };
        let input = self.input();
        let lines: Vec<_> = self.text.split('\n').collect();
        let automatic = checked
            .automatic
            .get_or_init(|| norm.suggestions(&input, &checked.diagnostics, checked.year));
        let mut actions = Vec::new();
        for change in automatic.iter().filter(|change| chosen(Some(change.line))) {
            actions.push(self.action(label(change), vec![self.rewrite(&lines, change)], true));
        }
        for d in checked.diagnostics.iter().filter(|d| chosen(d.line)) {
            for (title, edit) in choices(norm, d) {
                // An edit that does not suit the line is not offered.
                let changes = norm.apply(&input, &[edit]).unwrap_or_default();
                let edits: Vec<_> = changes.iter().map(|c| self.rewrite(&lines, c)).collect();
                if !edits.is_empty() {
                    actions.push(self.action(title, edits, false));
                }
            }
        }
        if !automatic.is_empty() {
            let edits = automatic.iter().map(|change| self.rewrite(&lines, change)).collect();
            let title = "Appliquer toutes les corrections automatiques".into();
            let kind = Some(CodeActionKind::SOURCE_FIX_ALL);
            actions.push(CodeAction { kind, ..self.action(title, edits, false) });
        }
        actions
    }

    fn completions(&self, norm: &Norm, at: Position) -> Option<Vec<CompletionItem>> {
        let line = self.line(at.line)?;
        let (id, _) = line.split_once(',')?;
        let start = width(id) + 1;
        if at.character < start {
            return None;
        }
        let about = norm.describe(id.trim_ascii_end())?;
        let range = Range { start: Position { character: start, ..at }, end: at };
        let rest = Range { end: Position { character: width(line), ..at }, ..range };
        let items = about.allowed_values.iter().zip(about.meanings).map(|(value, meaning)| {
            let new_text = format!("'{value}'");
            CompletionItem {
                label: (*value).into(),
                detail: Some((*meaning).into()),
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                // The editor compares it with what the range holds, quote included.
                filter_text: Some(new_text.clone()),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit { range: rest, new_text })),
                ..Default::default()
            }
        });
        Some(items.collect())
    }
}

/// The edits that a person may choose for an error, with their titles.
fn choices(norm: &Norm, d: &dsn_validator::Diagnostic) -> Vec<(String, Edit)> {
    let (Some(line), Some(field)) = (d.line, &d.field) else {
        return Vec::new();
    };
    let edit = |action| Edit { line, field: Some(field.clone()), action };
    let name = d.name.as_deref().unwrap_or_default();
    match d.code.as_str() {
        "CST-03" => {
            let insert = edit(Action::Insert { value: String::new() });
            vec![(format!("Ajouter {field} ({name}), à remplir"), insert)]
        }
        _ if d.unexpected() => vec![(format!("Supprimer {field}"), edit(Action::Delete))],
        "CSL-11" | "CST-06" => {
            let about = norm.describe(field).filter(|about| about.allowed_values.len() <= LISTED);
            let values = about.iter().flat_map(|a| a.allowed_values.iter().zip(a.meanings));
            let values = values.map(|(value, meaning)| {
                let replace = edit(Action::Replace { value: (*value).into() });
                (format!("Remplacer par {value} ({meaning})"), replace)
            });
            values.collect()
        }
        _ => Vec::new(),
    }
}

/// A short name for an automatic correction.
fn label(change: &Change) -> String {
    let bare = |text: &str| -> String {
        text.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect()
    };
    let after = change.after.as_deref().unwrap_or_default();
    if change.before.as_deref().map(bare) == Some(bare(after)) {
        return "Supprimer les espaces superflus".into();
    }
    let value = after.split_once(',').map_or(after, |(_, value)| value.trim_matches('\''));
    format!("Remplacer par {value}")
}

impl Server {
    fn serve(mut self) -> Result<()> {
        loop {
            let waiting = self.documents.values().any(|document| document.checked.is_none());
            let received = if waiting {
                self.connection.receiver.recv_timeout(PAUSE)
            } else {
                self.connection.receiver.recv().map_err(Into::into)
            };
            let message = match received {
                Ok(message) => message,
                Err(error) if error.is_timeout() => {
                    self.check()?;
                    continue;
                }
                // The editor is gone.
                Err(_) => return Ok(()),
            };
            match message {
                Message::Request(request) => {
                    if self.connection.handle_shutdown(&request)? {
                        return Ok(());
                    }
                    let response = self.answer(request)?;
                    self.connection.sender.send(response.into())?;
                }
                Message::Notification(notification) => self.follow(notification)?,
                // The server asks nothing.
                Message::Response(_) => (),
            }
        }
    }

    fn notify(&self, method: &str, params: impl Serialize) -> Result<()> {
        let params = serde_json::to_value(params)?;
        let message = Notification { method: method.into(), params };
        Ok(self.connection.sender.send(message.into())?)
    }

    fn follow(&mut self, Notification { method, params }: Notification) -> Result<()> {
        match method.as_str() {
            "textDocument/didOpen" => {
                let opened = serde_json::from_value::<DidOpenTextDocumentParams>(params)?;
                let opened = opened.text_document;
                let (uri, version, text) = (opened.uri, opened.version, opened.text);
                let mut document = Document { uri, version, text, utf8: false, checked: None };
                document.look_at_file();
                self.documents.insert(document.uri.as_str().into(), document);
            }
            "textDocument/didChange" => {
                let changed: DidChangeTextDocumentParams = serde_json::from_value(params)?;
                let id = changed.text_document;
                let text = changed.content_changes.into_iter().next_back().map(|c| c.text);
                if let (Some(document), Some(text)) =
                    (self.documents.get_mut(id.uri.as_str()), text)
                {
                    (document.version, document.text) = (id.version, text);
                    document.checked = None;
                }
            }
            "textDocument/didSave" => {
                let saved: DidSaveTextDocumentParams = serde_json::from_value(params)?;
                if let Some(document) = self.documents.get_mut(saved.text_document.uri.as_str()) {
                    document.look_at_file();
                    document.checked = None;
                }
            }
            "textDocument/didClose" => {
                let closed: DidCloseTextDocumentParams = serde_json::from_value(params)?;
                let uri = closed.text_document.uri;
                self.documents.remove(uri.as_str());
                self.publish(uri, None, Vec::new())?;
            }
            _ => (),
        }
        Ok(())
    }

    fn publish(&self, uri: Uri, version: Option<i32>, diagnostics: Vec<Diagnostic>) -> Result<()> {
        let params = PublishDiagnosticsParams { uri, diagnostics, version };
        self.notify("textDocument/publishDiagnostics", params)
    }

    /// Check every document whose text is new.
    fn check(&mut self) -> Result<()> {
        let mut found = Vec::new();
        for document in self.documents.values_mut().filter(|d| d.checked.is_none()) {
            let input = document.input();
            let (checked, shown) = examine(document, &input);
            document.checked = Some(checked);
            found.push((document.uri.clone(), Some(document.version), shown));
        }
        for (uri, version, shown) in found {
            self.publish(uri, version, shown)?;
        }
        Ok(())
    }

    fn answer(&mut self, Request { id, method, params }: Request) -> Result<Response> {
        let result = match method.as_str() {
            "textDocument/hover" => reply(params, |params| self.hover(&params)),
            "textDocument/completion" => reply(params, |params| self.complete(&params)),
            "textDocument/codeAction" => {
                // The actions must suit the text that the editor shows.
                self.check()?;
                reply(params, |params| self.act(&params))
            }
            _ => return Ok(Response::new_err(id, -32601, "Method not found".into())),
        };
        Ok(match result {
            Ok(value) => Response::new_ok(id, value),
            Err(error) => Response::new_err(id, -32602, error.to_string()),
        })
    }

    /// An open document and the norm that it follows.
    fn open(&self, uri: &Uri) -> Option<(&Document, &'static Norm)> {
        let document = self.documents.get(uri.as_str())?;
        Some((document, Norm::of(&document.input())))
    }

    fn hover(&self, params: &HoverParams) -> Option<Hover> {
        let at = &params.text_document_position_params;
        let (document, norm) = self.open(&at.text_document.uri)?;
        let line = document.line(at.position.line)?;
        let value = describe(norm, line.split(',').next()?.trim_ascii_end())?;
        let contents = MarkupContent { kind: MarkupKind::Markdown, value };
        let range = on_line(at.position.line.try_into().ok()?, 0, width(line));
        Some(Hover { contents: HoverContents::Markup(contents), range: Some(range) })
    }

    fn complete(&self, params: &CompletionParams) -> Option<Vec<CompletionItem>> {
        let at = &params.text_document_position;
        let (document, norm) = self.open(&at.text_document.uri)?;
        document.completions(norm, at.position)
    }

    fn act(&self, params: &CodeActionParams) -> Option<Vec<CodeAction>> {
        let (document, norm) = self.open(&params.text_document.uri)?;
        Some(document.actions(norm, document.checked.as_ref()?, params.range))
    }
}

fn reply<P: DeserializeOwned, R: Serialize>(
    params: Value,
    answer: impl FnOnce(P) -> R,
) -> serde_json::Result<Value> {
    serde_json::to_value(answer(serde_json::from_value(params)?))
}

/// Check a document. The second part is what the editor shows.
fn examine(document: &Document, input: &[u8]) -> (Checked, Vec<Diagnostic>) {
    let lines: Vec<_> = document.text.split('\n').map(tidy).collect();
    let whole = |at: usize| on_line(at, 0, lines.get(at).map_or(0, |line| width(line)));
    if document.text.contains(LOST) {
        let text = "Le fichier n'est pas ouvert en ISO-8859-1, l'encodage des DSN. Rouvrez-le avec \
                    cet encodage avant de le modifier, sinon ses accents seront perdus.";
        let shown = vec![diagnostic(whole(0), DiagnosticSeverity::ERROR, text.into())];
        return (Checked::default(), shown);
    }
    // The line that names the norm also says how far the check goes.
    let named = lines.iter().position(|line| line.trim_ascii_start().starts_with("S10.G00.00.006"));
    let named = whole(named.unwrap_or(0));
    let mut shown = document.encoding();
    let norm = Norm::of(input);
    let year = year();
    let report = norm.check(input, year);
    let (severity, text) = match report.outcome {
        Outcome::NotChecked => (DiagnosticSeverity::WARNING, report.notice.into()),
        Outcome::Errors | Outcome::NoErrors => {
            (DiagnosticSeverity::INFORMATION, format!("Norme {}. {}", report.norm, report.notice))
        }
    };
    shown.push(diagnostic(named, severity, text));
    shown.extend(report.diagnostics.iter().map(|d| {
        let at = d.line.unwrap_or(1).saturating_sub(1);
        let (start, end) = lines.get(at).map_or((0, 0), |line| place(line, d));
        let severity = match d.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
        };
        // The line does not show a field that is missing.
        let absent = d.field.as_ref().filter(|field| {
            lines.get(at).is_none_or(|line| !line.trim_ascii_start().starts_with(*field))
        });
        let mut message = absent.map_or_else(String::new, |field| format!("{field} "));
        message.extend(d.name.as_ref().map(|name| format!("{name} : ")));
        message += &d.message;
        if let Some(hint) = hint(norm, d) {
            message = format!("{message}\n{hint}");
        }
        let code = Some(NumberOrString::String(d.code.clone()));
        Diagnostic { code, ..diagnostic(on_line(at, start, end), severity, message) }
    }));
    (Checked { year, diagnostics: report.diagnostics, automatic: OnceCell::new() }, shown)
}
