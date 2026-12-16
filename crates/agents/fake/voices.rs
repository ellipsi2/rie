//! How each tool words the same things.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub enum Heard {
    Prompt(String),
    Answer(bool),
    Interrupt,
}

pub trait Voice {
    fn session(&self) -> String;
    fn hear(&mut self, line: &Value) -> Option<Heard>;
    fn begin(&mut self);
    fn say(&mut self, text: &str);
    fn wrote(&mut self, path: &Path, old: &str, new: &str);
    /// Tells that `command` starts, or that it is over.
    fn run(&mut self, command: &str, over: bool);
    fn ask(&mut self, command: &str);
    fn take_back(&mut self);
    /// Gives the next request the number of the last one.
    fn recount(&mut self);
    /// Only Claude Code has such an end.
    fn leave_unchecked(&mut self) {
        unimplemented!()
    }
    fn end(&mut self, finished: bool);
}

fn tell(line: Value) {
    println!("{line}");
}

pub struct Claude {
    session: String,
    signed_in: bool,
    asked: u64,
    prompts: Vec<Value>,
    unchecked: bool,
}

impl Claude {
    pub fn new(session: String, signed_in: bool) -> Self {
        Self {
            session,
            signed_in,
            asked: 0,
            prompts: Vec::new(),
            unchecked: false,
        }
    }

    fn state(&self, state: &str) {
        tell(json!({"type": "system", "subtype": "session_state_changed", "state": state}));
    }
}

impl Voice for Claude {
    fn session(&self) -> String {
        self.session.clone()
    }

    fn hear(&mut self, line: &Value) -> Option<Heard> {
        match line["type"].as_str()? {
            "user" => {
                self.prompts.push(line["uuid"].clone());
                Some(Heard::Prompt(line["message"]["content"].as_str()?.into()))
            }
            "control_response" => {
                assert_eq!(line["response"]["request_id"], self.asked.to_string());
                let answer = &line["response"]["response"];
                Some(Heard::Answer(answer["behavior"] == "allow"))
            }
            "control_request" => {
                let reply =
                    json!({"subtype": "success", "request_id": line["request_id"], "response": {}});
                tell(json!({"type": "control_response", "response": reply}));
                (line["request"]["subtype"] == "interrupt").then_some(Heard::Interrupt)
            }
            _ => None,
        }
    }

    fn begin(&mut self) {
        self.state("running");
        tell(json!({"type": "system", "subtype": "init", "session_id": self.session}));
    }

    fn say(&mut self, text: &str) {
        let content = json!([{"type": "text", "text": text}]);
        tell(
            json!({"type": "assistant", "message": {"content": content}, "parent_tool_use_id": null}),
        );
    }

    fn wrote(&mut self, path: &Path, old: &str, new: &str) {
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        let call = json!([{"type": "tool_use", "id": "w", "name": "Edit", "input": input}]);
        tell(
            json!({"type": "assistant", "message": {"content": call}, "parent_tool_use_id": null}),
        );
        let done = json!([{"type": "tool_result", "tool_use_id": "w", "content": "ok"}]);
        tell(json!({"type": "user", "message": {"content": done}, "parent_tool_use_id": null}));
    }

    fn run(&mut self, command: &str, over: bool) {
        let (who, block) = if over {
            let result = json!({"type": "tool_result", "tool_use_id": "r", "content": "ok"});
            ("user", result)
        } else {
            let input = json!({"command": command});
            let call = json!({"type": "tool_use", "id": "r", "name": "Bash", "input": input});
            ("assistant", call)
        };
        tell(json!({"type": who, "message": {"content": [block]}, "parent_tool_use_id": null}));
    }

    fn ask(&mut self, command: &str) {
        self.asked += 1;
        let input = json!({"command": command, "description": "why"});
        let request = json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": input});
        tell(
            json!({"type": "control_request", "request_id": self.asked.to_string(), "request": request}),
        );
    }

    fn recount(&mut self) {
        self.asked -= 1;
    }

    fn take_back(&mut self) {
        tell(json!({"type": "control_cancel_request", "request_id": self.asked.to_string()}));
    }

    fn leave_unchecked(&mut self) {
        self.unchecked = true;
    }

    fn end(&mut self, finished: bool) {
        let prompts = std::mem::take(&mut self.prompts);
        let mut result = json!({"type": "result", "subtype": "success", "is_error": false,
            "result": "", "user_message_uuids": prompts});
        if std::mem::take(&mut self.unchecked) {
            // An answer and an error in one: the words are those of Claude Code 2.1.348.
            result["is_error"] = true.into();
            result["errors"] = json!([
                "Auto mode could not check some actions Claude tried, so they did not run: \
                 Bash (4 calls). To run them, try again or use another permission mode. \
                 [auto_mode_unchecked]"
            ]);
        }
        if !finished {
            result["subtype"] = "error_during_execution".into();
            result["is_error"] = true.into();
        }
        if !self.signed_in {
            let content = json!([{"type": "text", "text": "Please run /login"}]);
            tell(
                json!({"type": "assistant", "error": "authentication_failed", "message": {"content": content}}),
            );
            result["is_error"] = true.into();
        }
        tell(result);
        self.state("idle");
    }
}

