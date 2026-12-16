//! What a run may answer, and what becomes of an answer that does not fit the moment.

use std::path::PathBuf;

use rie_core::{Action, Agent, Decision, PlanChange, Reply, Stand, StepStatus};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::prompt::Scene;

/// With `for_news` nobody spoke, so a yes cannot even be worded.
pub(crate) fn schema(for_news: bool) -> Value {
    let action = |name: &str, fields: Value| {
        let mut properties = fields;
        properties["do"] = json!({"type": "string", "enum": [name]});
        let required: Vec<_> = properties
            .as_object()
            .into_iter()
            .flat_map(|fields| fields.keys().cloned())
            .collect();
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    };
    let (text, job) = (json!({"type": "string"}), json!({"type": "integer"}));
    let allow = if for_news {
        json!({"type": "boolean", "enum": [false]})
    } else {
        json!({"type": "boolean"})
    };
    let mut actions = vec![
        action(
            "start",
            json!({
                "agent": {"type": "string", "enum": Agent::ALL},
                "project": text,
                "title": text,
                "prompt": text,
                "after": {"anyOf": [{"type": "null"}, job]},
            }),
        ),
        action("tell", json!({"job": job, "text": text})),
        action("answer", json!({"job": job, "allow": allow})),
    ];
    if !for_news {
        actions.extend([
            action("stop", json!({"job": job})),
            action("clear", json!({"job": job})),
            action("forget", json!({"lesson": job})),
        ]);
    }
    let object = |properties: Value, required: &[&str]| {
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    };
    let step = object(
        json!({"title": text, "status": {"type": "string", "enum": StepStatus::ALL}}),
        &["title", "status"],
    );
    let plan = object(
        json!({"goal": text, "steps": {"type": "array", "items": step}}),
        &["goal", "steps"],
    );
    let mut properties = json!({
        "say": text,
        "plan": {"anyOf": [
            {"type": "string", "enum": ["keep", "clear"]},
            object(json!({"set": plan}), &["set"]),
        ]},
        "actions": {"type": "array", "items": {"anyOf": actions}},
    });
    if !for_news {
        return object(properties, &["say", "plan", "actions"]);
    }
    properties["stands"] = json!({"type": "string", "enum": Stand::ALL});
    object(properties, &["say", "plan", "actions", "stands"])
}

#[derive(Deserialize)]
struct Answer {
    say: String,
    #[serde(default)]
    plan: PlanChange,
    #[serde(default)]
    actions: Vec<Value>,
}

/// `None` when there is nothing in it to say. An action that cannot be meant turns the whole
/// reply into a question, as its words describe something that will not happen.
pub(crate) fn check(answer: Value, scene: &Scene, folders: &[PathBuf]) -> Option<Reply> {
    let answer: Answer = serde_json::from_value(answer).ok()?;
    if answer.say.trim().is_empty() {
        return None;
    }
    let actions: Result<Vec<_>, _> = answer
        .actions
        .into_iter()
        .map(|action| fits(action, scene, folders))
        .collect();
    let actions = actions.and_then(|actions| {
        let is_answer = |action: &&Action| matches!(action, Action::Answer { .. });
        if actions.iter().filter(is_answer).count() > 1 {
            return Err("한 번에 하나씩 답할 수 있어요. 어느 요청에 답할까요?");
        }
        Ok(actions)
    });
    Some(match actions {
        Ok(actions) => Reply {
            say: answer.say,
            plan: answer.plan,
            actions,
        },
        Err(question) => Reply {
            say: question.into(),
            ..Reply::default()
        },
    })
}

/// As [`check`], but with nobody there to answer a question: an action that cannot be meant
/// spoils the whole decision.
pub(crate) fn check_decision(
    answer: Value,
    scene: &Scene,
    folders: &[PathBuf],
) -> Option<Decision> {
    let stands: Stand = serde_json::from_value(answer.get("stands")?.clone()).ok()?;
    let answer: Answer = serde_json::from_value(answer).ok()?;
    if answer.say.trim().is_empty() {
        return None;
    }
    let mut actions = Vec::new();
    for action in answer.actions {
        let action = fits(action, scene, folders).ok()?;
        let is_possible = match &action {
            Action::Start { .. } | Action::Tell { .. } => true,
            Action::Answer { allow, .. } => !allow,
            Action::Stop { .. } | Action::Clear { .. } | Action::Forget { .. } => false,
        };
        if !is_possible {
            return None;
        }
        actions.push(action);
    }
    Some(Decision {
        stands,
        reply: Reply {
            say: answer.say,
            plan: answer.plan,
            actions,
        },
    })
}

fn fits(action: Value, scene: &Scene, folders: &[PathBuf]) -> Result<Action, &'static str> {
    let names_unknown_agent = action
        .get("agent")
        .is_some_and(|agent| serde_json::from_value::<Agent>(agent.clone()).is_err());
    if names_unknown_agent {
        return Err("Claude Code, Codex, Antigravity 중에 누구에게 맡길까요?");
    }
    let action =
        serde_json::from_value(action).map_err(|_| "잘 알아듣지 못했어요. 무엇을 할까요?")?;
    match &action {
        Action::Start {
            agent,
            project,
            title,
            prompt,
            after,
        } => {
            if !scene.has(*agent) {
                return Err("그 에이전트는 이 맥에 없어요. 누구에게 맡길까요?");
            }
            if after.is_some_and(|after| !scene.knows(after)) {
                return Err("어느 일을 이어서 할까요?");
            }
            if !folders.contains(project) {
                return Err("어느 프로젝트에서 할까요?");
            }
            if title.trim().is_empty() || prompt.trim().is_empty() {
                return Err("무엇을 맡길까요?");
            }
        }
        Action::Answer { job, .. } if scene.knows(*job) => {
            if !scene.can_answer(*job) {
                return Err("지금 답할 수 있는 요청이 없어요. 무엇을 할까요?");
            }
        }
        Action::Tell { job, text } if scene.knows(*job) => {
            if text.trim().is_empty() {
                return Err("뭐라고 전할까요?");
            }
        }
        Action::Stop { job } | Action::Clear { job } if scene.knows(*job) => {}
        Action::Forget { lesson } => {
            if !scene.learned(*lesson) {
                return Err("배운 것 중에 무엇을 잊을까요?");
            }
        }
        Action::Answer { .. }
        | Action::Tell { .. }
        | Action::Stop { .. }
        | Action::Clear { .. } => {
            return Err("어느 일을 말하는 거예요?");
        }
    }
    Ok(action)
}
