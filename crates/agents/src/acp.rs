//! Antigravity: `agy acp`, the Agent Client Protocol.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use agent_client_protocol_schema::ProtocolVersion;
use agent_client_protocol_schema::v1::*;
use rie_core::{Agent, Deed, FileChange, Work};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::protocol::*;
use crate::show;

const ME: Agent = Agent::Antigravity;

/// The safe modes, the wanted one first. `default` asks a person about everything.
const MODES: [&str; 2] = ["auto", "default"];

#[derive(Clone, Copy, PartialEq)]
enum Call {
    Initialize,
    Session,
    /// Setting the mode at this place in [`MODES`].
    Mode(usize),
    Prompt(u64),
}

pub struct Acp {
    rpc: Rpc<Call>,
    workdir: PathBuf,
    resumes: Option<String>,
    session: Option<String>,
    /// The option that holds the mode, for agents that offer one.
    mode_option: Option<String>,
    ready: bool,
    early: Vec<String>,
    prompts: u64,
    /// The prompts without an answer yet.
    owed: HashSet<u64>,
    /// The message being received, with its id if it has one.
    message: Option<(Option<String>, String)>,
    /// Tool calls as last reported. They stay as they came: parsing them would drop
    /// the parts this version of the protocol does not know, and a request must show all.
    tools: HashMap<String, Value>,
    /// The steps going on, as they were last told.
    steps: HashMap<String, Work>,
}

impl Acp {
    pub fn new(workdir: PathBuf, session: Option<String>) -> Self {
        Self {
            rpc: Rpc::new(true),
            workdir,
            resumes: session,
            session: None,
            mode_option: None,
            ready: false,
            early: Vec::new(),
            prompts: 0,
            owed: HashSet::new(),
            message: None,
            tools: HashMap::new(),
            steps: HashMap::new(),
        }
    }

    fn call(&mut self, what: Call, method: &str, params: impl Serialize, out: &mut Vec<Out>) {
        let params = serde_json::to_value(params).unwrap_or_default();
        out.push(self.rpc.call(what, method, params));
    }

    fn reply(&mut self, call: Call, reply: Result<&Value, &Value>, out: &mut Vec<Out>) {
        match (call, reply) {
            (Call::Prompt(id), reply) => self.answered(id, reply, out),
            (_, Err(error)) if error["code"] == -32000 => out.push(Out::Broken(signed_out(ME))),
            (Call::Initialize, Ok(reply)) => {
                let Some(hello) = parse::<InitializeResponse>(reply) else {
                    out.push(Out::Broken(went_wrong(ME)));
                    return;
                };
                let can = hello.agent_capabilities;
                let cwd = self.workdir.clone();
                match self.resumes.clone() {
                    None => {
                        let params = NewSessionRequest::new(cwd);
                        self.call(Call::Session, "session/new", params, out);
                    }
                    Some(id) if can.session_capabilities.resume.is_some() => {
                        let params = ResumeSessionRequest::new(id, cwd);
                        self.call(Call::Session, "session/resume", params, out);
                    }
                    Some(id) if can.load_session => {
                        let params = LoadSessionRequest::new(id, cwd);
                        self.call(Call::Session, "session/load", params, out);
                    }
                    Some(_) => out.push(Out::Broken(lost_session())),
                }
            }
            (Call::Session, Ok(reply)) => {
                let id = reply["sessionId"].as_str().map(str::to_owned);
                let Some(id) = id.or_else(|| self.resumes.clone()) else {
                    out.push(Out::Broken(went_wrong(ME)));
                    return;
                };
                self.session = Some(id.clone());
                out.push(Out::Session(id));
                self.mode_option = mode_option(&reply["configOptions"]);
                self.set_mode(0, out);
            }
            (Call::Session, Err(_)) if self.resumes.is_some() => {
                out.push(Out::Broken(lost_session()));
            }
            (Call::Mode(_), Ok(_)) => {
                self.ready = true;
                for text in std::mem::take(&mut self.early) {
                    self.prompt(&text, out);
                }
            }
            (Call::Mode(at), Err(_)) if at + 1 < MODES.len() => self.set_mode(at + 1, out),
            (Call::Mode(_), Err(_)) => {
                out.push(Out::Broken(unguarded(ME)));
            }
            (Call::Initialize | Call::Session, Err(error)) => {
                say_error(error, out);
                out.push(Out::Broken(went_wrong(ME)));
            }
        }
    }

