//! Claude Code: `claude -p` with JSON lines both ways, the channel its Agent SDK uses.

use std::collections::HashMap;
use std::fs;

use rie_core::{Agent, Deed, FileChange, Halt, Work};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::protocol::*;
use crate::show;

const ME: Agent = Agent::ClaudeCode;

pub struct Claude {
    resumes: bool,
    session: String,
    reported: bool,
    ready: bool,
    /// Said before Claude Code was ready.
    early: Vec<String>,
    /// What was said and not answered yet, and whether Claude Code is done with it.
    owed: Vec<(String, bool)>,
    /// Whether results name the messages they answer.
    names_answers: bool,
    /// `idle` once no further turn follows. Not every version reports it.
    state: Option<String>,
    running: bool,
    /// The kind of error the last answer reported.
    error: Option<String>,
    failure: Option<Halt>,
    edits: HashMap<String, (String, Value)>,
}

impl Claude {
    pub fn new(session: Option<String>) -> Self {
        Self {
            resumes: session.is_some(),
            session: session.unwrap_or_else(|| Uuid::new_v4().to_string()),
            reported: false,
            ready: false,
            early: Vec::new(),
            owed: Vec::new(),
            names_answers: false,
            state: None,
            running: false,
            error: None,
            failure: None,
            edits: HashMap::new(),
        }
    }

    fn control(request: Value) -> Out {
        let id = Uuid::new_v4().to_string();
        Out::Send(json!({"type": "control_request", "request_id": id, "request": request}))
    }

    fn send(&mut self, text: &str, out: &mut Vec<Out>) {
        let id = Uuid::new_v4().to_string();
        out.push(Out::Send(json!({
            "type": "user",
            "message": {"role": "user", "content": text},
            "parent_tool_use_id": null,
            "session_id": self.session,
            "uuid": id,
            // Taken as written: no `@file` and no `/command` is read into it.
            "client_composed": true,
        })));
        self.owed.push((id, false));
        self.running = true;
    }

    fn system(&mut self, line: &Value, out: &mut Vec<Out>) {
        match line["subtype"].as_str() {
            Some("init") => {
                self.running = true;
                if let Some(session) = line["session_id"].as_str()
                    && (!self.reported || session != self.session)
                {
                    self.reported = true;
                    self.session = session.into();
                    out.push(Out::Session(session.into()));
                }
            }
            Some("session_state_changed") => {
                self.state = line["state"].as_str().map(str::to_owned);
                if self.state.as_deref() == Some("idle") {
                    self.owed.retain(|(_, done)| !done);
                    self.settle(out);
                }
            }
            Some("command_lifecycle") => self.lifecycle(line),
            _ => {}
        }
    }

    /// A message that a hook stopped is never named by a result, only here.
    fn lifecycle(&mut self, line: &Value) {
        if let Some("completed" | "cancelled" | "discarded") = line["state"].as_str() {
            for (id, done) in &mut self.owed {
                *done |= line["command_uuid"] == id.as_str();
            }
        }
    }

