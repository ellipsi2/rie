//! Codex: `codex app-server`, JSON-RPC lines both ways.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

use rie_core::{Agent, Deed, FileChange, Halt, Work};
use serde_json::{Value, json};

use crate::protocol::*;
use crate::show;

const ME: Agent = Agent::Codex;

enum Call {
    Initialize,
    Account,
    Thread,
    Turn,
    Steer(String),
    Interrupt,
}

enum Turn {
    Idle,
    /// Asked for, with no id yet.
    Starting,
    Active(String),
}

pub struct Codex {
    rpc: Rpc<Call>,
    workdir: PathBuf,
    resumes: Option<String>,
    thread: Option<String>,
    turn: Turn,
    /// Whether the thread was reported. Codex keeps one only once a turn has begun.
    reported: bool,
    /// Said while it could not be passed on yet.
    waiting: VecDeque<String>,
    /// Messages added to the running turn and not confirmed.
    steering: usize,
    /// How the last turn ended, while something said may still start another.
    ended: Option<Result<(), Halt>>,
    /// Commands and file changes by item id; requests refer to them.
    items: HashMap<String, Value>,
}

impl Codex {
    pub fn new(workdir: PathBuf, session: Option<String>) -> Self {
        Self {
            rpc: Rpc::new(false),
            workdir,
            resumes: session,
            thread: None,
            turn: Turn::Idle,
            reported: false,
            waiting: VecDeque::new(),
            steering: 0,
            ended: None,
            items: HashMap::new(),
        }
    }

