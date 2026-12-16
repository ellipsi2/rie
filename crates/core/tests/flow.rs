use rie_core::*;

const NOW: &str = "14:02";
const BRIEF: &str = "네 단계를 다 했어요. 커밋할지 정해 주세요.";

fn step(s: &mut State, input: Input) -> Vec<Effect> {
    s.update(input, NOW)
}

fn start(s: &mut State, agent: Agent, title: &str) -> JobId {
    step(s, Input::Typed(title.into()));
    let action = Action::Start {
        agent,
        project: "/p/notes-app".into(),
        title: title.into(),
        prompt: title.into(),
        after: None,
    };
    step(
        s,
        Input::Replied(Reply {
            say: "맡겼어요.".into(),
            actions: vec![action],
            ..Reply::default()
        }),
    );
    s.jobs.last().unwrap().id
}

type Decided = Result<Decision, String>;

/// `job` ends its turn, and the brain decides about it.
fn look(s: &mut State, job: JobId, decision: Decided) -> Vec<Effect> {
    let out = s.update(Input::Agent(job, AgentEvent::Finished), NOW);
    decided(s, &out, decision)
}

fn asked(out: &[Effect]) -> Option<u64> {
    out.iter().find_map(|e| match e {
        Effect::Weigh { run, .. } => Some(*run),
        _ => None,
    })
}

/// The brain decides about what `out` asked it.
fn decided(s: &mut State, out: &[Effect], decision: Decided) -> Vec<Effect> {
    let run = asked(out).unwrap_or_else(|| panic!("nobody asked: {out:?}"));
    s.update(Input::Weighed { run, decision }, NOW)
}

fn decision(stands: Stand, say: &str, actions: Vec<Action>) -> Decided {
    let reply = Reply {
        say: say.into(),
        actions,
        ..Reply::default()
    };
    Ok(Decision { stands, reply })
}

/// `job` ends its turn and is complete.
fn finish(s: &mut State, job: JobId) -> Vec<Effect> {
    look(s, job, decision(Stand::Done, BRIEF, vec![]))
}

fn ask(s: &mut State, job: JobId, id: &str) -> ApprovalId {
    let id = ApprovalId(id.into());
    let approval = Approval {
        id: id.clone(),
        reason: None,
        detail: "git push --force".into(),
    };
    step(s, Input::Agent(job, AgentEvent::Asked(approval)));
    id
}

fn answers(effects: &[Effect]) -> Vec<(&ApprovalId, bool)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::AnswerJob {
                approval, allow, ..
            } => Some((approval, *allow)),
            _ => None,
        })
        .collect()
}

fn reply(actions: Vec<Action>) -> Input {
    Input::Replied(Reply {
        say: "허락했어요.".into(),
        actions,
        ..Reply::default()
    })
}

#[test]
fn records_only_between_mic_down_and_mic_up() {
    let mut s = State::default();
    assert_eq!(step(&mut s, Input::MicUp), []);
    assert!(step(&mut s, Input::MicDown).contains(&Effect::StartListening));
    assert_eq!(step(&mut s, Input::MicDown), []);
    assert_eq!(step(&mut s, Input::MicUp), [Effect::FinishListening]);
    assert_eq!(
        step(&mut s, Input::MicDown),
        [],
        "the last words are still being read"
    );
    step(&mut s, Input::Heard("안녕".into()));
    assert_eq!(s.mic, Mic::Off);
    assert!(step(&mut s, Input::MicDown).contains(&Effect::StartListening));
}

#[test]
fn holding_the_mic_silences_the_bot() {
    let mut s = State::default();
    let speaking = Speaking {
        message: MessageId(1),
        words: 1,
    };
    step(&mut s, Input::Spoken(speaking));
    assert!(step(&mut s, Input::MicDown).contains(&Effect::Hush));
    step(&mut s, Input::Spoken(speaking));
    assert_eq!(s.speaking, None);
}

#[test]
fn saying_nothing_asks_nothing() {
    let mut s = State::default();
    step(&mut s, Input::MicDown);
    step(&mut s, Input::MicUp);
    assert_eq!(step(&mut s, Input::Heard("  ".into())), []);
    assert!(s.talk.is_empty());
}

#[test]
fn an_agent_can_hold_several_jobs_and_stopping_one_leaves_the_other() {
    let mut s = State::default();
    let a = start(&mut s, Agent::ClaudeCode, "로그인");
    let b = start(&mut s, Agent::ClaudeCode, "글꼴");
    assert!(step(&mut s, Input::Stop(a)).contains(&Effect::StopJob(a)));
    assert_eq!(s.job(a).unwrap().mark(), Mark::Finished);
    assert_eq!(s.job(b).unwrap().mark(), Mark::Working);
}

