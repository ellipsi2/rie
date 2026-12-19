//! Whole jobs, with real child processes and real Git repositories. `fake/main.rs` plays
//! the agents.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rie_agents::{Config, Runner, Source};
use rie_core::{
    Agent, AgentEvent, Approval, ApprovalId, Body, Care, Cure, Deed, Halt, Input, Job, JobId,
    Message, MessageId, Phase, Report, Speaker,
};
use tempfile::TempDir;

/// The project as it is now.
const NOW: Source = Source::Project { carry: true };
const ALL: [Agent; 3] = [Agent::ClaudeCode, Agent::Codex, Agent::Antigravity];

struct Office {
    dir: TempDir,
    runner: Option<Runner>,
    events: Receiver<(JobId, AgentEvent)>,
}

impl Office {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        for name in ["claude", "codex", "agy"] {
            install(&program(dir.path(), name));
        }
        let (runner, events) = open(dir.path());
        Self {
            dir,
            runner: Some(runner),
            events,
        }
    }

    /// As when the app is closed and opened again.
    fn reopen(&mut self) {
        self.runner = None;
        let (runner, events) = open(self.dir.path());
        (self.runner, self.events) = (Some(runner), events);
    }

    fn runner(&self) -> &Runner {
        self.runner.as_ref().unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        dunce::canonicalize(self.dir.path()).unwrap().join(name)
    }

    /// A repository with one commit that holds `a.txt`.
    fn repository(&self) -> PathBuf {
        let path = self.path("project");
        fs::create_dir(&path).unwrap();
        git(&path, &["init", "--quiet", "--initial-branch=main"]);
        git(&path, &["config", "user.name", "Test"]);
        git(&path, &["config", "user.email", "test@example.com"]);
        // Git for Windows is mostly set up to change how lines end.
        git(&path, &["config", "core.autocrlf", "false"]);
        fs::write(path.join("a.txt"), "old\n").unwrap();
        git(&path, &["add", "."]);
        git(&path, &["commit", "--quiet", "-m", "first"]);
        path
    }

    fn start(&self, id: u64, agent: Agent, project: &Path, prompt: &str) -> Job {
        let (title, prompt) = ("Fix 로그인".to_owned(), prompt.to_owned());
        let job = job(id, agent, project, &title, &prompt);
        self.runner()
            .start(job.id, agent, project.into(), title, prompt, NOW);
        job
    }

    fn next(&self) -> (JobId, AgentEvent) {
        self.events
            .recv_timeout(Duration::from_secs(10))
            .expect("nothing happened")
    }

    /// Follows one job to the end of its turn.
    fn finish(&self, job: &mut Job) -> Vec<AgentEvent> {
        let mut seen = Vec::new();
        loop {
            let (id, event) = self.next();
            assert_eq!(id, job.id);
            if let AgentEvent::Started { session, workdir } = event {
                job.session = session.or(job.session.take());
                job.workdir = Some(workdir);
                continue;
            }
            let over = matches!(event, AgentEvent::Finished | AgentEvent::Failed(_));
            // Steps have a test of their own.
            if !matches!(event, AgentEvent::Began(..) | AgentEvent::Over(..)) {
                seen.push(event);
            }
            if over {
                return seen;
            }
        }
    }

    fn until_asked(&self, job: &mut Job) -> Approval {
        loop {
            match self.next().1 {
                AgentEvent::Started { session, workdir } => {
                    job.session = session.or(job.session.take());
                    job.workdir = Some(workdir);
                }
                AgentEvent::Asked(approval) => return approval,
                other => panic!("{other:?}"),
            }
        }
    }

    fn until_said(&self, job: &mut Job) -> String {
        loop {
            match self.next().1 {
                AgentEvent::Started { session, workdir } => {
                    job.session = session.or(job.session.take());
                    job.workdir = Some(workdir);
                }
                AgentEvent::Said(text) => return text,
                other => panic!("{other:?}"),
            }
        }
    }

    fn quiet(&self) {
        let more = self.events.recv_timeout(Duration::from_millis(200));
        assert!(more.is_err(), "{more:?}");
    }

    fn answer(&self, job: &Job, id: &ApprovalId, allow: bool) {
        self.runner().answer(job.id, id.clone(), allow);
    }

    /// What the programs were sent so far.
    fn heard(&self) -> String {
        fs::read_to_string(self.path("heard.jsonl")).unwrap_or_default()
    }

    /// Whether any request was ever allowed, in the words of any of the tools.
    fn heard_yes(&self) -> bool {
        let heard = self.heard();
        let words = [
            r#""behavior":"allow""#,
            r#""decision":"accept""#,
            r#""optionId":"once""#,
            r#""optionId":"always""#,
        ];
        words.iter().any(|yes| heard.contains(yes))
    }
}