pub struct Codex {
    home: PathBuf,
    signed_in: bool,
    thread: String,
    turn: u64,
    active: bool,
    asked: u64,
}

impl Codex {
    pub fn new(home: PathBuf, signed_in: bool) -> Self {
        Self {
            home,
            signed_in,
            thread: String::new(),
            turn: 0,
            active: false,
            asked: 0,
        }
    }

    fn note(&self, method: &str, mut params: Value) {
        params["threadId"] = self.thread.as_str().into();
        tell(json!({"method": method, "params": params}));
    }

    fn item(&self, method: &str, item: Value) {
        self.note(method, json!({"item": item}));
    }
}

impl Voice for Codex {
    fn session(&self) -> String {
        self.thread.clone()
    }

    fn hear(&mut self, line: &Value) -> Option<Heard> {
        let (id, params) = (&line["id"], &line["params"]);
        let reply = |result: Value| tell(json!({"id": id, "result": result}));
        let Some(method) = line["method"].as_str() else {
            assert_eq!(*id, json!(self.asked));
            return Some(Heard::Answer(line["result"]["decision"] == "accept"));
        };
        let prompt = || Some(Heard::Prompt(params["input"][0]["text"].as_str()?.into()));
        match method {
            "initialize" => reply(json!({})),
            "account/read" => {
                let account = self.signed_in.then(|| json!({"type": "chatgpt"}));
                reply(json!({"account": account, "requiresOpenaiAuth": true}));
            }
            "thread/start" | "thread/resume" => {
                assert_eq!(params["approvalPolicy"], "on-request");
                assert_eq!(params["approvalsReviewer"], "auto_review");
                assert_eq!(params["sandbox"], "workspace-write");
                if let Some(thread) = params["threadId"].as_str() {
                    if !self.home.join(thread).exists() {
                        tell(
                            json!({"id": id, "error": {"code": -32600, "message": "no rollout found"}}),
                        );
                        return None;
                    }
                    self.thread = thread.into();
                } else {
                    self.thread = format!("thread-{}", std::process::id());
                }
                reply(
                    json!({"thread": {"id": self.thread}, "approvalPolicy": "on-request",
                    "sandbox": {"type": "workspaceWrite"}}),
                );
            }
            "turn/start" => {
                self.turn += 1;
                self.active = true;
                reply(json!({"turn": {"id": self.turn.to_string()}}));
                return prompt();
            }
            "turn/steer" if self.active => {
                assert_eq!(params["expectedTurnId"], self.turn.to_string());
                reply(json!({"turnId": self.turn.to_string()}));
                return prompt();
            }
            "turn/steer" => {
                let error = json!({"code": -32600, "message": "no active turn to steer"});
                tell(json!({"id": id, "error": error}));
            }
            "turn/interrupt" => {
                reply(json!({}));
                return Some(Heard::Interrupt);
            }
            _ => {}
        }
        None
    }

    fn begin(&mut self) {
        self.note(
            "turn/started",
            json!({"turn": {"id": self.turn.to_string()}}),
        );
    }

    fn say(&mut self, text: &str) {
        let item = json!({"type": "agentMessage", "id": "m", "text": text});
        self.item("item/completed", item);
    }

    fn wrote(&mut self, path: &Path, old: &str, new: &str) {
        let diff = match old {
            "" => new.to_owned(),
            old => format!("@@ -1 +1 @@\n-{old}+{new}"),
        };
        let kind = if old.is_empty() { "add" } else { "update" };
        let change = json!({"path": path, "kind": {"type": kind}, "diff": diff});
        let item =
            json!({"type": "fileChange", "id": "w", "status": "completed", "changes": [change]});
        self.item("item/completed", item);
    }

    fn run(&mut self, command: &str, over: bool) {
        let item = json!({"type": "commandExecution", "id": "r",
            "command": format!("/bin/zsh -lc '{command}'"),
            "commandActions": [{"type": "unknown", "command": command}]});
        self.item(
            if over {
                "item/completed"
            } else {
                "item/started"
            },
            item,
        );
    }

    fn ask(&mut self, command: &str) {
        self.asked += 1;
        let params = json!({"threadId": self.thread, "itemId": "c", "reason": "why", "command": command,
            "cwd": std::env::current_dir().unwrap()});
        tell(
            json!({"id": self.asked, "method": "item/commandExecution/requestApproval", "params": params}),
        );
    }

    fn recount(&mut self) {
        self.asked -= 1;
    }

    fn take_back(&mut self) {
        self.note("serverRequest/resolved", json!({"requestId": self.asked}));
    }

    fn end(&mut self, finished: bool) {
        self.active = false;
        let status = if finished { "completed" } else { "interrupted" };
        let turn = json!({"id": self.turn.to_string(), "status": status});
        self.note("turn/completed", json!({"turn": turn}));
    }
}