#[test]
fn a_yes_answers_only_what_was_asked_before_the_user_began_to_speak() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "로그인");
    step(&mut s, Input::MicDown);
    let late = ask(&mut s, job, "late");
    step(&mut s, Input::MicUp);
    step(&mut s, Input::Heard("응".into()));
    let out = step(&mut s, reply(vec![Action::Answer { job, allow: true }]));
    assert_eq!(answers(&out), []);
    assert!(s.is_pending(job, &late));

    step(&mut s, Input::Typed("응".into()));
    let out = step(&mut s, reply(vec![Action::Answer { job, allow: true }]));
    assert_eq!(answers(&out), [(&late, true)]);
    assert!(!s.is_pending(job, &late));
}

#[test]
fn one_yes_answers_one_request() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "결제");
    let first = ask(&mut s, job, "1");
    let second = ask(&mut s, job, "2");
    step(&mut s, Input::Typed("응".into()));
    let out = step(&mut s, reply(vec![Action::Answer { job, allow: true }]));
    assert_eq!(answers(&out), [(&first, true)]);
    assert!(s.is_pending(job, &second));
}

#[test]
fn a_button_answers_its_own_request_once() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "결제");
    let approval = ask(&mut s, job, "1");
    let press = Input::Pressed {
        job,
        approval: approval.clone(),
        allow: false,
    };
    assert_eq!(answers(&step(&mut s, press.clone())), [(&approval, false)]);
    assert_eq!(step(&mut s, press), []);
}

#[test]
fn a_stopped_job_asks_for_nothing_and_stays_stopped() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "결제");
    ask(&mut s, job, "1");
    step(&mut s, Input::Stop(job));
    ask(&mut s, job, "2");
    step(&mut s, Input::Agent(job, AgentEvent::Finished));
    assert!(s.job(job).unwrap().asks.is_empty());
    assert_eq!(s.job(job).unwrap().phase, Phase::Stopped);
}

#[test]
fn turns_reach_the_brain_one_at_a_time_in_order() {
    let mut s = State::default();
    let asked = |out: Vec<Effect>| {
        out.into_iter()
            .filter_map(|e| {
                if let Effect::AskBrain(t) = e {
                    Some(t.said)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(asked(step(&mut s, Input::Typed("하나".into()))), ["하나"]);
    assert!(asked(step(&mut s, Input::Typed("둘".into()))).is_empty());
    assert_eq!(
        asked(step(&mut s, Input::BrainFailed("실패".into()))),
        ["둘"]
    );
    assert!(asked(step(&mut s, reply(vec![]))).is_empty());
    assert!(!s.thinking());
}

#[test]
fn finished_jobs_stay_until_cleared_and_working_ones_cannot_be_cleared() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Antigravity, "목록");
    step(&mut s, Input::Open(Room::Job(job)));
    assert_eq!(step(&mut s, Input::Clear(job)), []);
    finish(&mut s, job);
    assert_eq!(s.jobs.len(), 1);
    step(&mut s, Input::Clear(job));
    assert!(s.jobs.is_empty());
    assert_eq!(s.room, Room::Rie);
}

#[test]
fn a_job_for_an_unknown_id_changes_nothing_and_says_so() {
    let mut s = State::default();
    step(&mut s, Input::Typed("멈춰".into()));
    let out = step(&mut s, reply(vec![Action::Stop { job: JobId(99) }]));
    assert!(
        out.iter()
            .any(|e| matches!(e, Effect::Speak { text, .. } if text.contains("찾지 못했")))
    );
}

#[test]
fn work_cut_off_by_closing_the_app_goes_on_after_a_restart_unless_that_is_turned_off() {
    let mut s = State::default();
    let (cut, stopped) = (
        start(&mut s, Agent::ClaudeCode, "로그인"),
        start(&mut s, Agent::Codex, "결제"),
    );
    ask(&mut s, cut, "1");
    step(&mut s, Input::Stop(stopped));

    let mut off = s.clone();
    step(&mut off, Input::Tune(Knob::Autonomy, "off"));
    let mut off = off.after_restart();
    assert_eq!(step(&mut off, Input::Woke), []);
    assert_eq!(off.job(cut).unwrap().phase, Phase::Stopped);

    let mut s = s.after_restart();
    assert!(s.job(cut).unwrap().asks.is_empty());
    let out = step(&mut s, Input::Woke);
    let [(job, text)] = &told(&out)[..] else {
        panic!("{out:?}")
    };
    assert_eq!(*job, cut, "what the user stopped stays stopped");
    assert!(text.contains("앱이 꺼지면서") && text.ends_with("로그인"));
    assert_eq!(s.job(cut).unwrap().phase, Phase::Working);
    assert_eq!(spoken(&out), "", "nothing is asked of the user");
    assert!(last_line(&s).contains("이어서 하게 했어요"));
}

#[test]
fn the_same_request_number_on_another_job_is_another_request() {
    let mut s = State::default();
    let a = start(&mut s, Agent::Codex, "결제");
    let b = start(&mut s, Agent::Codex, "검색");
    ask(&mut s, a, "0");
    step(&mut s, Input::MicDown);
    let late = ask(&mut s, b, "0");
    step(&mut s, Input::MicUp);
    step(&mut s, Input::Heard("응".into()));
    let out = step(
        &mut s,
        reply(vec![Action::Answer {
            job: b,
            allow: true,
        }]),
    );
    assert_eq!(answers(&out), []);
    assert!(s.is_pending(b, &late));
}

#[test]
fn a_reason_for_silence_is_written_once_and_not_read_aloud() {
    let mut s = State::default();
    let failed = |id| Input::SpeechFailed {
        message: MessageId(id),
        why: "ElevenLabs 키가 맞지 않아요.".into(),
    };
    assert_eq!(step(&mut s, failed(1)), [Effect::Save]);
    assert_eq!(step(&mut s, failed(2)), []);
    assert_eq!(s.talk.len(), 1);
    step(&mut s, Input::SpeechEnded(MessageId(3)));
    assert_eq!(step(&mut s, failed(4)), [Effect::Save]);
}

#[test]
fn a_job_that_speaks_again_after_its_end_is_working_again() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "결제");
    finish(&mut s, job);
    let approval = ask(&mut s, job, "1");
    assert!(s.is_pending(job, &approval));
    finish(&mut s, job);
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
}