/// Where the fake agent stands that plays `name`.
fn program(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

#[cfg(unix)]
fn install(program: &Path) {
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fake-agent"), program).unwrap();
}

#[cfg(windows)]
fn install(program: &Path) {
    fs::copy(env!("CARGO_BIN_EXE_fake-agent"), program).unwrap();
}

fn open(dir: &Path) -> (Runner, Receiver<(JobId, AgentEvent)>) {
    let (tell, events) = mpsc::channel();
    let tell = Mutex::new(tell);
    let report: Report = Arc::new(move |input| match input {
        Input::Agent(job, event) => drop(tell.lock().unwrap().send((job, event))),
        other => panic!("{other:?}"),
    });
    let config = Config {
        data_dir: dir.join("data"),
        claude: program(dir, "claude"),
        codex: program(dir, "codex"),
        agy: program(dir, "agy"),
    };
    (Runner::new(config, report), events)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

#[cfg(windows)]
fn alive(pid: &str) -> bool {
    let listed = Command::new("tasklist")
        .args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    let status = Command::new("kill")
        .args(["-0", pid])
        .output()
        .unwrap()
        .status;
    status.success()
}

fn eventually(what: &str, is_so: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !is_so() {
        assert!(Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn said(text: &str) -> AgentEvent {
    AgentEvent::Said(text.into())
}

fn job(id: u64, agent: Agent, project: &Path, title: &str, prompt: &str) -> Job {
    Job {
        id: JobId(id),
        agent,
        title: title.into(),
        project: project.into(),
        workdir: None,
        after: None,
        session: None,
        phase: Phase::Working,
        asks: Vec::new(),
        log: vec![Message {
            id: MessageId(0),
            from: Speaker::Rie,
            time: "00:00".into(),
            body: Body::Text(prompt.into()),
        }],
        doing: Vec::new(),
        care: Care::default(),
    }
}

#[test]
fn a_job_reports_what_it_says_and_changes_in_a_worktree_of_its_own() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(
            7,
            agent,
            &project,
            "say 시작할게요\nwrite a.txt new\nsay 끝",
        );
        let seen = office.finish(&mut job);
        let [first, AgentEvent::Changed(change), last, end] = &seen[..] else {
            panic!("{seen:?}")
        };
        assert_eq!([first, last], [&said("시작할게요"), &said("끝")]);
        assert_eq!(*end, AgentEvent::Finished);
        assert!(change.path.ends_with("a.txt"));
        assert_eq!(change.lines, ["-old", "+new"]);

        let workdir = job.workdir.unwrap();
        assert!(workdir.starts_with(office.path("data/worktrees")));
        assert_eq!(git(&workdir, &["branch", "--show-current"]), "rie/fix-7");
        assert_eq!(fs::read_to_string(workdir.join("a.txt")).unwrap(), "new\n");
        assert_eq!(git(&project, &["status", "--porcelain"]), "");
    }
}

#[test]
fn a_command_is_told_while_it_runs_and_when_it_is_over() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let wait = "while [ ! -e go ]; do sleep 0.05; done";
        let mut job = office.start(1, agent, &project, &format!("run {wait}"));
        let step = loop {
            match office.next().1 {
                AgentEvent::Started { workdir, .. } => job.workdir = Some(workdir),
                AgentEvent::Began(step, work) => {
                    assert_eq!((work.deed, &*work.what), (Deed::Run, wait));
                    break step;
                }
                other => panic!("{other:?}"),
            }
        };
        office.quiet();
        fs::write(job.workdir.unwrap().join("go"), "").unwrap();
        assert_eq!(office.next().1, AgentEvent::Over(step, true));
        assert_eq!(office.next().1, AgentEvent::Finished);
    }
}

#[test]
fn two_jobs_in_one_repository_do_not_see_each_other() {
    let office = Office::new();
    let project = office.repository();
    let mut jobs = [
        office.start(1, Agent::ClaudeCode, &project, "write one.txt 1"),
        office.start(2, Agent::Codex, &project, "write two.txt 2"),
    ];
    let mut working = 2;
    while working > 0 {
        let (id, event) = office.next();
        match event {
            AgentEvent::Started { workdir, .. } => jobs[id.0 as usize - 1].workdir = Some(workdir),
            AgentEvent::Finished => working -= 1,
            AgentEvent::Changed(_) | AgentEvent::Began(..) | AgentEvent::Over(..) => {}
            other => panic!("{other:?}"),
        }
    }
    let [one, two] = jobs.map(|job| job.workdir.unwrap());
    assert!(one.join("one.txt").exists() && !one.join("two.txt").exists());
    assert!(two.join("two.txt").exists() && !two.join("one.txt").exists());
    assert!(!project.join("one.txt").exists() && !project.join("two.txt").exists());
}

#[test]
fn a_command_runs_only_after_a_yes_to_that_very_request() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "ask touch first\nask touch second");
        let first = office.until_asked(&mut job);
        assert_eq!(first.detail, "touch first");
        let workdir = job.workdir.clone().unwrap();

        // None of these is a yes to it.
        office.answer(&job, &ApprovalId("1".into()), true);
        office.runner().answer(JobId(2), first.id.clone(), true);
        office.quiet();
        assert!(!workdir.join("first").exists());
        assert!(!office.heard_yes());

        office.answer(&job, &first.id, true);
        assert_eq!(office.until_said(&mut job), "allowed");
        assert!(workdir.join("first").exists());
        assert!(office.heard_yes());

        let second = office.until_asked(&mut job);
        assert_eq!(second.detail, "touch second");
        // Pressing the old button again does nothing for the new request.
        office.answer(&job, &first.id, true);
        office.quiet();
        office.answer(&job, &second.id, false);
        assert_eq!(
            office.finish(&mut job),
            [said("refused"), AgentEvent::Finished]
        );
        assert!(!workdir.join("second").exists());
    }
}