    fn set_mode(&mut self, at: usize, out: &mut Vec<Out>) {
        let (session, mode) = (self.session.clone().unwrap_or_default(), MODES[at]);
        match self.mode_option.clone() {
            Some(option) => {
                let params = json!({"sessionId": session, "configId": option, "value": mode});
                self.call(Call::Mode(at), "session/set_config_option", params, out);
            }
            None => {
                let params = SetSessionModeRequest::new(session, mode);
                self.call(Call::Mode(at), "session/set_mode", params, out);
            }
        }
    }

    /// A prompt sent while another is being worked on steers that work.
    fn prompt(&mut self, text: &str, out: &mut Vec<Out>) {
        self.prompts += 1;
        self.owed.insert(self.prompts);
        let session = self.session.clone().unwrap_or_default();
        let params = PromptRequest::new(session, vec![text.into()]);
        self.call(Call::Prompt(self.prompts), "session/prompt", params, out);
    }

    fn answered(&mut self, id: u64, reply: Result<&Value, &Value>, out: &mut Vec<Out>) {
        self.owed.remove(&id);
        self.flush(out);
        if !self.owed.is_empty() {
            return;
        }
        self.tools.clear();
        self.steps.clear();
        let how = match reply {
            Ok(reply) => match parse::<PromptResponse>(reply).map(|r| r.stop_reason) {
                Some(StopReason::EndTurn) => Ok(()),
                Some(StopReason::MaxTokens | StopReason::MaxTurnRequests) => {
                    Err("Antigravity가 한 번에 할 수 있는 양을 넘어 멈췄어요.".into())
                }
                Some(StopReason::Refusal) => Err("Antigravity가 이 일을 거절했어요.".into()),
                Some(StopReason::Cancelled) => Err("Antigravity가 하던 일을 멈췄어요.".into()),
                _ => Err(went_wrong(ME)),
            },
            Err(error) if error["code"] == -32000 => Err(signed_out(ME)),
            Err(error) => {
                say_error(error, out);
                Err(went_wrong(ME))
            }
        };
        out.push(Out::Ended(how));
    }