#[test]
fn the_meter_moves_only_while_the_button_is_held_and_starts_empty_each_time() {
    let mut s = State::default();
    step(&mut s, Input::Loudness(200));
    assert!(s.loudness.is_empty());
    step(&mut s, Input::MicDown);
    for loudness in 0..40 {
        step(&mut s, Input::Loudness(loudness));
    }
    let shown: Vec<u8> = s.loudness.iter().copied().collect();
    assert_eq!(shown, (25..40).collect::<Vec<u8>>());
    step(&mut s, Input::MicUp);
    step(&mut s, Input::Loudness(200));
    assert_eq!(s.loudness.back(), Some(&39));
    step(&mut s, Input::HearingFailed("왜".into()));
    assert_eq!(s.talk.last().unwrap().body, Body::Text("왜".into()));
    step(&mut s, Input::MicDown);
    assert!(s.loudness.is_empty());
}

fn tell(s: &mut State, job: JobId, text: &str) {
    step(s, Input::Typed(text.into()));
    let text = text.into();
    step(s, reply(vec![Action::Tell { job, text }]));
}

fn lesson(job: JobId, lesson: &str) -> Lesson {
    Lesson {
        job,
        project: "/p/notes-app".into(),
        cue: "화면을 고치는 일을 맡길 때".into(),
        lesson: lesson.into(),
        evidence: "좁은 창도".into(),
    }
}

#[test]
fn only_a_job_that_had_to_be_told_more_is_looked_at_and_once_for_each_time() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "결제");
    let finish = |s: &mut State| finish(s, job).contains(&Effect::Reflect(job));
    assert!(!finish(&mut s), "it went well the first time");
    tell(&mut s, job, "좁은 창도");
    assert!(finish(&mut s));
    step(&mut s, Input::Agent(job, AgentEvent::Said("참,".into())));
    assert!(!finish(&mut s), "nothing new was said to it");
    tell(&mut s, job, "넓은 창도");
    assert!(finish(&mut s));

    step(&mut s, Input::Tune(Knob::Learn, "off"));
    tell(&mut s, job, "또");
    assert!(!finish(&mut s));
    step(&mut s, Input::Reflected(Some(lesson(job, "a"))));
    assert!(s.lessons.is_empty());
}

#[test]
fn a_lesson_is_written_in_the_talk_replaces_the_older_one_of_its_job_and_can_be_forgotten() {
    let mut s = State::default();
    let (a, b) = (JobId(1), JobId(2));
    assert_eq!(step(&mut s, Input::Reflected(None)), []);
    assert!(s.talk.is_empty());
    for (job, text) in [(a, "하나"), (b, "둘"), (a, "셋")] {
        let out = step(&mut s, Input::Reflected(Some(lesson(job, text))));
        assert_eq!(out, [Effect::Save], "never read aloud");
    }
    assert_eq!(s.lessons, [lesson(b, "둘"), lesson(a, "셋")]);
    let told = "notes-app 일에서 배웠어요. 화면을 고치는 일을 맡길 때, 셋";
    assert_eq!(s.talk.last().unwrap().body, Body::Text(told.into()));

    step(&mut s, Input::Typed("그건 잊어".into()));
    let out = step(&mut s, reply(vec![Action::Forget { lesson: a }]));
    assert!(out.contains(&Effect::Save));
    assert_eq!(s.lessons, [lesson(b, "둘")]);
    step(&mut s, Input::Typed("그건 잊어".into()));
    step(&mut s, reply(vec![Action::Forget { lesson: a }]));
    let why = "그렇게 배운 것을 찾지 못했어요.";
    assert_eq!(s.talk.last().unwrap().body, Body::Text(why.into()));
}