#[test]
fn a_withdrawn_request_can_no_longer_be_allowed() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "take-back touch x\nhang");
        let approval = office.until_asked(&mut job);
        assert_eq!(office.next().1, AgentEvent::AskGone(approval.id.clone()));
        office.answer(&job, &approval.id, true);
        office.quiet();
        assert!(!office.heard_yes());
    }
}

#[test]
fn a_yes_never_passes_to_a_request_that_took_over_the_number() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "leave touch x\nagain touch y");
        let old = office.until_asked(&mut job);
        assert_eq!(office.next().1, AgentEvent::AskGone(old.id.clone()));
        let new = office.until_asked(&mut job);
        assert_eq!(new.detail, "touch y");
        office.answer(&job, &old.id, true);
        office.quiet();
        assert!(!office.heard_yes());
        office.answer(&job, &new.id, true);
        assert_eq!(office.until_said(&mut job), "allowed");
    }
}

#[test]
fn stopping_refuses_what_is_asked_and_the_job_can_go_on_later() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "pid\nask touch x");
        let pid = office.until_said(&mut job);
        office.until_asked(&mut job);
        office.runner().stop(job.id);
        eventually("the program exits", || !alive(&pid));
        office.quiet();
        assert!(!job.workdir.as_ref().unwrap().join("x").exists());
        assert!(!office.heard_yes());

        office.runner().tell(&job, "recall".into(), NOW);
        let seen = office.finish(&mut job);
        assert_eq!(
            seen,
            [said("pid\nask touch x\nrecall"), AgentEvent::Finished]
        );
    }
}

#[test]
fn an_agent_that_will_not_stop_is_ended_with_its_helpers() {
    let office = Office::new();
    let project = office.repository();
    let mut job = office.start(1, Agent::Codex, &project, "pid\nhelper\nstubborn");
    let (pid, helper) = (office.until_said(&mut job), office.until_said(&mut job));
    assert!(alive(&pid) && alive(&helper));
    office.runner().stop(job.id);
    eventually("both exit", || !alive(&pid) && !alive(&helper));
    office.quiet();
}

#[test]
fn more_can_be_said_while_it_works() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "ask true");
        let approval = office.until_asked(&mut job);
        office.runner().tell(&job, "say 하나 더".into(), NOW);
        office.answer(&job, &approval.id, true);
        let seen = office.finish(&mut job);
        assert_eq!(
            seen,
            [said("allowed"), said("하나 더"), AgentEvent::Finished]
        );
        office.quiet();
    }
}