    /// Passes on what is waiting, or ends the turn when nothing is.
    fn go_on(&mut self, out: &mut Vec<Out>) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        match &self.turn {
            Turn::Starting => {}
            Turn::Active(turn) => {
                for text in std::mem::take(&mut self.waiting) {
                    let params =
                        json!({"threadId": thread, "expectedTurnId": turn, "input": input(&text)});
                    self.steering += 1;
                    out.push(self.rpc.call(Call::Steer(text), "turn/steer", params));
                }
            }
            Turn::Idle if self.steering > 0 => {}
            Turn::Idle if self.waiting.is_empty() => {
                if let Some(how) = self.ended.take() {
                    out.push(Out::Ended(how));
                }
            }
            Turn::Idle => {
                self.ended = None;
                self.items.clear();
                self.turn = Turn::Starting;
                let text = Vec::from(std::mem::take(&mut self.waiting)).join("\n\n");
                let params = json!({"threadId": thread, "input": input(&text)});
                out.push(self.rpc.call(Call::Turn, "turn/start", params));
            }
        }
    }

    fn begun(&mut self, turn: &str, out: &mut Vec<Out>) {
        self.turn = Turn::Active(turn.into());
        if let Some(thread) = self.thread.clone().filter(|_| !self.reported) {
            self.reported = true;
            out.push(Out::Session(thread));
        }
        self.go_on(out);
    }

    fn reply(&mut self, call: Call, reply: Result<&Value, &Value>, out: &mut Vec<Out>) {
        match (call, reply) {
            (Call::Initialize, Ok(_)) => {
                out.push(self.rpc.note("initialized", None));
                out.push(self.rpc.call(Call::Account, "account/read", json!({})));
            }
            (Call::Account, Ok(account)) => {
                if account["account"].is_null() && account["requiresOpenaiAuth"] == true {
                    out.push(Out::Broken(signed_out(ME)));
                    return;
                }
                let mut params = json!({
                    "cwd": self.workdir,
                    "approvalPolicy": "on-request",
                    "approvalsReviewer": "auto_review",
                    "sandbox": "workspace-write",
                });
                let method = match &self.resumes {
                    Some(thread) => {
                        params["threadId"] = thread.as_str().into();
                        params["excludeTurns"] = true.into();
                        "thread/resume"
                    }
                    None => "thread/start",
                };
                out.push(self.rpc.call(Call::Thread, method, params));
            }
            (Call::Thread, Ok(reply)) => match reply["thread"]["id"].as_str() {
                Some(_) if !is_guarded(reply) => {
                    out.push(Out::Broken(unguarded(ME)));
                }
                Some(id) => {
                    self.thread = Some(id.into());
                    self.go_on(out);
                }
                None => out.push(Out::Broken(went_wrong(ME))),
            },
            (Call::Thread, Err(_)) if self.resumes.is_some() => {
                out.push(Out::Broken(lost_session()));
            }
            (Call::Initialize | Call::Account | Call::Thread, Err(error)) => {
                say_error(error, out);
                out.push(Out::Broken(went_wrong(ME)));
            }
            (Call::Turn, Ok(reply)) => {
                if let (Turn::Starting, Some(id)) = (&self.turn, reply["turn"]["id"].as_str()) {
                    self.begun(id, out);
                }
            }
            (Call::Turn, Err(error)) => {
                say_error(error, out);
                self.turn = Turn::Idle;
                self.waiting.clear();
                self.ended = Some(Err(went_wrong(ME)));
                self.go_on(out);
            }
            (Call::Steer(_), Ok(_)) => {
                self.steering -= 1;
                self.go_on(out);
            }
            // The turn ended first or takes no additions: the text waits for the next turn.
            (Call::Steer(text), Err(_)) => {
                self.steering -= 1;
                self.waiting.push_back(text);
                if matches!(self.turn, Turn::Idle) {
                    self.go_on(out);
                }
            }
            (Call::Interrupt, _) => {}
        }
    }

    fn note(&mut self, method: &str, params: &Value, out: &mut Vec<Out>) {
        let ours = params["threadId"].as_str() == self.thread.as_deref();
        match method {
            "turn/started" if ours => {
                if let Some(id) = params["turn"]["id"].as_str() {
                    self.begun(id, out);
                }
            }
            "turn/completed" if ours => {
                self.turn = Turn::Idle;
                self.ended = Some(how_it_ended(&params["turn"], out));
                self.go_on(out);
            }
            "item/started" => {
                self.remember(&params["item"]);
                began(&params["item"], out);
            }
            "item/fileChange/patchUpdated" => {
                if let Some(id) = params["itemId"].as_str() {
                    self.items
                        .insert(id.into(), json!({"changes": params["changes"]}));
                }
            }
            "item/completed" => {
                let item = &params["item"];
                // Only now is it known what was searched for.
                if item["type"] == "webSearch" {
                    began(item, out);
                }
                self.completed(item, ours, out);
                if let (Some(id), Some(_)) = (item["id"].as_str(), step(item)) {
                    let worked = !matches!(item["status"].as_str(), Some("failed" | "declined"));
                    out.push(Out::Over(id.into(), worked));
                }
            }
            "serverRequest/resolved" => out.push(Out::AskGone(params["requestId"].to_string())),
            _ => {}
        }
    }

    fn remember(&mut self, item: &Value) {
        if let (Some(id), Some("commandExecution" | "fileChange")) =
            (item["id"].as_str(), item["type"].as_str())
        {
            self.items.insert(id.into(), item.clone());
        }
    }

    fn completed(&mut self, item: &Value, ours: bool, out: &mut Vec<Out>) {
        match item["type"].as_str() {
            Some("agentMessage") if ours => {
                if let Some(text) = item["text"].as_str().filter(|t| !t.trim().is_empty()) {
                    out.push(Out::Said(text.into()));
                }
            }
            Some("fileChange") if item["status"] == "completed" => {
                for change in item["changes"].as_array().into_iter().flatten() {
                    out.push(Out::Changed(FileChange {
                        path: text(&change["path"]).into(),
                        lines: lines(change),
                    }));
                }
            }
            _ => {}
        }
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value, out: &mut Vec<Out>) {
        let (detail, yes, no) = match method {
            "item/commandExecution/requestApproval" => (
                self.command(params),
                json!({"decision": "accept"}),
                json!({"decision": "decline"}),
            ),
            "item/fileChange/requestApproval" => (
                self.file_change(params),
                json!({"decision": "accept"}),
                json!({"decision": "decline"}),
            ),
            "item/permissions/requestApproval" => (
                Some(format!(
                    "permissions\n{}",
                    show::json(&params["permissions"])
                )),
                json!({"permissions": params["permissions"], "scope": "turn"}),
                json!({"permissions": {}, "scope": "turn"}),
            ),
            "mcpServer/elicitation/request"
                if params["_meta"]["codex_approval_kind"] == "mcp_tool_call" =>
            {
                let (message, meta) = (text(&params["message"]), &params["_meta"]);
                let (server, tool) = (text(&params["serverName"]), text(&meta["tool_name"]));
                let input = show::json(&meta["tool_params"]);
                (
                    Some(format!("{message}\n{server} {tool}\n{input}")),
                    json!({"action": "accept", "content": {}}),
                    json!({"action": "decline"}),
                )
            }
            "mcpServer/elicitation/request" => {
                out.push(Out::Said(text(&params["message"]).into()));
                out.push(Out::Send(self.rpc.result(id, json!({"action": "decline"}))));
                return;
            }
            "item/tool/requestUserInput" => {
                out.push(Out::Said(question(params)));
                let answers: serde_json::Map<String, Value> = params["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|q| q["id"].as_str())
                    .map(|id| (id.into(), json!({"answers": [QUESTION_SHOWN]})))
                    .collect();
                out.push(Out::Send(self.rpc.result(id, json!({"answers": answers}))));
                return;
            }
            _ => {
                out.push(self.rpc.refuse(id));
                return;
            }
        };
        let (yes, no) = (self.rpc.result(id, yes), self.rpc.result(id, no));
        match detail {
            Some(detail) => out.push(Out::Ask(Box::new(Ask {
                key: id.to_string(),
                reason: show::reason(params["reason"].as_str()),
                detail: show::visible(&detail),
                yes,
                no,
                unanswered: None,
            }))),
            None => {
                out.push(Out::Said(refused_unseen()));
                out.push(Out::Send(no));
            }
        }
    }

    fn command(&self, params: &Value) -> Option<String> {
        let network = &params["networkApprovalContext"];
        let item = params["itemId"].as_str().and_then(|id| self.items.get(id));
        let command = params["command"]
            .as_str()
            .or_else(|| item.and_then(|item| item["command"].as_str()));
        let mut shown: Vec<String> = command.map(str::to_owned).into_iter().collect();
        if !network.is_null() {
            shown.push(format!(
                "{}://{}",
                text(&network["protocol"]),
                text(&network["host"])
            ));
        }
        if shown.is_empty() {
            return None;
        }
        if let Some(cwd) = params["cwd"].as_str()
            && self.workdir.as_os_str() != cwd
        {
            shown.push(format!("cwd: {cwd}"));
        }
        if !params["additionalPermissions"].is_null() {
            let more = show::json(&params["additionalPermissions"]);
            shown.push(format!("permissions: {more}"));
        }
        Some(shown.join("\n"))
    }

    /// The request itself only names the item that holds the change.
    fn file_change(&self, params: &Value) -> Option<String> {
        let item = self.items.get(params["itemId"].as_str()?)?;
        let mut shown: Vec<String> = item["changes"]
            .as_array()?
            .iter()
            .map(|change| {
                let path = text(&change["path"]);
                match change["kind"]["type"].as_str() {
                    Some("update") => {
                        format!("{path}\n{}", text(&change["diff"]).trim_end_matches('\n'))
                    }
                    Some("add") => show::change(path, &lines(change)),
                    Some("delete") => show::change(&format!("{path} (삭제)"), &lines(change)),
                    _ => show::json(change),
                }
            })
            .collect();
        if shown.is_empty() {
            return None;
        }
        if let Some(root) = params["grantRoot"].as_str() {
            shown.push(format!("grantRoot: {root}"));
        }
        Some(shown.join("\n\n"))
    }
}