pub struct Acp {
    home: PathBuf,
    signed_in: bool,
    session: String,
    mode: String,
    prompts: Vec<Value>,
    asked: u64,
    calls: u64,
}

impl Acp {
    pub fn new(home: PathBuf, signed_in: bool) -> Self {
        Self {
            home,
            signed_in,
            session: String::new(),
            mode: "default".into(),
            prompts: Vec::new(),
            asked: 0,
            calls: 0,
        }
    }

    fn update(&self, update: Value) {
        let params = json!({"sessionId": self.session, "update": update});
        tell(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}));
    }
}

impl Voice for Acp {
    fn session(&self) -> String {
        self.session.clone()
    }

    fn hear(&mut self, line: &Value) -> Option<Heard> {
        assert_eq!(line["jsonrpc"], "2.0");
        let (id, params) = (&line["id"], &line["params"]);
        let reply = |result: Value| tell(json!({"jsonrpc": "2.0", "id": id, "result": result}));
        let Some(method) = line["method"].as_str() else {
            assert!(id.as_u64() <= Some(self.asked));
            let chosen = &line["result"]["outcome"]["optionId"];
            assert_ne!(*chosen, "always");
            return Some(Heard::Answer(*chosen == "once"));
        };
        match method {
            "initialize" => reply(json!({"protocolVersion": 1, "agentCapabilities":
                {"sessionCapabilities": {"resume": {}}}})),
            "session/new" if !self.signed_in => {
                let error = json!({"code": -32000, "message": "Authentication required"});
                tell(json!({"jsonrpc": "2.0", "id": id, "error": error}));
            }
            "session/new" => {
                self.session = format!("session-{}", std::process::id());
                reply(json!({"sessionId": self.session}));
            }
            "session/resume" => {
                let session = params["sessionId"].as_str().unwrap();
                if self.home.join(session).exists() {
                    self.session = session.into();
                    reply(json!({}));
                } else {
                    let error = json!({"code": -32002, "message": "Resource not found"});
                    tell(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                }
            }
            "session/set_mode" => {
                self.mode = params["modeId"].as_str().unwrap().into();
                reply(json!({}));
            }
            "session/prompt" => {
                assert_eq!(self.mode, "auto");
                self.prompts.push(id.clone());
                let text = params["prompt"][0]["text"].as_str().unwrap();
                return Some(Heard::Prompt(text.into()));
            }
            "session/cancel" => return Some(Heard::Interrupt),
            _ => {}
        }
        None
    }

    fn begin(&mut self) {}

    fn say(&mut self, text: &str) {
        self.calls += 1;
        // In two pieces, as a model would.
        let middle = text.char_indices().nth(1).map_or(text.len(), |(at, _)| at);
        for piece in [&text[..middle], &text[middle..]] {
            let content = json!({"type": "text", "text": piece});
            self.update(json!({"sessionUpdate": "agent_message_chunk",
                "messageId": self.calls.to_string(), "content": content}));
        }
    }

    fn wrote(&mut self, path: &Path, old: &str, new: &str) {
        self.calls += 1;
        let id = self.calls.to_string();
        let old = (!old.is_empty()).then_some(old);
        let diff = json!([{"type": "diff", "path": path, "oldText": old, "newText": new}]);
        self.update(json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "Edit", "kind": "edit"}));
        self.update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": id,
            "status": "completed", "content": diff}),
        );
    }

    fn run(&mut self, command: &str, over: bool) {
        self.update(if over {
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "r", "status": "completed"})
        } else {
            json!({"sessionUpdate": "tool_call", "toolCallId": "r", "title": "Run",
                "kind": "execute", "status": "in_progress", "rawInput": {"CommandLine": command}})
        });
    }

    fn ask(&mut self, command: &str) {
        self.asked += 1;
        self.calls += 1;
        let call =
            json!({"toolCallId": self.calls.to_string(), "title": command, "kind": "execute"});
        let options = json!([
            {"optionId": "always", "name": "Always", "kind": "allow_always"},
            {"optionId": "once", "name": "Once", "kind": "allow_once"},
            {"optionId": "no", "name": "No", "kind": "reject_once"},
        ]);
        let params = json!({"sessionId": self.session, "toolCall": call, "options": options});
        tell(
            json!({"jsonrpc": "2.0", "id": self.asked, "method": "session/request_permission", "params": params}),
        );
    }

    fn recount(&mut self) {
        self.asked -= 1;
    }

    fn take_back(&mut self) {
        let params = json!({"requestId": self.asked});
        tell(json!({"jsonrpc": "2.0", "method": "$/cancel_request", "params": params}));
    }

    fn end(&mut self, finished: bool) {
        let reason = if finished { "end_turn" } else { "cancelled" };
        for id in std::mem::take(&mut self.prompts) {
            tell(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": reason}}));
        }
    }
}