    fn update(&mut self, params: &Value, out: &mut Vec<Out>) {
        // Loading a session tells its whole past again.
        if !self.ready || params["sessionId"].as_str() != self.session.as_deref() {
            return;
        }
        let update = &params["update"];
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                let Some(chunk) = parse::<ContentChunk>(update) else {
                    return;
                };
                let id = chunk.message_id.map(|id| id.to_string());
                if self.message.as_ref().is_some_and(|(now, _)| *now != id) {
                    self.flush(out);
                }
                if let ContentBlock::Text(text) = chunk.content {
                    let (_, message) = self.message.get_or_insert((id, String::new()));
                    message.push_str(&text.text);
                }
            }
            Some("agent_thought_chunk") => self.flush(out),
            Some("tool_call") => {
                self.flush(out);
                self.tool(update, out);
            }
            Some("tool_call_update") => self.tool(update, out),
            _ => {}
        }
    }

    fn flush(&mut self, out: &mut Vec<Out>) {
        if let Some((_, text)) = self.message.take()
            && !text.trim().is_empty()
        {
            out.push(Out::Said(text));
        }
    }

    fn tool(&mut self, update: &Value, out: &mut Vec<Out>) {
        let Some(id) = update["toolCallId"].as_str() else {
            return;
        };
        // Something more about a call that is over does not begin it again.
        let goes_on = self.tools.contains_key(id) || update["sessionUpdate"] == "tool_call";
        let call = self.merge(id, update);
        if let Some(work) = step(&call).filter(|work| goes_on && self.steps.get(id) != Some(work)) {
            self.steps.insert(id.into(), work.clone());
            out.push(Out::Began(id.into(), work));
        }
        let status = update["status"].as_str();
        if status == Some("completed") {
            for diff in call["content"].as_array().into_iter().flatten() {
                if diff["type"] == "diff" {
                    out.push(Out::Changed(FileChange {
                        path: text(&diff["path"]).into(),
                        lines: show::diff(text(&diff["oldText"]), text(&diff["newText"])),
                    }));
                }
            }
        }
        if let Some("completed" | "failed") = status {
            self.tools.remove(id);
            if self.steps.remove(id).is_some() {
                out.push(Out::Over(id.into(), status == Some("completed")));
            }
        }
    }

    /// An update holds only what changed.
    fn merge(&mut self, id: &str, update: &Value) -> Value {
        let call = self.tools.entry(id.into()).or_insert_with(|| json!({}));
        for (name, value) in update.as_object().into_iter().flatten() {
            if !value.is_null() {
                call[name] = value.clone();
            }
        }
        call.clone()
    }

    fn permission(&mut self, id: &Value, params: &Value, out: &mut Vec<Out>) {
        self.flush(out);
        let update = &params["toolCall"];
        let call = match update["toolCallId"].as_str() {
            Some(tool) => self.merge(tool, update),
            None => update.clone(),
        };
        let option = |kind: &str| {
            let options = params["options"].as_array()?;
            let option = options.iter().find(|option| option["kind"] == kind)?;
            let chosen = json!({"outcome": "selected", "optionId": option["optionId"].as_str()?});
            Some(self.rpc.result(id, json!({"outcome": chosen})))
        };
        let nobody = json!({"outcome": {"outcome": "cancelled"}});
        let unanswered = self.rpc.result(id, nobody);
        let no = option("reject_once").unwrap_or_else(|| unanswered.clone());
        match (detail(&call), option("allow_once")) {
            (Some(detail), Some(yes)) => out.push(Out::Ask(Box::new(Ask {
                key: id.to_string(),
                reason: None,
                detail: show::visible(&detail),
                yes,
                no,
                unanswered: Some(unanswered),
            }))),
            (None, _) => {
                out.push(Out::Said(refused_unseen()));
                out.push(Out::Send(no));
            }
            (_, None) => {
                out.push(Out::Said(
                    "한 번만 허락할 수 없는 요청이라 거절했어요.".into(),
                ));
                out.push(Out::Send(no));
            }
        }
    }
}

impl Protocol for Acp {
    fn args(&self) -> Vec<String> {
        vec!["acp".into()]
    }

    fn open(&mut self, out: &mut Vec<Out>) {
        let me = Implementation::new("rie-bot", env!("CARGO_PKG_VERSION"));
        let params = InitializeRequest::new(ProtocolVersion::V1).client_info(me);
        self.call(Call::Initialize, "initialize", params, out);
    }

    fn ready(&self) -> bool {
        self.ready
    }

    fn say(&mut self, text: &str, out: &mut Vec<Out>) {
        if self.ready {
            self.prompt(text, out);
        } else {
            self.early.push(text.into());
        }
    }

    fn interrupt(&mut self, out: &mut Vec<Out>) {
        if let Some(session) = self.session.clone() {
            let params = serde_json::to_value(CancelNotification::new(session));
            out.push(self.rpc.note("session/cancel", params.ok()));
        }
    }

    fn line(&mut self, line: &Value, out: &mut Vec<Out>) {
        match self.rpc.read(line) {
            Incoming::Request {
                id,
                method: "session/request_permission",
                params,
            } => self.permission(id, params, out),
            Incoming::Request { id, .. } => out.push(self.rpc.refuse(id)),
            Incoming::Note {
                method: "session/update",
                params,
            } => self.update(params, out),
            Incoming::Note {
                method: "$/cancel_request",
                params,
            } => out.push(Out::AskGone(params["requestId"].to_string())),
            Incoming::Note { .. } | Incoming::Unknown => {}
            Incoming::Reply(call, reply) => self.reply(call, reply, out),
        }
    }
}

