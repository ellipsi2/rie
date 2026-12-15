//! What the session loop and a tool's own way of talking have in common.

use std::collections::HashMap;

use rie_core::{Agent, Deed, FileChange, Work};
use serde_json::{Value, json};

use crate::show;

/// Turns one tool's lines into [`Out`]s and what we want into that tool's lines.
/// It starts nothing and waits for nothing.
pub trait Protocol: Send {
    fn args(&self) -> Vec<String>;
    /// The first lines to a freshly started program.
    fn open(&mut self, out: &mut Vec<Out>);
    /// Whether the tool has taken up the session.
    fn ready(&self) -> bool;
    /// Gives the agent something to do, now or as soon as it is ready.
    fn say(&mut self, text: &str, out: &mut Vec<Out>);
    fn interrupt(&mut self, out: &mut Vec<Out>);
    fn line(&mut self, line: &Value, out: &mut Vec<Out>);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Send(Value),
    Session(String),
    Said(String),
    Changed(FileChange),
    /// A step began, or more is known about the one with this id.
    Began(String, Work),
    Over(String),
    Ask(Box<Ask>),
    /// The tool took the request with this key back.
    AskGone(String),
    /// Everything asked of the agent is done, or went wrong for the given reason.
    Ended(Result<(), String>),
    /// The session cannot go on.
    Broken(String),
}

/// A request together with both answers to it. An adapter never sends `yes` itself;
/// the session loop does, and only when the user allowed it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub key: String,
    pub reason: Option<String>,
    pub detail: String,
    pub yes: Value,
    pub no: Value,
    /// Sent when nobody is going to answer, for protocols that tell this from a no.
    pub unanswered: Option<Value>,
}

/// The names of our own requests that still wait for a reply.
pub struct Rpc<K> {
    /// Codex leaves the version out of every message.
    versioned: bool,
    next: i64,
    waiting: HashMap<i64, K>,
}

pub enum Incoming<'a, K> {
    Request {
        id: &'a Value,
        method: &'a str,
        params: &'a Value,
    },
    Note {
        method: &'a str,
        params: &'a Value,
    },
    Reply(K, Result<&'a Value, &'a Value>),
    Unknown,
}

impl<K> Rpc<K> {
    pub fn new(versioned: bool) -> Self {
        Self {
            versioned,
            next: 0,
            waiting: HashMap::new(),
        }
    }

    fn message(&self, mut body: Value) -> Out {
        if self.versioned {
            body["jsonrpc"] = "2.0".into();
        }
        Out::Send(body)
    }

    pub fn call(&mut self, what: K, method: &str, params: Value) -> Out {
        self.next += 1;
        self.waiting.insert(self.next, what);
        self.message(json!({"id": self.next, "method": method, "params": params}))
    }

    pub fn note(&self, method: &str, params: Option<Value>) -> Out {
        let mut body = json!({"method": method});
        if let Some(params) = params {
            body["params"] = params;
        }
        self.message(body)
    }

    pub fn result(&self, id: &Value, result: Value) -> Value {
        match self.message(json!({"id": id, "result": result})) {
            Out::Send(line) => line,
            _ => Value::Null,
        }
    }

    pub fn refuse(&self, id: &Value) -> Out {
        self.message(json!({"id": id, "error": {"code": -32601, "message": "not supported"}}))
    }

    pub fn read<'a>(&mut self, line: &'a Value) -> Incoming<'a, K> {
        let params = &line["params"];
        match (line.get("id"), line["method"].as_str()) {
            (Some(id), Some(method)) => Incoming::Request { id, method, params },
            (None, Some(method)) => Incoming::Note { method, params },
            (Some(id), None) => match id.as_i64().and_then(|id| self.waiting.remove(&id)) {
                Some(what) => Incoming::Reply(
                    what,
                    match line.get("error") {
                        Some(error) => Err(error),
                        None => Ok(&line["result"]),
                    },
                ),
                None => Incoming::Unknown,
            },
            (None, None) => Incoming::Unknown,
        }
    }
}

pub fn work(deed: Deed, what: &str) -> Work {
    Work {
        deed,
        what: show::line(what),
    }
}

/// What an agent is told when it put a question to the user. The user answers with an
/// ordinary message, so the turn has to end first.
pub const QUESTION_SHOWN: &str = "Your question is now shown to the user, who has not answered it yet. \
     The answer comes as the next message. End your turn now and do not choose for the user.";

pub fn signed_out(agent: Agent) -> String {
    format!(
        "{}에 로그인되어 있지 않아요. 터미널에서 로그인해 주세요.",
        agent.name()
    )
}

pub fn used_up(agent: Agent) -> String {
    format!("{}의 사용량을 다 썼어요.", agent.name())
}

pub fn went_wrong(agent: Agent) -> String {
    format!("{}가 오류로 멈췄어요.", agent.name())
}

pub fn lost_session() -> String {
    "이어 갈 대화를 찾지 못했어요.".into()
}

pub fn refused_unseen() -> String {
    "무엇을 하려는지 알려 주지 않은 요청이라 거절했어요.".into()
}