fn began(step: &str, deed: Deed, what: &str) -> AgentEvent {
    let what = what.into();
    AgentEvent::Began(step.into(), Work { deed, what })
}

#[test]
fn what_an_agent_does_shows_while_it_goes_on_and_stays_in_the_record() {
    let mut s = State::default();
    let id = start(&mut s, Agent::ClaudeCode, "로그인");
    let mut tell = |event| {
        step(&mut s, Input::Agent(id, event));
        let job = s.job(id).unwrap();
        (job.doing.len(), job.preview().into_owned(), job.log.len())
    };
    let nothing = tell(AgentEvent::Over("0".into(), true));
    assert_eq!(nothing, (0, Job::THINKING.into(), 1));
    let test = began("1", Deed::Run, "cargo test");
    assert_eq!(tell(test), (1, "명령 실행 중 cargo test".into(), 1));
    let read = began("2", Deed::Read, "/p/notes-app/src/a.rs");
    assert_eq!(tell(read), (2, "명령 실행 중 cargo test".into(), 1));
    let over = tell(AgentEvent::Over("1".into(), true));
    assert_eq!(over, (1, "파일 읽는 중 src/a.rs".into(), 2));
    let unknown = tell(AgentEvent::Over("1".into(), true));
    assert_eq!(unknown.2, 2, "a step is over once");
    let over = tell(AgentEvent::Over("2".into(), true));
    assert_eq!(over, (0, "파일 읽기 src/a.rs".into(), 3));
    assert_eq!(tell(AgentEvent::Said("끝".into())), (0, "끝".into(), 4));
    // The change itself is told apart, so an edit leaves no second line.
    tell(began("3", Deed::Edit, "/p/notes-app/src/a.rs"));
    assert_eq!(tell(AgentEvent::Over("3".into(), true)).2, 4);
}

#[test]
fn nothing_goes_on_in_a_job_that_is_not_working() {
    let ends = [
        |id| Input::Stop(id),
        |id| Input::Agent(id, AgentEvent::Finished),
        |id| Input::Agent(id, AgentEvent::Failed("왜".into())),
    ];
    for end in ends {
        let mut s = State::default();
        let id = start(&mut s, Agent::Codex, "결제");
        step(&mut s, Input::Agent(id, began("1", Deed::Run, "sleep 9")));
        step(&mut s, end(id));
        let job = s.job(id).unwrap();
        assert!(job.doing.is_empty());
        let did = |m: &Message| matches!(&m.body, Body::Did(work) if work.what == "sleep 9");
        assert!(job.log.iter().any(did));
    }
}

fn told(effects: &[Effect]) -> Vec<(JobId, String)> {
    let tells = effects.iter().filter_map(|e| match e {
        Effect::TellJob { job, text } => Some((*job, text.clone())),
        _ => None,
    });
    tells.collect()
}

fn spoken(effects: &[Effect]) -> String {
    let spoken = effects.iter().filter_map(|e| match e {
        Effect::Speak { text, .. } => Some(text.as_str()),
        _ => None,
    });
    spoken.collect::<Vec<_>>().join("\n")
}

fn fails(s: &mut State, job: JobId, cure: Cure, why: &str) -> Vec<Effect> {
    let halt = Halt::new(cure, why);
    step(s, Input::Agent(job, AgentEvent::Failed(halt)))
}

fn works(s: &mut State, job: JobId) {
    step(s, Input::Agent(job, began("w", Deed::Run, "cargo test")));
    step(s, Input::Agent(job, AgentEvent::Over("w".into(), true)));
}

const ON_IT: &str = "4단계가 남아서 이어서 하게 했어요.";

fn go_on(job: JobId) -> Decided {
    let text = "4단계를 해 주세요.".into();
    decision(Stand::GoingOn, ON_IT, vec![Action::Tell { job, text }])
}

fn last_line(s: &State) -> &str {
    match &s.talk.last().unwrap().body {
        Body::Text(text) => text,
        other => panic!("{other:?}"),
    }
}

const HALT: &str = "자동 모드가 확인하지 못했어요.";