fn parse<T: DeserializeOwned>(value: &Value) -> Option<T> {
    T::deserialize(value).ok()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The select that holds the session mode.
fn mode_option(options: &Value) -> Option<String> {
    let options = options.as_array()?;
    let is_mode = |option: &&Value| option["category"] == "mode" || option["id"] == "mode";
    Some(options.iter().find(is_mode)?["id"].as_str()?.to_owned())
}

fn say_error(error: &Value, out: &mut Vec<Out>) {
    let message = error["data"]["message"]
        .as_str()
        .or(error["message"].as_str());
    if let Some(message) = message.filter(|m| !m.trim().is_empty()) {
        out.push(Out::Said(message.into()));
    }
}

/// Everything the agent told about a tool call. `None` when that is nothing.
fn detail(call: &Value) -> Option<String> {
    let mut shown: Vec<String> = Vec::new();
    let mut add = |part: String| {
        if !part.trim().is_empty() && !shown.contains(&part) {
            shown.push(part);
        }
    };
    let input = &call["rawInput"];
    add(text(&call["title"]).into());
    match input {
        Value::Null => {}
        Value::String(input) => add(input.clone()),
        input => add(show::json(input)),
    }
    for part in call["content"].as_array().into_iter().flatten() {
        add(match part["type"].as_str() {
            Some("diff") => {
                let lines = show::diff(text(&part["oldText"]), text(&part["newText"]));
                show::change(text(&part["path"]), &lines)
            }
            Some("content") if part["content"]["type"] == "text" => {
                text(&part["content"]["text"]).into()
            }
            _ => show::json(part),
        });
    }
    for place in call["locations"].as_array().into_iter().flatten() {
        add(text(&place["path"]).into());
    }
    (!shown.is_empty()).then(|| shown.join("\n"))
}

fn step(call: &Value) -> Option<Work> {
    let title = text(&call["title"]);
    let place = call["locations"][0]["path"].as_str().unwrap_or(title);
    Some(match call["kind"].as_str() {
        Some("think") => return None,
        Some("read") => work(Deed::Read, place),
        Some("edit") => work(Deed::Edit, place),
        Some("search") => work(Deed::Search, title),
        Some("execute") => {
            let input = &call["rawInput"];
            let command = input["command"].as_str().or(input["CommandLine"].as_str());
            work(Deed::Run, command.unwrap_or(title))
        }
        Some("fetch") => work(Deed::Web, title),
        _ => work(Deed::Tool, title),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(acp: &mut Acp, line: Value) -> Vec<Out> {
        let mut out = Vec::new();
        acp.line(&line, &mut out);
        out
    }

    fn started(session: Value) -> (Acp, Vec<Out>) {
        let mut acp = Acp::new("/w".into(), None);
        acp.open(&mut Vec::new());
        read(&mut acp, json!({"id": 1, "result": {"protocolVersion": 1}}));
        let out = read(&mut acp, json!({"id": 2, "result": session}));
        (acp, out)
    }

    fn ready() -> Acp {
        let (mut acp, _) = started(json!({"sessionId": "s"}));
        read(&mut acp, json!({"id": 3, "result": {}}));
        acp.say("일", &mut Vec::new());
        acp
    }

    fn update(acp: &mut Acp, update: Value) -> Vec<Out> {
        let params = json!({"sessionId": "s", "update": update});
        read(acp, json!({"method": "session/update", "params": params}))
    }

    fn chunk(id: &str, text: &str) -> Value {
        let content = json!({"type": "text", "text": text});
        json!({"sessionUpdate": "agent_message_chunk", "messageId": id, "content": content})
    }

    fn permission(call: Value, kinds: &[&str]) -> Vec<Out> {
        let options: Vec<Value> = kinds
            .iter()
            .map(|kind| json!({"optionId": format!("id-{kind}"), "name": kind, "kind": kind}))
            .collect();
        let mut acp = ready();
        let known = json!({"sessionUpdate": "tool_call", "toolCallId": "c", "title": "Run",
            "rawInput": {"CommandLine": "rm -rf x"}});
        update(&mut acp, known);
        let params = json!({"sessionId": "s", "toolCall": call, "options": options});
        let line = json!({"id": 9, "method": "session/request_permission", "params": params});
        read(&mut acp, line)
    }

    #[test]
    fn nothing_starts_before_the_safety_mode_is_on() {
        let (mut acp, out) = started(json!({"sessionId": "s"}));
        assert!(matches!(&out[..], [Out::Session(_), Out::Send(line)]
            if line["method"] == "session/set_mode" && line["params"]["modeId"] == "auto"));
        let mut out = Vec::new();
        acp.say("일", &mut out);
        assert_eq!(out, []);
        // Not every account has the automatic mode; the one that always asks is next.
        let out = read(&mut acp, json!({"id": 3, "error": {"code": -32602}}));
        assert!(matches!(&out[..], [Out::Send(line)] if line["params"]["modeId"] == "default"));
        let out = read(&mut acp, json!({"id": 4, "error": {"code": -32602}}));
        assert!(matches!(&out[..], [Out::Broken(_)]));
    }

    #[test]
    fn the_mode_is_set_as_an_option_where_there_is_one() {
        let options = json!([{"id": "mode", "name": "Mode", "type": "select", "currentValue": "default", "options": []}]);
        let (_, out) = started(json!({"sessionId": "s", "configOptions": options}));
        assert!(matches!(&out[..], [Out::Session(_), Out::Send(line)]
            if line["method"] == "session/set_config_option" && line["params"]["value"] == "auto"));
    }

    #[test]
    fn pieces_of_a_message_arrive_as_one() {
        let mut acp = ready();
        assert_eq!(update(&mut acp, chunk("1", "안")), []);
        assert_eq!(update(&mut acp, chunk("1", "녕")), []);
        assert_eq!(
            update(&mut acp, chunk("2", "끝")),
            [Out::Said("안녕".into())]
        );
        let end = json!({"id": 4, "result": {"stopReason": "end_turn"}});
        assert_eq!(
            read(&mut acp, end),
            [Out::Said("끝".into()), Out::Ended(Ok(()))]
        );
    }

    #[test]
    fn every_step_is_told_as_it_begins_and_when_it_is_over() {
        let mut acp = ready();
        let call = |more: Value| {
            let mut call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c"});
            for (name, value) in more.as_object().unwrap() {
                call[name] = value.clone();
            }
            call
        };
        let began = |what| Out::Began("c".into(), work(Deed::Run, what));
        let first = json!({"sessionUpdate": "tool_call", "title": "Run tests", "kind": "execute"});
        assert_eq!(update(&mut acp, call(first)), [began("Run tests")]);
        let more = json!({"rawInput": {"CommandLine": "cargo test"}});
        assert_eq!(update(&mut acp, call(more)), [began("cargo test")]);
        let same = json!({"status": "in_progress"});
        assert_eq!(update(&mut acp, call(same)), []);
        let failed = json!({"status": "failed"});
        assert_eq!(
            update(&mut acp, call(failed)),
            [Out::Over("c".into(), false)]
        );
        assert_eq!(update(&mut acp, call(json!({"title": "late"}))), []);
    }

    #[test]
    fn a_request_is_answered_once_and_never_for_good() {
        let kinds = ["allow_always", "allow_once", "reject_always", "reject_once"];
        let out = permission(json!({"toolCallId": "c"}), &kinds);
        let [Out::Ask(ask)] = &out[..] else {
            panic!("{out:?}")
        };
        assert!(
            ask.detail.contains("rm -rf x"),
            "known from before: {}",
            ask.detail
        );
        assert_eq!(ask.yes["result"]["outcome"]["optionId"], "id-allow_once");
        assert_eq!(ask.no["result"]["outcome"]["optionId"], "id-reject_once");
        let out = permission(json!({"toolCallId": "c"}), &["allow_always"]);
        assert!(matches!(&out[..], [Out::Said(_), Out::Send(no)]
            if no["result"]["outcome"]["outcome"] == "cancelled"));
    }

    #[test]
    fn a_request_hides_nothing_it_does_not_understand() {
        let strange = json!({"type": "new_kind", "does": "wipe the disk"});
        let call = json!({"toolCallId": "c", "content": [strange]});
        let out = permission(call, &["allow_once"]);
        assert!(matches!(&out[..], [Out::Ask(ask)] if ask.detail.contains("wipe the disk")));
        let out = permission(json!({"toolCallId": "nothing known"}), &["allow_once"]);
        assert!(matches!(&out[..], [Out::Said(_), Out::Send(_)]));
    }
}