    fn assistant(&mut self, line: &Value, out: &mut Vec<Out>) {
        let main = line["parent_tool_use_id"].is_null();
        if main {
            self.running = true;
            self.error = line["error"].as_str().map(str::to_owned);
        }
        for block in line["message"]["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                // The text of an error comes again with the result.
                Some("text") if main && self.error.is_none() => {
                    if let Some(text) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                        out.push(Out::Said(text.into()));
                    }
                }
                Some("tool_use") => {
                    if let (Some(id), Some(work)) = (block["id"].as_str(), step(block)) {
                        out.push(Out::Began(id.into(), work));
                    }
                    if let (Some(id), Some(tool @ ("Edit" | "Write" | "NotebookEdit"))) =
                        (block["id"].as_str(), block["name"].as_str())
                    {
                        let edit = (tool.to_owned(), block["input"].clone());
                        self.edits.insert(id.into(), edit);
                    }
                }
                _ => {}
            }
        }
    }

    /// The results of tools come back as messages of the user.
    fn user(&mut self, line: &Value, out: &mut Vec<Out>) {
        for block in line["message"]["content"].as_array().into_iter().flatten() {
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            let edit = self.edits.remove(id);
            let worked = block["is_error"] != true;
            let over = Out::Over(id.into(), worked);
            let Some((tool, input)) = edit.filter(|_| worked) else {
                out.push(over);
                continue;
            };
            let path = match tool.as_str() {
                "NotebookEdit" => text(&input["notebook_path"]),
                _ => text(&input["file_path"]),
            }
            .to_owned();
            let mut lines: Vec<String> = line["tool_use_result"]["structuredPatch"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|hunk| hunk["lines"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .filter(|line| line.starts_with(['+', '-', ' ']))
                .map(str::to_owned)
                .collect();
            if lines.is_empty() {
                lines = match tool.as_str() {
                    "Edit" => show::diff(text(&input["old_string"]), text(&input["new_string"])),
                    "Write" => show::marked('+', text(&input["content"])),
                    _ => show::marked('+', text(&input["new_source"])),
                };
            }
            out.extend([Out::Changed(FileChange { path, lines }), over]);
        }
    }

    fn result(&mut self, line: &Value, out: &mut Vec<Out>) {
        let error = self.error.take();
        self.failure = None;
        if line["is_error"] == true || line["subtype"] != "success" {
            let said = line["errors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .chain(line["result"].as_str())
                .find(|text| !text.trim().is_empty())
                .unwrap_or_default();
            let status = line["api_error_status"].as_i64();
            let why = if error.as_deref() == Some("authentication_failed") || status == Some(401) {
                signed_out(ME)
            } else if matches!(error.as_deref(), Some("rate_limit" | "billing_error"))
                || status == Some(429)
            {
                used_up(ME)
            } else if said.contains("No conversation found") {
                lost_session()
            } else {
                if !said.is_empty() {
                    out.push(Out::Said(said.into()));
                }
                if said.contains("[auto_mode_unchecked]") {
                    left_unchecked()
                } else if error.as_deref() == Some("server_error")
                    || status.is_some_and(|status| status >= 500)
                {
                    no_answer_from_its_maker(ME)
                } else {
                    went_wrong(ME)
                }
            };
            if !self.ready {
                out.push(Out::Broken(why));
                return;
            }
            self.failure = Some(why);
        }
        self.count_answers(line);
        // Without a state to go by, the count of waiting messages is all there is.
        let more = line["queued_turn_count"].as_i64().unwrap_or(0) > 0;
        if !(more && self.state.is_none()) {
            self.settle(out);
        }
    }

    fn count_answers(&mut self, line: &Value) {
        let named: Vec<&str> = match line["user_message_uuids"].as_array() {
            Some(ids) => ids.iter().filter_map(Value::as_str).collect(),
            None => line["user_message_uuid"].as_str().into_iter().collect(),
        };
        if !named.is_empty() {
            self.names_answers = true;
            self.owed.retain(|(id, _)| !named.contains(&id.as_str()));
        } else if !self.names_answers
            && matches!(line["origin"]["kind"].as_str(), None | Some("human"))
            && !self.owed.is_empty()
        {
            self.owed.remove(0);
        }
        self.owed.retain(|(_, done)| !done);
    }

    fn settle(&mut self, out: &mut Vec<Out>) {
        let idle = matches!(self.state.as_deref(), None | Some("idle"));
        if self.running && self.owed.is_empty() && idle {
            self.running = false;
            self.edits.clear();
            out.push(Out::Ended(self.failure.take().map_or(Ok(()), Err)));
        }
    }

    fn request(&mut self, line: &Value, out: &mut Vec<Out>) {
        let (id, request) = (&line["request_id"], &line["request"]);
        let answer = |response: Value| {
            json!({
                "type": "control_response",
                "response": {"subtype": "success", "request_id": id, "response": response},
            })
        };
        let deny = |why: &str| answer(json!({"behavior": "deny", "message": why}));
        let (tool, input) = (text(&request["tool_name"]), &request["input"]);
        if request["subtype"] != "can_use_tool" {
            out.push(Out::Send(json!({
                "type": "control_response",
                "response": {"subtype": "error", "request_id": id, "error": "not supported"},
            })));
        } else if tool == "AskUserQuestion" {
            out.push(Out::Said(question(input)));
            out.push(Out::Send(deny(QUESTION_SHOWN)));
        } else if tool.is_empty() || !input.is_object() {
            out.push(Out::Said(refused_unseen()));
            out.push(Out::Send(deny("The request did not say what it would do.")));
        } else {
            let reason = [&input["description"], &request["decision_reason"]];
            out.push(Out::Ask(Box::new(Ask {
                key: key(id),
                reason: reason.iter().find_map(|r| show::reason(r.as_str())),
                detail: show::visible(&detail(tool, input)),
                // The input goes back unchanged, so what runs is what was shown.
                yes: answer(json!({"behavior": "allow", "updatedInput": input})),
                no: deny("The user said no."),
                unanswered: None,
            })));
        }
    }
}

impl Protocol for Claude {
    fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "auto",
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
        ]
        .map(str::to_owned)
        .into();
        args.push(
            if self.resumes {
                "--resume"
            } else {
                "--session-id"
            }
            .into(),
        );
        args.push(self.session.clone());
        args
    }

    fn open(&mut self, out: &mut Vec<Out>) {
        out.push(Self::control(
            json!({"subtype": "initialize", "hooks": null}),
        ));
    }

    fn ready(&self) -> bool {
        self.ready
    }

    fn say(&mut self, text: &str, out: &mut Vec<Out>) {
        if self.ready {
            self.send(text, out);
        } else {
            self.early.push(text.into());
        }
    }

    fn interrupt(&mut self, out: &mut Vec<Out>) {
        out.push(Self::control(
            json!({"subtype": "interrupt", "cancel_queued": true}),
        ));
        self.owed.clear();
    }

    fn line(&mut self, line: &Value, out: &mut Vec<Out>) {
        match line["type"].as_str() {
            // The first reply is to `initialize`; nothing waits for the one to `interrupt`.
            Some("control_response") if !self.ready => {
                if line["response"]["subtype"] == "success" {
                    self.ready = true;
                    for text in std::mem::take(&mut self.early) {
                        self.send(&text, out);
                    }
                } else {
                    out.push(Out::Broken(went_wrong(ME)));
                }
            }
            Some("control_request") => self.request(line, out),
            Some("control_cancel_request") => out.push(Out::AskGone(key(&line["request_id"]))),
            Some("system") => self.system(line, out),
            Some("assistant") => self.assistant(line, out),
            Some("user") => self.user(line, out),
            Some("result") => self.result(line, out),
            _ => {}
        }
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn key(id: &Value) -> String {
    id.to_string()
}

/// Exactly what a tool would do. Anything that has no form of its own is shown as the
/// whole input.
fn detail(tool: &str, input: &Value) -> String {
    let has = |names: &[&str]| names.iter().all(|name| input[name].is_string());
    let (shown, used): (String, &[&str]) = match tool {
        "Bash" | "PowerShell" if has(&["command"]) => {
            (text(&input["command"]).into(), &["command"])
        }
        "Edit" if has(&["file_path", "old_string", "new_string"]) => {
            let lines = show::diff(text(&input["old_string"]), text(&input["new_string"]));
            let shown = show::change(text(&input["file_path"]), &lines);
            (shown, &["file_path", "old_string", "new_string"])
        }
        "Write" if has(&["file_path", "content"]) => {
            let path = text(&input["file_path"]);
            // What is lost counts too, so the file as it is now is compared.
            let now = fs::read(path).unwrap_or_default();
            let lines = show::diff(&String::from_utf8_lossy(&now), text(&input["content"]));
            (show::change(path, &lines), &["file_path", "content"])
        }
        _ => return format!("{tool}\n{}", show::json(input)),
    };
    let rest = input
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, value)| {
            !used.contains(&name.as_str()) && !matches!(value, Value::Null | Value::Bool(false))
        });
    rest.fold(shown, |shown, (name, value)| {
        if name == "description" {
            return shown;
        }
        format!("{shown}\n{name}: {value}")
    })
}