#[test]
fn a_job_that_breaks_off_is_looked_at_and_sent_on_until_it_is_complete() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "계획");
    let out = fails(&mut s, job, Cure::Look, HALT);
    assert_eq!(spoken(&out), "", "news without a next step is no news");
    let shown = s.job(job).unwrap();
    assert_eq!(shown.phase, Phase::Checking);
    assert_eq!(shown.care.halt, Some(HALT.into()));
    assert_eq!(shown.preview(), Job::CHECKING);

    let out = decided(&mut s, &out, go_on(job));
    assert_eq!(told(&out), [(job, "4단계를 해 주세요.".into())]);
    assert_eq!(spoken(&out), "", "the work goes on without the user");
    assert_eq!(last_line(&s), ON_IT);
    assert_eq!(s.job(job).unwrap().phase, Phase::Working);

    // Ending in order is not the same as being complete.
    works(&mut s, job);
    let out = look(&mut s, job, go_on(job));
    assert_eq!((told(&out).len(), spoken(&out)), (1, String::new()));

    works(&mut s, job);
    let out = finish(&mut s, job);
    assert_eq!(spoken(&out), BRIEF);
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
    assert!(
        out.contains(&Effect::Reflect(job)),
        "it had to be corrected, if only by rie"
    );
}

#[test]
fn what_only_the_user_can_settle_is_asked_and_goes_on_at_their_word() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "계획");
    let question = "화면은 만들었어요. 파랑과 초록 가운데 무엇으로 할까요?";
    let out = look(&mut s, job, decision(Stand::NeedsUser, question, vec![]));
    assert_eq!(told(&out), []);
    assert_eq!(spoken(&out), question);
    assert_eq!(s.job(job).unwrap().phase, Phase::Failed);
    tell(&mut s, job, "파랑");
    assert_eq!(s.job(job).unwrap().phase, Phase::Working);
}

#[test]
fn the_word_of_the_user_goes_before_a_look_that_is_still_going_on() {
    for stops in [true, false] {
        let mut s = State::default();
        let job = start(&mut s, Agent::Codex, "계획");
        let late = fails(&mut s, job, Cure::Look, HALT);
        let phase = if stops {
            step(&mut s, Input::Clear(job));
            assert_eq!(s.jobs.len(), 1, "it is not over yet");
            let out = step(&mut s, Input::Stop(job));
            assert!(out.contains(&Effect::StopJob(job)));
            Phase::Stopped
        } else {
            tell(&mut s, job, "그만하고 글꼴부터");
            Phase::Working
        };
        assert_eq!(decided(&mut s, &late, go_on(job)), []);
        assert_eq!(s.job(job).unwrap().phase, phase);
    }
}

#[test]
fn what_has_to_come_back_from_outside_is_tried_again_and_said_once() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "계획");
    let why = "Claude Code의 사용량을 다 썼어요.";
    let mut lines = None;
    for time in 0..30 {
        let mut out = fails(&mut s, job, Cure::Later, why);
        if time == 0 {
            // It could go to another agent, but the brain leaves it.
            assert_eq!(spoken(&out), "");
            out = decided(
                &mut s,
                &out,
                decision(Stand::GoingOn, "기다릴게요.", vec![]),
            );
        }
        assert_eq!(asked(&out), None, "nothing new to decide");
        let round = out.iter().find_map(|e| match e {
            Effect::Wait { round, seconds, .. } => Some((*round, *seconds)),
            _ => None,
        });
        let (round, seconds) = round.unwrap();
        assert_eq!(seconds, 600);
        assert_eq!(spoken(&out).contains(why), time == 0);
        assert_eq!(s.job(job).unwrap().preview(), Job::WAITING);
        let out = step(&mut s, Input::Due { job, round });
        assert!(told(&out)[0].1.ends_with("마지막으로 부탁한 말:\n계획"));
        let now = s.job(job).unwrap().log.len();
        assert_eq!(
            *lines.get_or_insert(now),
            now,
            "the record does not fill up"
        );
        assert_eq!(step(&mut s, Input::Due { job, round }), [], "only once");
    }
    works(&mut s, job);
    assert_eq!(s.left_alone(), 10, "waiting is no act");
    assert_eq!(told(&look(&mut s, job, go_on(job))).len(), 1);
}

#[test]
fn without_a_look_it_goes_on_more_slowly_each_time() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "계획");
    for wait in [60, 300, 900, 900, 900] {
        let out = fails(&mut s, job, Cure::Look, HALT);
        let out = decided(&mut s, &out, Err("왜".into()));
        let waits = out.iter().find_map(|e| match e {
            Effect::Wait { round, seconds, .. } => Some((*round, *seconds)),
            _ => None,
        });
        let (round, seconds) = waits.unwrap();
        assert_eq!(seconds, wait);
        assert_eq!(told(&step(&mut s, Input::Due { job, round })).len(), 1);
    }
    // Nothing broke it off here, so there is nothing to get past; but nobody saw whether it
    // is complete either.
    let report = "# 결과\n\n- 시험\n\n**4단계**까지 `plan.md`대로 마쳤습니다. 커밋은 하지 않았습니다.\n\n## 더\n글";
    step(&mut s, Input::Agent(job, AgentEvent::Said(report.into())));
    let out = look(&mut s, job, Err("한도를 다 썼어요.".into()));
    let said = spoken(&out);
    assert!(said.contains("살펴보지 못했어요") && said.contains("한도를 다 썼어요."));
    let gist = "이래요. 4단계까지 plan.md대로 마쳤습니다. 커밋은 하지 않았습니다. 한도";
    assert!(said.contains(gist), "{said}");
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
}