#[test]
fn a_crash_fails_the_job_and_it_can_go_on_from_there() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "say 시작\nwrite b.txt b\ncrash");
        let seen = office.finish(&mut job);
        let failed = AgentEvent::Failed(format!("{}가 갑자기 꺼졌어요.", agent.name()).into());
        assert_eq!(*seen.last().unwrap(), failed);

        office.runner().tell(&job, "recall".into(), NOW);
        let seen = office.finish(&mut job);
        assert_eq!(
            seen[0],
            said("say 시작\nwrite b.txt b\ncrash\nrecall"),
            "{agent:?}"
        );
        assert!(job.workdir.unwrap().join("b.txt").exists());
    }
}

#[test]
fn a_job_goes_on_after_the_app_was_closed() {
    for agent in ALL {
        let mut office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "pid");
        let pid = office.until_said(&mut job);
        assert_eq!(office.finish(&mut job), [AgentEvent::Finished]);
        office.reopen();
        assert!(!alive(&pid), "closing the app ends the agents");

        let before = job.clone();
        office.runner().tell(&job, "recall".into(), NOW);
        assert_eq!(office.finish(&mut job)[0], said("pid\nrecall"));
        assert_eq!(job, before, "same session and folder");
    }
}

#[test]
fn closing_the_app_is_never_a_yes() {
    for agent in ALL {
        let mut office = Office::new();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "pid\nask touch x");
        let pid = office.until_said(&mut job);
        office.until_asked(&mut job);
        office.reopen();
        assert!(!alive(&pid));
        assert!(!office.heard_yes());
        assert!(!job.workdir.unwrap().join("x").exists());
    }
}

#[test]
fn a_session_that_is_gone_is_said_plainly() {
    for agent in ALL {
        let office = Office::new();
        let project = office.repository();
        let mut job = job(1, agent, &project, "", "");
        job.workdir = Some(project.clone());
        job.session = Some("never-was".into());
        office.runner().tell(&job, "say x".into(), NOW);
        let seen = office.finish(&mut job);
        let [AgentEvent::Failed(halt)] = &seen[..] else {
            panic!("{seen:?}")
        };
        assert!(halt.why.contains("이어"), "{halt:?}");
        assert_eq!(halt.cure, Cure::Afresh);

        // The next word starts a new session with all the job was told.
        job.session = None;
        job.log[0].body = Body::Text("say 처음".into());
        office.runner().tell(&job, "say 다시".into(), NOW);
        let seen = office.finish(&mut job);
        assert_eq!(seen, [said("처음"), said("다시"), AgentEvent::Finished]);
    }
}

#[test]
fn being_signed_out_is_said_plainly() {
    for agent in ALL {
        let office = Office::new();
        fs::write(office.path("signed-out"), "").unwrap();
        let project = office.repository();
        let mut job = office.start(1, agent, &project, "pid");
        let seen = office.finish(&mut job);
        let Some(AgentEvent::Failed(Halt { why, cure })) = seen.last() else {
            panic!("{seen:?}")
        };
        assert!(
            why.contains(agent.name()) && why.contains("로그인"),
            "{why}"
        );
        assert_eq!(*cure, Cure::Later);

        // Signed in again, it goes on when it is told to, without starting the app again.
        fs::remove_file(office.path("signed-out")).unwrap();
        office.runner().tell(&job, "say 이어서".into(), NOW);
        assert!(
            office
                .finish(&mut job)
                .ends_with(&[said("이어서"), AgentEvent::Finished])
        );
    }
}

/// How the job "스크립팅 계획 진행" stopped on 2026-12-16 at 12:56 and 17:31.
#[test]
fn commands_left_unchecked_by_auto_mode_stop_the_turn_and_not_the_session() {
    let office = Office::new();
    let project = office.repository();
    let prompt = "pid\nsay 3단계까지 마쳤고 4단계는 일부만 됐습니다.\nunchecked";
    let mut job = office.start(1, Agent::ClaudeCode, &project, prompt);
    let seen = office.finish(&mut job);
    let [pid, _, AgentEvent::Said(notice), AgentEvent::Failed(halt)] = &seen[..] else {
        panic!("{seen:?}")
    };
    assert!(notice.contains("[auto_mode_unchecked]"));
    assert!(halt.why.contains("자동 모드") && halt.cure == Cure::Look);

    office
        .runner()
        .tell(&job, "pid\nsay 4단계도 마쳤습니다.".into(), NOW);
    let seen = office.finish(&mut job);
    let after = [
        pid.clone(),
        said("4단계도 마쳤습니다."),
        AgentEvent::Finished,
    ];
    assert_eq!(seen, after, "the same program goes on");
}