fn question(input: &Value) -> String {
    let mut lines = Vec::new();
    for question in input["questions"].as_array().into_iter().flatten() {
        lines.push(text(&question["question"]).to_owned());
        for option in question["options"].as_array().into_iter().flatten() {
            let (label, about) = (text(&option["label"]), text(&option["description"]));
            lines.push(match about {
                "" => format!("- {label}"),
                about => format!("- {label}: {about}"),
            });
        }
    }
    lines.join("\n")
}

/// What a call of a tool does. A question is shown as one instead.
fn step(call: &Value) -> Option<Work> {
    let (tool, input) = (text(&call["name"]), &call["input"]);
    let (deed, what) = match tool {
        "" | "AskUserQuestion" => return None,
        "Bash" | "PowerShell" => (Deed::Run, "command"),
        "Read" => (Deed::Read, "file_path"),
        "Grep" | "Glob" => (Deed::Search, "pattern"),
        "Edit" | "Write" => (Deed::Edit, "file_path"),
        "NotebookEdit" => (Deed::Edit, "notebook_path"),
        "WebFetch" => (Deed::Web, "url"),
        "WebSearch" => (Deed::Web, "query"),
        _ => {
            let more = input["description"].as_str().or(input["skill"].as_str());
            let what = format!("{tool} {}", more.unwrap_or_default());
            return Some(work(Deed::Tool, &what));
        }
    };
    Some(work(deed, text(&input[what])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Claude {
        let mut claude = Claude::new(None);
        let hello = json!({"type": "control_response", "response": {"subtype": "success"}});
        claude.line(&hello, &mut Vec::new());
        claude
    }

    fn read(claude: &mut Claude, line: Value) -> Vec<Out> {
        let mut out = Vec::new();
        claude.line(&line, &mut out);
        out
    }

    fn say(claude: &mut Claude, text: &str) -> String {
        let mut out = Vec::new();
        claude.say(text, &mut out);
        match &out[..] {
            [Out::Send(line)] => line["uuid"].as_str().unwrap().into(),
            other => panic!("{other:?}"),
        }
    }

    fn ask(tool: &str, input: Value) -> Out {
        let request = json!({"subtype": "can_use_tool", "tool_name": tool, "input": input});
        let line = json!({"type": "control_request", "request_id": "r", "request": request});
        read(&mut ready(), line).pop().unwrap()
    }

    fn shown(tool: &str, input: Value) -> String {
        match ask(tool, input) {
            Out::Ask(ask) => ask.detail,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn nothing_is_said_before_it_is_ready() {
        let mut claude = Claude::new(None);
        let mut out = Vec::new();
        claude.say("안녕", &mut out);
        assert_eq!(out, []);
        let hello = json!({"type": "control_response", "response": {"subtype": "success"}});
        let out = read(&mut claude, hello);
        assert!(matches!(&out[..], [Out::Send(line)] if line["message"]["content"] == "안녕"));
    }

    #[test]
    fn a_turn_ends_when_everything_said_is_answered_and_it_is_idle() {
        let mut claude = ready();
        let (first, second) = (say(&mut claude, "하나"), say(&mut claude, "둘"));
        let state =
            |state| json!({"type": "system", "subtype": "session_state_changed", "state": state});
        let result =
            |id| json!({"type": "result", "subtype": "success", "user_message_uuids": [id]});
        assert_eq!(read(&mut claude, state("running")), []);
        assert_eq!(read(&mut claude, result(first)), []);
        assert_eq!(read(&mut claude, result(second)), []);
        assert_eq!(read(&mut claude, state("idle")), [Out::Ended(Ok(()))]);
    }

    #[test]
    fn a_message_stopped_by_a_hook_does_not_keep_the_job_working() {
        let mut claude = ready();
        let id = say(&mut claude, "하나");
        let done = json!({"type": "system", "subtype": "command_lifecycle", "command_uuid": id, "state": "cancelled"});
        assert_eq!(read(&mut claude, done), []);
        let idle = json!({"type": "system", "subtype": "session_state_changed", "state": "idle"});
        assert_eq!(read(&mut claude, idle), [Out::Ended(Ok(()))]);
    }

    #[test]
    fn being_signed_out_is_said_once_and_plainly() {
        let mut claude = ready();
        say(&mut claude, "하나");
        let said = json!({"type": "assistant", "error": "authentication_failed",
            "message": {"content": [{"type": "text", "text": "Please run /login"}]}});
        assert_eq!(read(&mut claude, said), []);
        let result = json!({"type": "result", "subtype": "success", "is_error": true, "result": "Please run /login"});
        assert_eq!(read(&mut claude, result), [Out::Ended(Err(signed_out(ME)))]);
    }

    #[test]
    fn a_request_shows_everything_that_would_run() {
        let command = "git push\nrm -rf /tmp/x";
        let input = json!({"command": command, "description": "Push", "run_in_background": false,
            "dangerouslyDisableSandbox": true});
        assert_eq!(
            shown("Bash", input),
            format!("{command}\ndangerouslyDisableSandbox: true")
        );
        let hidden = shown("Bash", json!({"command": "ls \u{202e}\r\u{1b}[2K"}));
        assert_eq!(hidden, "ls \\u{202e}\\u{d}\\u{1b}[2K");
        assert_eq!(
            shown(
                "Edit",
                json!({"file_path": "/a", "old_string": "x", "new_string": "y", "replace_all": true})
            ),
            "/a\n-x\n+y\nreplace_all: true"
        );
        let other = shown("mcp__mail__send", json!({"to": "a@b.c", "really": false}));
        assert!(other.contains("mcp__mail__send") && other.contains("a@b.c"));
        assert!(other.contains("really"));
    }

    #[test]
    fn overwriting_a_file_shows_what_is_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "old\n").unwrap();
        let input = json!({"file_path": path, "content": "new\n"});
        assert_eq!(
            shown("Write", input),
            format!("{}\n-old\n+new", path.display())
        );
    }

    #[test]
    fn a_question_is_shown_and_never_answered_for_the_user() {
        let questions =
            json!({"questions": [{"question": "어느 쪽?", "options": [{"label": "왼쪽"}]}]});
        let request =
            json!({"subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": questions});
        let line = json!({"type": "control_request", "request_id": "r", "request": request});
        let out = read(&mut ready(), line);
        assert_eq!(out[0], Out::Said("어느 쪽?\n- 왼쪽".into()));
        assert!(
            matches!(&out[1], Out::Send(line) if line["response"]["response"]["behavior"] == "deny")
        );
    }

    #[test]
    fn an_edit_that_failed_is_not_a_change() {
        let mut claude = ready();
        let edit = |id: &str| {
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id,
            "name": "Edit", "input": {"file_path": "/a", "old_string": "x", "new_string": "y"}}]}})
        };
        let result = |id: &str, error: bool| {
            json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "is_error": error}]}})
        };
        read(&mut claude, edit("1"));
        assert_eq!(
            read(&mut claude, result("1", true)),
            [Out::Over("1".into(), false)]
        );
        read(&mut claude, edit("2"));
        let change = FileChange {
            path: "/a".into(),
            lines: vec!["-x".into(), "+y".into()],
        };
        assert_eq!(
            read(&mut claude, result("2", false)),
            [Out::Changed(change), Out::Over("2".into(), true)]
        );
    }

    #[test]
    fn every_step_is_told_as_it_begins_and_when_it_is_over() {
        let mut claude = ready();
        // A helper's steps count too: they are what the agent is busy with.
        let mut call = |id: &str, tool: &str, input: Value| {
            let block = json!({"type": "tool_use", "id": id, "name": tool, "input": input});
            let line = json!({"type": "assistant", "parent_tool_use_id": "helper",
                "message": {"content": [block]}});
            read(&mut claude, line)
        };
        for (tool, input, deed, what) in [
            (
                "Bash",
                json!({"command": "cd a &&\n  cargo test"}),
                Deed::Run,
                "cd a && cargo test",
            ),
            (
                "Read",
                json!({"file_path": "/w/a.rs"}),
                Deed::Read,
                "/w/a.rs",
            ),
            (
                "Grep",
                json!({"pattern": "fn main"}),
                Deed::Search,
                "fn main",
            ),
            (
                "WebFetch",
                json!({"url": "https://a.b"}),
                Deed::Web,
                "https://a.b",
            ),
            (
                "Agent",
                json!({"description": "Look around"}),
                Deed::Tool,
                "Agent Look around",
            ),
            ("mcp__mail__send", json!({}), Deed::Tool, "mcp__mail__send"),
        ] {
            let began = Out::Began("1".into(), work(deed, what));
            assert_eq!(call("1", tool, input), [began]);
        }
        assert_eq!(call("2", "AskUserQuestion", json!({})), []);
        let result = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "1", "is_error": true}]}});
        assert_eq!(read(&mut claude, result), [Out::Over("1".into(), false)]);
    }
}