impl Protocol for Codex {
    fn args(&self) -> Vec<String> {
        vec!["app-server".into()]
    }

    fn open(&mut self, out: &mut Vec<Out>) {
        let params = json!({
            "clientInfo": {"name": "rie-bot", "title": "rie", "version": env!("CARGO_PKG_VERSION")},
            // Without it Codex leaves extra permissions out of a command request, and the
            // user would allow more than is shown.
            "capabilities": {"experimentalApi": true},
        });
        out.push(self.rpc.call(Call::Initialize, "initialize", params));
    }

    fn ready(&self) -> bool {
        self.thread.is_some()
    }

    fn say(&mut self, text: &str, out: &mut Vec<Out>) {
        self.waiting.push_back(text.into());
        self.go_on(out);
    }

    fn interrupt(&mut self, out: &mut Vec<Out>) {
        self.waiting.clear();
        if let (Some(thread), Turn::Active(turn)) = (&self.thread, &self.turn) {
            let params = json!({"threadId": thread, "turnId": turn});
            out.push(self.rpc.call(Call::Interrupt, "turn/interrupt", params));
        }
    }

    fn line(&mut self, line: &Value, out: &mut Vec<Out>) {
        match self.rpc.read(line) {
            Incoming::Request { id, method, params } => self.request(id, method, params, out),
            Incoming::Note { method, params } => self.note(method, params, out),
            Incoming::Reply(call, reply) => self.reply(call, reply, out),
            Incoming::Unknown => {}
        }
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn input(text: &str) -> Value {
    json!([{"type": "text", "text": text, "text_elements": []}])
}

/// Settings of the organization can replace what was asked for.
fn is_guarded(thread: &Value) -> bool {
    let sandbox = thread["sandbox"]["type"].as_str();
    matches!(sandbox, Some("workspaceWrite" | "readOnly")) && thread["approvalPolicy"] != "never"
}

fn how_it_ended(turn: &Value, out: &mut Vec<Out>) -> Result<(), Halt> {
    match turn["status"].as_str() {
        Some("completed") => Ok(()),
        Some("interrupted") => Err("Codex가 하던 일을 멈췄어요.".into()),
        _ => {
            let error = &turn["error"];
            Err(match error["codexErrorInfo"].as_str() {
                Some("unauthorized") => signed_out(ME),
                Some("usageLimitExceeded" | "rateLimitExceeded") => used_up(ME),
                _ => {
                    say_error(error, out);
                    went_wrong(ME)
                }
            })
        }
    }
}

fn say_error(error: &Value, out: &mut Vec<Out>) {
    if let Some(message) = error["message"].as_str().filter(|m| !m.trim().is_empty()) {
        out.push(Out::Said(message.into()));
    }
}

fn lines(change: &Value) -> Vec<String> {
    let diff = text(&change["diff"]);
    match change["kind"]["type"].as_str() {
        Some("add") => show::marked('+', diff),
        Some("delete") => show::marked('-', diff),
        _ => show::patch(diff),
    }
}

fn question(params: &Value) -> String {
    let mut lines = Vec::new();
    for question in params["questions"].as_array().into_iter().flatten() {
        lines.push(text(&question["question"]).to_owned());
        for option in question["options"].as_array().into_iter().flatten() {
            lines.push(format!("- {}", text(&option["label"])));
        }
    }
    lines.join("\n")
}

fn began(item: &Value, out: &mut Vec<Out>) {
    if let (Some(id), Some(work)) = (item["id"].as_str(), step(item)) {
        out.push(Out::Began(id.into(), work));
    }
}

fn step(item: &Value) -> Option<Work> {
    Some(match item["type"].as_str()? {
        "commandExecution" => {
            // Codex reads and searches with commands, and tells what each one is for.
            let action = match item["commandActions"].as_array().map(Vec::as_slice) {
                Some([action]) => action,
                _ => &Value::Null,
            };
            let command = action["command"].as_str().unwrap_or(text(&item["command"]));
            match action["type"].as_str() {
                Some("read") => work(Deed::Read, text(&action["path"])),
                Some("search") => work(Deed::Search, action["query"].as_str().unwrap_or(command)),
                _ => work(Deed::Run, command),
            }
        }
        "fileChange" => work(Deed::Edit, text(&item["changes"][0]["path"])),
        "imageView" => work(Deed::Read, text(&item["path"])),
        "webSearch" => work(Deed::Web, text(&item["query"])),
        "mcpToolCall" => {
            let what = format!("{} {}", text(&item["server"]), text(&item["tool"]));
            work(Deed::Tool, &what)
        }
        "dynamicToolCall" | "collabAgentToolCall" => work(Deed::Tool, text(&item["tool"])),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(codex: &mut Codex, line: Value) -> Vec<Out> {
        let mut out = Vec::new();
        codex.line(&line, &mut out);
        out
    }

    fn thread(sandbox: &str, policy: &str) -> (Codex, Vec<Out>) {
        let mut codex = Codex::new("/w".into(), None);
        codex.open(&mut Vec::new());
        read(&mut codex, json!({"id": 1, "result": {}}));
        read(
            &mut codex,
            json!({"id": 2, "result": {"account": {}, "requiresOpenaiAuth": true}}),
        );
        let reply =
            json!({"thread": {"id": "t"}, "sandbox": {"type": sandbox}, "approvalPolicy": policy});
        let out = read(&mut codex, json!({"id": 3, "result": reply}));
        (codex, out)
    }

    fn working() -> Codex {
        let (mut codex, _) = thread("workspaceWrite", "on-request");
        codex.say("일", &mut Vec::new());
        read(
            &mut codex,
            json!({"id": 4, "result": {"turn": {"id": "u"}}}),
        );
        codex
    }

    fn completed(status: &str) -> Value {
        json!({"method": "turn/completed", "params": {"threadId": "t", "turn": {"id": "u", "status": status}}})
    }

    fn ask(codex: &mut Codex, method: &str, params: Value) -> Vec<Out> {
        read(codex, json!({"id": 0, "method": method, "params": params}))
    }

    #[test]
    fn it_works_only_in_the_sandbox_it_asked_for() {
        let (codex, _) = thread("workspaceWrite", "on-request");
        assert!(codex.ready());
        for (sandbox, policy) in [
            ("dangerFullAccess", "on-request"),
            ("workspaceWrite", "never"),
        ] {
            assert!(matches!(thread(sandbox, policy).1[..], [Out::Broken(_)]));
        }
    }

    #[test]
    fn being_signed_out_is_noticed_before_any_work() {
        let mut codex = Codex::new("/w".into(), None);
        codex.open(&mut Vec::new());
        read(&mut codex, json!({"id": 1, "result": {}}));
        let out = read(
            &mut codex,
            json!({"id": 2, "result": {"account": null, "requiresOpenaiAuth": true}}),
        );
        assert_eq!(out, [Out::Broken(signed_out(ME))]);
    }

    #[test]
    fn what_is_said_as_a_turn_ends_starts_another_turn() {
        let mut codex = working();
        let mut out = Vec::new();
        codex.say("더", &mut out);
        assert!(matches!(&out[..], [Out::Send(line)] if line["method"] == "turn/steer"));
        assert_eq!(read(&mut codex, completed("completed")), []);
        let out = read(
            &mut codex,
            json!({"id": 5, "error": {"message": "no active turn to steer"}}),
        );
        assert!(matches!(&out[..], [Out::Send(line)]
            if line["method"] == "turn/start" && line["params"]["input"][0]["text"] == "더"));
        let mut codex = working();
        assert_eq!(
            read(&mut codex, completed("completed")),
            [Out::Ended(Ok(()))]
        );
    }

    #[test]
    fn a_command_request_shows_what_else_it_would_allow() {
        let params = json!({"command": "git push", "cwd": "/other",
            "additionalPermissions": {"fileSystem": {"write": ["/Users"]}}});
        let out = ask(
            &mut working(),
            "item/commandExecution/requestApproval",
            params,
        );
        let [Out::Ask(ask)] = &out[..] else {
            panic!("{out:?}")
        };
        assert!(
            ask.detail
                .starts_with("git push\ncwd: /other\npermissions: ")
        );
        assert!(ask.detail.contains("/Users"));
        assert_eq!(ask.yes, json!({"id": 0, "result": {"decision": "accept"}}));
        assert_eq!(ask.no, json!({"id": 0, "result": {"decision": "decline"}}));
    }

    #[test]
    fn a_file_request_shows_the_change_or_is_refused() {
        let mut codex = working();
        let change = json!({"path": "/etc/hosts", "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-a\n+b\n"});
        let item = json!({"id": "i", "type": "fileChange", "changes": [change]});
        read(
            &mut codex,
            json!({"method": "item/started", "params": {"item": item}}),
        );
        let method = "item/fileChange/requestApproval";
        let out = ask(
            &mut codex,
            method,
            json!({"itemId": "i", "grantRoot": "/etc"}),
        );
        assert!(matches!(&out[..], [Out::Ask(ask)]
            if ask.detail == "/etc/hosts\n@@ -1 +1 @@\n-a\n+b\n\ngrantRoot: /etc"));
        let out = ask(&mut codex, method, json!({"itemId": "unknown"}));
        assert!(
            matches!(&out[..], [Out::Said(_), Out::Send(no)] if no["result"]["decision"] == "decline")
        );
    }

    #[test]
    fn every_step_is_told_as_it_begins_and_when_it_is_over() {
        let mut codex = working();
        let mut item = |method: &str, item: Value| {
            let params = json!({"threadId": "t", "item": item});
            read(&mut codex, json!({"method": method, "params": params}))
        };
        let command = |actions: Value| {
            json!({"type": "commandExecution", "id": "1", "command": "/bin/zsh -lc 'x'",
                "commandActions": actions})
        };
        for (what, expected) in [
            (
                command(json!([{"type": "unknown", "command": "cargo test"}])),
                work(Deed::Run, "cargo test"),
            ),
            (
                command(json!([{"type": "read", "command": "cat a", "name": "a", "path": "/w/a"}])),
                work(Deed::Read, "/w/a"),
            ),
            (
                command(json!([{"type": "search", "command": "rg x", "query": "x"}])),
                work(Deed::Search, "x"),
            ),
            (command(json!([])), work(Deed::Run, "/bin/zsh -lc 'x'")),
            (
                json!({"type": "mcpToolCall", "id": "1", "server": "mail", "tool": "send"}),
                work(Deed::Tool, "mail send"),
            ),
        ] {
            let began = Out::Began("1".into(), expected);
            assert_eq!(item("item/started", what.clone()), [began]);
            assert_eq!(item("item/completed", what), [Out::Over("1".into(), true)]);
        }
        let search = json!({"type": "webSearch", "id": "2", "query": "rust"});
        assert_eq!(
            item("item/completed", search),
            [
                Out::Began("2".into(), work(Deed::Web, "rust")),
                Out::Over("2".into(), true)
            ]
        );
    }

    #[test]
    fn extra_permissions_are_allowed_for_one_turn_only() {
        let params = json!({"permissions": {"network": {"enabled": true}}});
        let out = ask(&mut working(), "item/permissions/requestApproval", params);
        let [Out::Ask(ask)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(ask.yes["result"]["scope"], "turn");
        assert_eq!(ask.no["result"]["permissions"], json!({}));
    }

    #[test]
    fn requests_it_does_not_know_are_refused() {
        let out = ask(
            &mut working(),
            "execCommandApproval",
            json!({"command": ["rm"]}),
        );
        assert!(matches!(&out[..], [Out::Send(line)] if line["error"].is_object()));
    }
}