#[test]
fn a_tool_that_is_not_installed_is_said_plainly() {
    let office = Office::new();
    let project = office.repository();
    fs::remove_file(program(&office.path(""), "codex")).unwrap();
    let mut job = office.start(1, Agent::Codex, &project, "say x");
    let seen = office.finish(&mut job);
    assert!(matches!(&seen[..], [AgentEvent::Failed(halt)] if halt.why.contains("찾지 못했어요")));
}

#[test]
fn forgetting_removes_a_clean_worktree_and_keeps_its_branch() {
    let office = Office::new();
    let project = office.repository();
    let prompt = "pid\nwrite b.txt b\nask git add . && git commit -qm second";
    let mut job = office.start(1, Agent::ClaudeCode, &project, prompt);
    let pid = office.until_said(&mut job);
    assert!(matches!(office.next().1, AgentEvent::Began(..)));
    assert!(matches!(office.next().1, AgentEvent::Changed(_)));
    assert!(matches!(office.next().1, AgentEvent::Over(..)));
    let approval = office.until_asked(&mut job);
    office.answer(&job, &approval.id, true);
    office.finish(&mut job);
    let workdir = job.workdir.clone().unwrap();
    office.runner().forget(job);
    eventually("the worktree goes", || !workdir.exists());
    assert!(!alive(&pid));
    assert_eq!(git(&project, &["show", "rie/fix-1:b.txt"]), "b");
    assert_eq!(git(&project, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn forgetting_keeps_a_worktree_with_work_that_is_nowhere_else() {
    let mut office = Office::new();
    let project = office.repository();
    // A setting that hides new files from Git's own check.
    git(&project, &["config", "status.showUntrackedFiles", "no"]);
    let mut job = office.start(1, Agent::Codex, &project, "write new.txt 1");
    office.finish(&mut job);
    let workdir = job.workdir.clone().unwrap();
    office.runner().forget(job);
    office.reopen();
    assert_eq!(fs::read_to_string(workdir.join("new.txt")).unwrap(), "1\n");

    let prompt = "ask git checkout -q --detach && git commit -q --allow-empty -m lost";
    let mut job = office.start(2, Agent::Codex, &project, prompt);
    let approval = office.until_asked(&mut job);
    office.answer(&job, &approval.id, true);
    office.finish(&mut job);
    let workdir = job.workdir.clone().unwrap();
    office.runner().forget(job);
    office.reopen();
    assert_eq!(git(&workdir, &["log", "-1", "--format=%s"]), "lost");
}

#[test]
fn forgetting_after_a_restart_still_tidies_up() {
    let mut office = Office::new();
    let project = office.repository();
    let mut job = office.start(1, Agent::Antigravity, &project, "say x");
    office.finish(&mut job);
    office.reopen();
    let workdir = job.workdir.clone().unwrap();
    office.runner().forget(job);
    eventually("the worktree goes", || !workdir.exists());
}

#[test]
fn a_project_outside_git_is_worked_on_in_place() {
    let office = Office::new();
    let project = office.path("notes");
    fs::create_dir(&project).unwrap();
    let mut job = office.start(1, Agent::ClaudeCode, &project, "write a.txt 1");
    office.finish(&mut job);
    assert_eq!(job.workdir.as_ref(), Some(&project));
    office.runner().forget(job);
    drop(office.runner);
    assert!(project.join("a.txt").exists());
}

#[test]
fn a_folder_inside_a_repository_is_the_same_folder_in_the_worktree() {
    let office = Office::new();
    let project = office.repository();
    fs::create_dir(project.join("app")).unwrap();
    fs::write(project.join("app/b.txt"), "b\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "--quiet", "-m", "app"]);
    let mut job = office.start(1, Agent::Codex, &project.join("app"), "say x");
    office.finish(&mut job);
    let workdir = job.workdir.clone().unwrap();
    assert!(workdir.starts_with(office.path("data/worktrees")) && workdir.join("b.txt").exists());
    office.runner().forget(job);
    eventually("the worktree goes", || !workdir.exists());
}

#[test]
fn without_a_worktree_the_agent_never_starts() {
    let office = Office::new();
    let empty = office.path("empty");
    fs::create_dir(&empty).unwrap();
    git(&empty, &["init", "--quiet"]);
    let broken = office.path("broken");
    fs::create_dir(&broken).unwrap();
    fs::write(broken.join(".git"), "gitdir: /nowhere\n").unwrap();
    let full = office.repository();
    fs::create_dir(office.path("data")).unwrap();
    fs::write(office.path("data/worktrees"), "in the way").unwrap();
    for (id, project) in [empty, broken, full, office.path("missing")]
        .iter()
        .enumerate()
    {
        let mut job = office.start(id as u64, Agent::ClaudeCode, project, "write a.txt 1");
        let seen = office.finish(&mut job);
        assert!(matches!(&seen[..], [AgentEvent::Failed(_)]), "{seen:?}");
        assert_eq!(job.workdir, None);
    }
    assert_eq!(office.heard(), "");
}

#[test]
fn a_job_without_a_folder_yet_starts_over_with_all_it_was_told() {
    let office = Office::new();
    let project = office.repository();
    let mut job = job(1, Agent::Codex, &project, "", "say 처음");
    let more = Message {
        body: Body::Text("say 다시".into()),
        ..job.log[0].clone()
    };
    job.log.push(more);
    office.runner().tell(&job, "say 다시".into(), NOW);
    let seen = office.finish(&mut job);
    assert_eq!(seen, [said("처음"), said("다시"), AgentEvent::Finished]);
    assert!(job.workdir.is_some() && job.session.is_some());
}

#[test]
fn nothing_keeps_the_caller_waiting() {
    let mut office = Office::new();
    let project = office.repository();
    let begun = Instant::now();
    let job = office.start(1, Agent::Codex, &project, "stubborn");
    office.runner().tell(&job, "say x".into(), NOW);
    office.runner().stop(job.id);
    office.runner().tell(&job, "stubborn".into(), NOW);
    office.runner().forget(job);
    assert!(begun.elapsed() < Duration::from_millis(100));
    let begun = Instant::now();
    office.runner = None;
    assert!(begun.elapsed() < Duration::from_secs(4));
}

#[test]
fn changes_reach_the_job_where_git_changes_how_lines_end() {
    let office = Office::new();
    let project = office.repository();
    // How Git for Windows is usually set up.
    git(&project, &["config", "core.autocrlf", "true"]);
    fs::write(project.join("b.txt"), "one\r\ntwo\r\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "--quiet", "-m", "second"]);
    fs::write(project.join("b.txt"), "one\r\nthree\r\n").unwrap();

    let mut job = office.start(1, Agent::Codex, &project, "say x");
    office.finish(&mut job);
    let there = job.workdir.clone().unwrap();
    assert_eq!(fs::read(there.join("b.txt")).unwrap(), b"one\r\nthree\r\n");
    let changed = git(&there, &["diff", "--name-only"]);
    assert_eq!(changed.trim(), "b.txt");
}

#[test]
fn a_job_starts_with_what_is_not_committed_yet_unless_it_is_left_behind() {
    for carry in [true, false] {
        let office = Office::new();
        let project = office.repository();
        fs::write(project.join("gone.txt"), "x").unwrap();
        fs::write(project.join("bytes"), [0, 159, 146, 150, 0]).unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "--quiet", "-m", "second"]);
        // Settings that change how a patch looks must not matter.
        git(&project, &["config", "diff.noprefix", "true"]);
        git(&project, &["config", "color.diff", "always"]);
        fs::write(project.join("a.txt"), "staged\n").unwrap();
        git(&project, &["add", "a.txt"]);
        fs::write(project.join("a.txt"), "changed\n").unwrap();
        fs::write(project.join("bytes"), [1, 159, 0, 150]).unwrap();
        fs::remove_file(project.join("gone.txt")).unwrap();
        fs::create_dir(project.join("새 폴더")).unwrap();
        fs::write(project.join("새 폴더/new file.txt"), "new").unwrap();
        fs::write(project.join(".gitignore"), "secret\n").unwrap();
        fs::write(project.join("secret"), "key").unwrap();
        let before = git(&project, &["status", "--porcelain"]);

        let (title, prompt) = ("Fix".to_owned(), "say x".to_owned());
        let mut job = job(1, Agent::Codex, &project, &title, &prompt);
        let runner = office.runner();
        let source = Source::Project { carry };
        runner.start(job.id, job.agent, project.clone(), title, prompt, source);
        office.finish(&mut job);
        let there = job.workdir.clone().unwrap();

        let read = |name: &str| fs::read(there.join(name)).ok();
        if carry {
            assert_eq!(read("a.txt").unwrap(), b"changed\n");
            assert_eq!(read("bytes").unwrap(), [1, 159, 0, 150]);
            assert_eq!(read("gone.txt"), None);
            assert_eq!(read("새 폴더/new file.txt").unwrap(), b"new");
        } else {
            assert_eq!(read("a.txt").unwrap(), b"old\n");
            assert!(read("gone.txt").is_some() && read("새 폴더/new file.txt").is_none());
        }
        assert_eq!(read("secret"), None, "ignored files stay");
        assert_eq!(git(&project, &["status", "--porcelain"]), before);
    }
}

#[test]
fn a_job_that_takes_over_begins_with_all_that_is_in_the_folder_of_the_other() {
    for inside in ["", "app"] {
        let office = Office::new();
        let top = office.repository();
        fs::create_dir(top.join("app")).unwrap();
        fs::write(top.join("app/b.txt"), "b\n").unwrap();
        git(&top, &["add", "."]);
        git(&top, &["commit", "--quiet", "-m", "app"]);
        let project = top.join(inside);
        let commit = "run git add . && git commit -q -m step";
        let prompt = format!("write kept.txt 1\n{commit}\nwrite kept.txt 2\nwrite new.txt 3");
        let mut first = office.start(1, Agent::Codex, &project, &prompt);
        office.finish(&mut first);
        let base = first.workdir.clone().unwrap();
        let step = git(&base, &["rev-parse", "HEAD"]);
        assert_ne!(step, git(&top, &["rev-parse", "HEAD"]));
        let before = git(&base, &["status", "--porcelain"]);
        // The project went on in the meantime, which is nothing the next job knows of.
        fs::write(top.join("a.txt"), "later\n").unwrap();

        let (title, prompt) = ("Next".to_owned(), "write more.txt 4".to_owned());
        let mut next = job(2, Agent::ClaudeCode, &project, &title, &prompt);
        let source = Source::Folder(base.clone());
        let (id, agent) = (next.id, next.agent);
        let runner = office.runner();
        runner.start(id, agent, project.clone(), title, prompt, source);
        assert_eq!(office.finish(&mut next).last(), Some(&AgentEvent::Finished));
        let there = next.workdir.clone().unwrap();
        assert!(there != base && there.ends_with(inside));
        assert_eq!(git(&there, &["rev-parse", "HEAD"]), step);
        let read = |name: &str| fs::read_to_string(there.join(name)).unwrap();
        assert_eq!(
            (read("kept.txt"), read("new.txt")),
            ("2\n".into(), "3\n".into())
        );
        let its_top = PathBuf::from(git(&there, &["rev-parse", "--show-toplevel"]));
        assert_eq!(fs::read_to_string(its_top.join("a.txt")).unwrap(), "old\n");
        // Each goes its own way from here.
        assert!(!base.join("more.txt").exists());
        assert_eq!(git(&base, &["status", "--porcelain"]), before);
        assert_eq!(git(&top, &["worktree", "list"]).lines().count(), 3);
    }
}

#[test]
fn a_job_never_takes_over_from_a_folder_that_is_gone() {
    let office = Office::new();
    let project = office.repository();
    let (title, prompt) = ("Next".to_owned(), "say x".to_owned());
    let mut next = job(2, Agent::Codex, &project, &title, &prompt);
    let source = Source::Folder(office.path("gone"));
    let runner = office.runner();
    runner.start(next.id, next.agent, project, title, prompt, source);
    let seen = office.finish(&mut next);
    let why = Halt::new(Cure::User, "이어받을 작업 폴더가 없어졌어요.");
    assert_eq!(seen, [AgentEvent::Failed(why)]);
    assert_eq!((next.workdir, office.heard()), (None, String::new()));
}

#[test]
fn only_a_tool_whose_program_is_there_counts_as_installed() {
    let office = Office::new();
    assert_eq!(office.runner().installed(), ALL);
    fs::remove_file(program(&office.path(""), "codex")).unwrap();
    let left = [Agent::ClaudeCode, Agent::Antigravity];
    assert_eq!(office.runner().installed(), left);
}