#[test]
fn going_on_in_vain_or_past_the_set_number_ends_in_a_question() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "계획");
    let mut goes = 0;
    loop {
        let out = fails(&mut s, job, Cure::Look, HALT);
        let out = decided(&mut s, &out, go_on(job));
        if told(&out).is_empty() {
            assert!(spoken(&out).contains("3번 이어서 하게 했는데도"));
            break;
        }
        goes += 1;
    }
    assert_eq!(goes, 3);

    let step_of = |title: &str, status| PlanStep {
        title: title.into(),
        status,
    };
    let plan = Plan {
        goal: "계획".into(),
        steps: vec![
            step_of("하나", StepStatus::Done),
            step_of("둘", StepStatus::Working),
        ],
    };
    step(&mut s, Input::Typed("다른 방법으로".into()));
    step(
        &mut s,
        Input::Replied(Reply {
            say: "네.".into(),
            plan: PlanChange::Set(plan),
            actions: vec![Action::Tell {
                job,
                text: "다른 방법으로".into(),
            }],
        }),
    );
    for (most, limit) in [(5, "5"), (20, "20")] {
        step(&mut s, Input::Tune(Knob::Autonomy, limit));
        tell(&mut s, job, "계속");
        goes = 0;
        loop {
            works(&mut s, job);
            let out = look(&mut s, job, go_on(job));
            if told(&out).is_empty() {
                let said = spoken(&out);
                assert!(said.contains(&format!("{most}번")) && said.ends_with("계속할까요?"));
                assert!(said.contains("2단계 가운데 1단계를 마쳤어요."), "{said}");
                break;
            }
            goes += 1;
        }
        assert_eq!(goes, most);
        assert_eq!(s.job(job).unwrap().phase, Phase::Failed);
    }
}

#[test]
fn a_lost_session_is_begun_anew_and_what_the_user_must_change_is_said() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "계획");
    let started = AgentEvent::Started {
        session: Some("old".into()),
        workdir: "/w".into(),
    };
    step(&mut s, Input::Agent(job, started));
    let out = fails(&mut s, job, Cure::Afresh, "대화를 찾지 못했어요.");
    assert_eq!(told(&out).len(), 1);
    assert_eq!(s.job(job).unwrap().session, None);

    let out = fails(&mut s, job, Cure::User, "폴더가 없어졌어요.");
    assert_eq!(told(&out), []);
    assert!(spoken(&out).contains("폴더가 없어졌어요."));
    assert_eq!(s.job(job).unwrap().phase, Phase::Failed);
}

#[test]
fn with_carrying_on_turned_off_rie_still_says_why_and_what_next() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "계획");
    step(&mut s, Input::Tune(Knob::Autonomy, "off"));
    let out = fails(&mut s, job, Cure::Look, HALT);
    assert_eq!(asked(&out), None);
    let said = spoken(&out);
    assert!(said.contains(HALT) && said.contains("말해 주면"), "{said}");
    tell(&mut s, job, "이어서");
    // The end is accounted for all the same, and what is left is not set off.
    let out = look(&mut s, job, go_on(job));
    assert_eq!(told(&out), []);
    assert!(spoken(&out).contains("말해 주면"));
    tell(&mut s, job, "이어서");
    assert_eq!(spoken(&finish(&mut s, job)), BRIEF);
    // A request is spoken of at once, as nobody looks at it first.
    ask(&mut s, job, "1");
    tell(&mut s, job, "이어서");
    let approval = Approval {
        id: ApprovalId("2".into()),
        reason: None,
        detail: "ls".into(),
    };
    let out = step(&mut s, Input::Agent(job, AgentEvent::Asked(approval)));
    assert!(asked(&out).is_none() && spoken(&out).contains("허락을 기다려요"));
}

fn begins(s: &mut State, job: JobId, folder: &str) {
    let started = AgentEvent::Started {
        session: Some("s".into()),
        workdir: folder.into(),
    };
    step(s, Input::Agent(job, started));
}

fn take_over(agent: Agent, after: JobId) -> Action {
    Action::Start {
        agent,
        project: "/p/notes-app".into(),
        title: "다음".into(),
        prompt: "이어서 해 주세요.".into(),
        after: Some(after),
    }
}

