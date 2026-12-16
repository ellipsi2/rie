//! What is kept between runs.

use rie_app::Store;
use rie_core::{
    Action, Agent, Choices, Input, JobId, Knob, Lesson, Phase, Pick, Plan, PlanChange, PlanStep,
    Reply, State, StepStatus,
};

fn busy() -> State {
    let mut state = State::default();
    state.update(Input::Typed("로그인 고쳐 줘.".into()), "14:02");
    let start = Action::Start {
        agent: Agent::ClaudeCode,
        project: "/notes-app".into(),
        title: "로그인".into(),
        prompt: "고쳐 줘.".into(),
        after: None,
    };
    let reply = Reply {
        say: "맡겼어요.".into(),
        actions: vec![start],
        ..Reply::default()
    };
    state.update(Input::Replied(reply), "14:02");
    state
}

#[test]
fn the_state_comes_back_with_its_running_work_cut_off() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("rie-bot/state.json");
    let (store, none) = Store::open(path.clone());
    assert!(none.is_none());
    let state = busy();
    store.save(&State::default());
    store.save(&state);
    store.flush();

    let (_, back) = Store::open(path.clone());
    let back = back.unwrap();
    assert_eq!(back.talk, state.talk);
    assert_eq!(back.jobs[0].title, "로그인");
    assert_eq!(back.jobs[0].phase, Phase::Checking);
    let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
    assert_eq!(files, 1, "no half-written file stays behind");
}

#[test]
fn a_damaged_file_is_kept_aside_and_a_new_one_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("state.json");
    std::fs::write(&path, "{\"talk\": [").unwrap();

    let (store, state) = Store::open(path.clone());
    assert!(state.is_none());
    let kept: Vec<_> = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1);
    assert_ne!(kept[0], path);
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), "{\"talk\": [");

    store.save(&busy());
    store.flush();
    assert!(Store::open(path).1.is_some());
    assert!(kept[0].exists());
}

#[test]
fn a_file_that_cannot_be_read_is_never_written_over() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("state.json");
    std::fs::create_dir(&path).unwrap();
    let (store, state) = Store::open(path.clone());
    assert!(state.is_none());
    store.save(&busy());
    store.flush();
    assert!(path.is_dir());
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn what_was_picked_comes_back_and_a_file_from_before_there_were_settings_opens() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("state.json");
    let mut state = busy();
    let pick = |id: &str| Pick {
        id: id.into(),
        name: id.to_uppercase(),
    };
    state.update(Input::UseMicrophone(Some(pick("m2"))), "14:02");
    state.update(Input::UseVoice(pick("v3")), "14:02");
    state.update(Input::Tune(Knob::Model, "sonnet"), "14:02");
    let lesson = Lesson {
        job: JobId(2),
        project: "/notes-app".into(),
        cue: "고칠 때".into(),
        lesson: "시험도 돌려 달라고 해요".into(),
        evidence: "시험도".into(),
    };
    state.update(Input::Reflected(Some(lesson.clone())), "14:02");
    let plan = Plan {
        goal: "로그인 고치기".into(),
        steps: vec![PlanStep {
            title: "화면".into(),
            status: StepStatus::Working,
        }],
    };
    state.update(Input::Typed("계획대로 해 줘".into()), "14:02");
    let reply = Reply {
        say: "네.".into(),
        plan: PlanChange::Set(plan.clone()),
        ..Reply::default()
    };
    state.update(Input::Replied(reply), "14:02");
    let (store, _) = Store::open(path.clone());
    store.save(&state);
    store.flush();
    let back = Store::open(path.clone()).1.unwrap();
    assert_eq!(back.choices.microphone, Some(pick("m2")));
    assert_eq!(back.choices.voice, Some(pick("v3")));
    assert_eq!(back.tuning.get(Knob::Model), "sonnet");
    assert_eq!(back.lessons, [lesson]);
    assert_eq!(back.plan, Some(plan));

    let mut file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    file.as_object_mut().unwrap().remove("choices").unwrap();
    file.as_object_mut().unwrap().remove("tuning").unwrap();
    file.as_object_mut().unwrap().remove("lessons").unwrap();
    file.as_object_mut().unwrap().remove("plan").unwrap();
    file.as_object_mut().unwrap().remove("alone").unwrap();
    let job = file["jobs"][0].as_object_mut().unwrap();
    job.remove("care").unwrap();
    job.remove("after").unwrap();
    std::fs::write(&path, file.to_string()).unwrap();
    let old = Store::open(path).1.unwrap();
    assert_eq!(old.choices, Choices::default());
    assert!(old.lessons.is_empty());
    assert_eq!(old.jobs.len(), 1);
    assert_eq!(old.talk, state.talk);
}
