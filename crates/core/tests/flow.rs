use rie_core::*;

const NOW: &str = "14:02";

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
    };
    step(
        s,
        Input::Replied(Reply {
            say: "맡겼어요.".into(),
            actions: vec![action],
        }),
    );
    s.jobs.last().unwrap().id
}

/// The brain looked at the last turn of `job` and came to `finding`.
fn look(s: &mut State, job: JobId, finding: Result<Finding, String>) -> Vec<Effect> {
    let out = s.update(Input::Agent(job, AgentEvent::Finished), NOW);
    examined(s, &out, finding)
}

fn examined(s: &mut State, out: &[Effect], finding: Result<Finding, String>) -> Vec<Effect> {
    let asked = out.iter().find_map(|e| match e {
        Effect::Examine { job, round } => Some((*job, *round)),
        _ => None,
    });
    let (job, round) = asked.unwrap_or_else(|| panic!("nobody looked: {out:?}"));
    let found = Input::Examined {
        job,
        round,
        finding,
    };
    s.update(found, NOW)
}

/// `job` ends its turn and is complete.
fn finish(s: &mut State, job: JobId) -> Vec<Effect> {
    look(s, job, Ok(Finding::Done))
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
    step(&mut off, Input::Tune(Knob::Carry, "off"));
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
    assert!(spoken(&out).contains("이어서 하게 했어요"));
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

fn go_on() -> Result<Finding, String> {
    Ok(Finding::GoOn {
        why: "4단계가 남았어요.".into(),
        next: "4단계부터 이어서 하게 했어요.".into(),
        text: "4단계를 해 주세요.".into(),
    })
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
    assert_eq!(shown.care.halt.as_deref(), Some(HALT));
    assert_eq!(shown.preview(), Job::CHECKING);

    let out = examined(&mut s, &out, go_on());
    assert_eq!(told(&out), [(job, "4단계를 해 주세요.".into())]);
    assert_eq!(
        spoken(&out),
        "계획 일이 멈췄어요. 4단계가 남았어요. 4단계부터 이어서 하게 했어요."
    );
    assert_eq!(s.job(job).unwrap().phase, Phase::Working);

    // Ending in order is not the same as being complete.
    works(&mut s, job);
    let out = look(&mut s, job, go_on());
    assert_eq!(told(&out).len(), 1);
    assert!(spoken(&out).starts_with("계획 일이 아직 다 끝나지 않았어요."));

    works(&mut s, job);
    let out = finish(&mut s, job);
    assert_eq!(spoken(&out), "계획 일이 끝났어요.");
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
    assert!(
        !out.contains(&Effect::Reflect(job)),
        "what rie said on its own is no correction by the user"
    );
}

#[test]
fn what_only_the_user_can_settle_is_asked_and_goes_on_at_their_word() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "계획");
    let finding = Finding::Ask {
        why: "색을 정해야 해요.".into(),
        need: "파랑과 초록 가운데 무엇으로 할까요?".into(),
    };
    let out = look(&mut s, job, Ok(finding));
    assert_eq!(told(&out), []);
    assert!(spoken(&out).ends_with("무엇으로 할까요?"));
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
        assert_eq!(examined(&mut s, &late, go_on()), []);
        assert_eq!(s.job(job).unwrap().phase, phase);
    }
}

#[test]
fn what_has_to_come_back_from_outside_is_tried_again_and_said_once() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "계획");
    step(&mut s, Input::Tune(Knob::Carry, "10"));
    let why = "Claude Code의 사용량을 다 썼어요.";
    let mut lines = None;
    for time in 0..30 {
        let out = fails(&mut s, job, Cure::Later, why);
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
    assert_eq!(
        told(&look(&mut s, job, go_on())).len(),
        1,
        "waiting is no try"
    );
}

#[test]
fn without_a_look_it_goes_on_more_slowly_each_time() {
    let mut s = State::default();
    let job = start(&mut s, Agent::ClaudeCode, "계획");
    for wait in [60, 300, 900, 900, 900] {
        let out = fails(&mut s, job, Cure::Look, HALT);
        let out = examined(&mut s, &out, Err("왜".into()));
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
    let out = look(&mut s, job, Err("한도를 다 썼어요.".into()));
    assert!(spoken(&out).contains("살펴보지 못했어요"));
    assert_eq!(s.job(job).unwrap().phase, Phase::Done);
}

#[test]
fn going_on_in_vain_or_past_the_set_number_ends_in_a_question() {
    let mut s = State::default();
    let job = start(&mut s, Agent::Codex, "계획");
    let mut goes = 0;
    loop {
        let out = fails(&mut s, job, Cure::Look, HALT);
        let out = examined(&mut s, &out, go_on());
        if told(&out).is_empty() {
            assert!(spoken(&out).contains("3번 이어서 하게 했는데도"));
            break;
        }
        goes += 1;
    }
    assert_eq!(goes, 3);

    tell(&mut s, job, "다른 방법으로");
    step(&mut s, Input::Tune(Knob::Carry, "10"));
    goes = 0;
    loop {
        works(&mut s, job);
        let out = look(&mut s, job, go_on());
        if told(&out).is_empty() {
            assert!(spoken(&out).contains("4단계가 남았어요.") && spoken(&out).contains("10번"));
            break;
        }
        goes += 1;
    }
    assert_eq!(goes, 10);
    assert_eq!(s.job(job).unwrap().phase, Phase::Failed);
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
    step(&mut s, Input::Tune(Knob::Carry, "off"));
    let out = fails(&mut s, job, Cure::Look, HALT);
    assert!(!out.iter().any(|e| matches!(e, Effect::Examine { .. })));
    let said = spoken(&out);
    assert!(said.contains(HALT) && said.contains("말해 주면"), "{said}");
    tell(&mut s, job, "이어서");
    let out = step(&mut s, Input::Agent(job, AgentEvent::Finished));
    assert_eq!(spoken(&out), "계획 일이 끝났어요.");
}