#[test]
fn a_finished_step_hands_its_folder_to_the_next_job_and_the_plan_moves_on_in_silence() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "화면");
    begins(&mut s, job, "/w/1");
    let plan = Plan {
        goal: "로그인".into(),
        steps: vec![PlanStep {
            title: "화면".into(),
            status: StepStatus::Done,
        }],
    };
    let Ok(mut next) = decision(Stand::GoingOn, ON_IT, vec![take_over(Agent::Codex, job)]) else {
        panic!()
    };
    next.reply.plan = PlanChange::Set(plan.clone());
    let out = look(&mut s, job, Ok(next));
    let started = out.iter().find_map(|e| match e {
        Effect::StartJob { agent, after, .. } => Some((*agent, after.clone())),
        _ => None,
    });
    let base = Base {
        job,
        folder: "/w/1".into(),
    };
    assert_eq!(started, Some((Agent::Codex, Some(base))));
    assert_eq!(spoken(&out), "");
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
    assert_eq!(s.plan, Some(plan));

    // Its folder may still be copied, so it cannot be cleared before the new one has its own.
    let next = s.jobs.last().unwrap().id;
    step(&mut s, Input::Clear(job));
    assert!(s.job(job).is_some());
    begins(&mut s, next, "/w/2");
    step(&mut s, Input::Clear(job));
    assert!(s.job(job).is_none());

    let Ok(mut done) = decision(Stand::Done, BRIEF, vec![]) else {
        panic!()
    };
    done.reply.plan = PlanChange::Clear;
    assert_eq!(spoken(&look(&mut s, next, Ok(done))), BRIEF);
    assert_eq!(s.plan, None);
}

#[test]
fn work_an_agent_cannot_do_now_goes_to_another_one_and_is_not_tried_again() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "화면");
    begins(&mut s, job, "/w/1");
    let out = fails(&mut s, job, Cure::Later, "사용량을 다 썼어요.");
    let handed = decision(Stand::GoingOn, ON_IT, vec![take_over(Agent::Codex, job)]);
    let out = decided(&mut s, &out, handed);
    assert!(!out.iter().any(|e| matches!(e, Effect::Wait { .. })));
    assert_eq!(s.job(job).unwrap().phase, Phase::Failed);
    assert_eq!(s.jobs.last().unwrap().agent, Agent::Codex);

    // With everything done before the usage ran out there is nothing to wait for.
    let job = start(&mut s, Agent::ClaudeCode, "글꼴");
    let out = fails(&mut s, job, Cure::Later, "사용량을 다 썼어요.");
    decided(&mut s, &out, decision(Stand::Done, BRIEF, vec![]));
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
}

#[test]
fn only_an_ended_job_of_the_same_project_can_be_taken_over() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "화면");
    let refuses = |s: &mut State, why: &str, action: Action| {
        let jobs = s.jobs.len();
        step(s, Input::Typed("코덱스로 넘겨".into()));
        let out = step(s, reply(vec![action]));
        assert!(spoken(&out).contains(why), "{out:?}");
        assert_eq!(s.jobs.len(), jobs);
    };
    refuses(&mut s, "아직 일하고", take_over(Agent::Codex, job));
    finish(&mut s, job);
    refuses(&mut s, "작업 폴더를", take_over(Agent::Codex, job));
    refuses(&mut s, "찾지 못했", take_over(Agent::Codex, JobId(99)));
    begins(&mut s, job, "/w/1");
    let mut other = take_over(Agent::Codex, job);
    if let Action::Start { project, .. } = &mut other {
        *project = "/p/blog".into();
    }
    refuses(&mut s, "같은 프로젝트", other);
    step(&mut s, Input::Typed("코덱스로 넘겨".into()));
    step(&mut s, reply(vec![take_over(Agent::Codex, job)]));
    assert_eq!(s.jobs.last().unwrap().after.as_ref().unwrap().job, job);
}

#[test]
fn nothing_is_ever_allowed_without_a_word_from_the_user() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "화면");
    let other = start(&mut s, Agent::Codex, "글꼴");
    let out_of = |s: &mut State, job, id: &str| {
        let approval = Approval {
            id: ApprovalId(id.into()),
            reason: None,
            detail: "git push --force".into(),
        };
        step(s, Input::Agent(job, AgentEvent::Asked(approval)))
    };
    let out = out_of(&mut s, job, "1");
    assert_eq!(spoken(&out), "", "rie looks at it first");
    let yes = Action::Answer { job, allow: true };
    let out = decided(&mut s, &out, decision(Stand::GoingOn, "했어요.", vec![yes]));
    assert_eq!(answers(&out), []);
    assert!(spoken(&out).contains("허락을 기다려요"));
    let first = ApprovalId("1".into());
    assert!(s.is_pending(job, &first));

    // Neither is a request of another job touched, not even with a no.
    let out = out_of(&mut s, other, "2");
    let no = Action::Answer { job, allow: false };
    let out = decided(&mut s, &out, decision(Stand::GoingOn, "했어요.", vec![no]));
    assert_eq!(answers(&out), []);

    // What is left to the user is always said aloud, whatever the brain calls it.
    let out = out_of(&mut s, job, "3");
    let why = "원격 저장소를 덮어쓰려고 해요. 허락할까요?";
    let out = decided(&mut s, &out, decision(Stand::GoingOn, why, vec![]));
    assert_eq!(spoken(&out), why);
}

#[test]
fn rie_refuses_what_does_not_serve_the_goal_and_says_what_to_do_instead() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "화면");
    let approval = Approval {
        id: ApprovalId("1".into()),
        reason: None,
        detail: "rm -rf ~".into(),
    };
    let out = step(&mut s, Input::Agent(job, AgentEvent::Asked(approval)));
    let text = "빌드 폴더만 지워 주세요.".to_owned();
    let actions = vec![
        Action::Answer { job, allow: false },
        Action::Tell {
            job,
            text: text.clone(),
        },
    ];
    let out = decided(&mut s, &out, decision(Stand::GoingOn, "막았어요.", actions));
    assert_eq!(answers(&out), [(&ApprovalId("1".into()), false)]);
    assert_eq!(told(&out), [(job, text)]);
    assert_eq!((spoken(&out).as_str(), last_line(&s)), ("", "막았어요."));
    assert_eq!(s.left_alone(), 8);
}

#[test]
fn the_user_goes_first_and_what_happened_is_looked_at_again_with_their_words() {
    let mut s = State::default();
    let a = start(&mut s, Agent::ClaudeCode, "화면");
    let b = start(&mut s, Agent::Codex, "글꼴");
    let early = step(&mut s, Input::Agent(a, AgentEvent::Finished));
    assert!(asked(&early).is_some());
    let more = step(&mut s, Input::Agent(b, AgentEvent::Finished));
    assert_eq!(asked(&more), None, "one after the other");

    let out = step(&mut s, Input::Typed("색은 파랑으로".into()));
    assert!(out.iter().any(|e| matches!(e, Effect::AskBrain(_))));
    assert_eq!(
        decided(&mut s, &early, go_on(a)),
        [],
        "it did not know that"
    );
    let out = step(&mut s, reply(vec![]));
    let out = decided(&mut s, &out, go_on(a));
    assert_eq!(told(&out).len(), 1);
    let out = decided(&mut s, &out, decision(Stand::Done, BRIEF, vec![]));
    assert_eq!(asked(&out), None);
    assert_eq!(s.job(b).unwrap().phase, Phase::Done);
}

#[test]
fn a_request_the_user_answered_in_the_meantime_does_not_hold_up_the_next_decision() {
    let mut s = State::default();
    let a = start(&mut s, Agent::ClaudeCode, "화면");
    let b = start(&mut s, Agent::Codex, "글꼴");
    let approval = ask(&mut s, a, "1");
    let out = step(&mut s, Input::Agent(b, AgentEvent::Finished));
    assert_eq!(asked(&out), None);
    let press = Input::Pressed {
        job: a,
        approval,
        allow: true,
    };
    let out = step(&mut s, press);
    decided(&mut s, &out, decision(Stand::Done, BRIEF, vec![]));
    assert_eq!(s.job(b).unwrap().phase, Phase::Done);
}

#[test]
fn work_that_stands_still_is_never_passed_over_in_silence() {
    let mut s = State::default();
    let a = start(&mut s, Agent::ClaudeCode, "화면");
    let b = start(&mut s, Agent::Codex, "글꼴");
    let waits = || decision(Stand::GoingOn, "글꼴을 기다려요.", vec![]);
    assert_eq!(spoken(&look(&mut s, a, waits())), "");
    assert_eq!(spoken(&look(&mut s, b, waits())), "글꼴을 기다려요.");
}

#[test]
fn rie_does_not_start_again_what_the_user_stopped() {
    let mut s = State::default();
    let stopped = start(&mut s, Agent::ClaudeCode, "화면");
    begins(&mut s, stopped, "/w/1");
    step(&mut s, Input::Stop(stopped));
    for action in [
        Action::Tell {
            job: stopped,
            text: "계속".into(),
        },
        take_over(Agent::Codex, stopped),
        Action::Clear { job: stopped },
    ] {
        let job = start(&mut s, Agent::Codex, "글꼴");
        let jobs = s.jobs.len();
        let out = look(&mut s, job, decision(Stand::GoingOn, ON_IT, vec![action]));
        assert_eq!((told(&out), s.jobs.len()), (vec![], jobs));
        assert_eq!(s.job(stopped).unwrap().phase, Phase::Stopped);
    }
}

#[test]
fn words_that_only_start_a_job_again_correct_nothing() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "화면");
    let out = fails(&mut s, job, Cure::Afresh, "대화를 찾지 못했어요.");
    assert_eq!((told(&out).len(), spoken(&out)), (1, String::new()));
    assert!(!finish(&mut s, job).contains(&Effect::Reflect(job)));
}
