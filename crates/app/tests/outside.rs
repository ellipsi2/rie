//! The whole way from what the user types to what an agent does in its folder and back. The
//! `claude` here is a shell script that plays both the brain and the agent; nothing real runs.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rie_app::{Hands, Outside, Settings};
use rie_core::*;
use rie_voice::{Ask, KeyStore, Microphone, Open, Parts, Playback, Sink, Speaker, Trouble};

const CLAUDE: &str = r##"#!/bin/sh
case "$*" in
*'"stands":{'*)
  case "$(cat)" in
  *'"happened":"request"'*) found='"stands":"needs_user","say":"허락할까요?"' ;;
  *) found='"stands":"done","say":"고쳤어요."' ;;
  esac
  printf '{"type":"result","structured_output":{%s,"plan":"keep","actions":[]}}\n' "$found"
  exit ;;
*'"evidence"'*)
  cat > /dev/null
  echo '{"type":"result","structured_output":{"lesson":{"cue":"고칠 때","lesson":"시험도 돌려 달라고 해요","evidence":"시험도 돌려"}}}'
  exit ;;
*--json-schema*)
  asked=$(cat)
  said=${asked##*<said>}
  id=$(printf '%s' "$asked" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$said" in
  *또*)
    ask=$(printf '%s' "$asked" | sed -n 's/.*"ask_for":"\([^"]*\)".*/\1/p')
    do="{\"do\":\"start\",\"agent\":\"claude_code\",\"project\":\"PROJECT\",\"title\":\"또\",\"prompt\":\"고쳐 줘. $ask\"}" ;;
  *시험*) do="{\"do\":\"tell\",\"job\":$id,\"text\":\"시험도 돌려 줘.\"}" ;;
  *고쳐*) do='{"do":"start","agent":"claude_code","project":"PROJECT","title":"로그인 고치기","prompt":"로그인을 고쳐 줘."}' ;;
  *응*) do="{\"do\":\"answer\",\"job\":$id,\"allow\":true}" ;;
  *아니*) do="{\"do\":\"answer\",\"job\":$id,\"allow\":false}" ;;
  *치워*) do="{\"do\":\"clear\",\"job\":$id}" ;;
  esac
  printf '{"type":"result","subtype":"success","is_error":false,"structured_output":{"say":"네.","actions":[%s]}}\n' "$do"
  exit ;;
esac
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
  *'"type":"control_request"'*)
    printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$id" ;;
  *'"type":"user"'*)
    echo '{"type":"system","subtype":"init","session_id":"s1"}'
    echo '{"type":"control_request","request_id":"1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"touch done"}}}' ;;
  *'"behavior":"allow"'*)
    touch done
    echo '{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"고쳤어요."}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"고쳤어요."}' ;;
  *'"behavior":"deny"'*)
    echo '{"type":"result","subtype":"success","is_error":false,"result":""}' ;;
  esac
done
"##;

struct Nothing;

impl KeyStore for Nothing {
    fn read(&self) -> Option<String> {
        None
    }
}

/// Refuses to open, and notes which microphone was asked for.
#[derive(Default)]
struct Deaf(Mutex<Vec<Option<String>>>);

impl Microphone for Deaf {
    fn list(&self) -> Microphones {
        Microphones::default()
    }

    fn open(&self, ask: &Ask, _: Sink) -> Result<Box<dyn Open>, Trouble> {
        self.0.lock().unwrap().push(ask.id.clone());
        Err(Trouble::NoMicrophone)
    }
}

impl Speaker for Nothing {
    fn open(&self, _: u32) -> Result<Box<dyn Playback>, Trouble> {
        Err(Trouble::NoSpeaker)
    }
}

/// Puts `script` where it can be run and returns what to run.
#[cfg(unix)]
fn install(program: &Path, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    fs::write(program, script).unwrap();
    fs::set_permissions(program, fs::Permissions::from_mode(0o755)).unwrap();
    program.into()
}

#[cfg(windows)]
fn install(program: &Path, script: &str) -> PathBuf {
    fs::write(program, script).unwrap();
    let runs_it = program.with_extension("exe");
    fs::copy(env!("CARGO_BIN_EXE_fake-tool"), &runs_it).unwrap();
    runs_it
}

struct World {
    state: State,
    hands: Outside,
    inputs: mpsc::Receiver<Input>,
    project: PathBuf,
    microphone: Arc<Deaf>,
    _folder: tempfile::TempDir,
}

fn git(at: &Path, args: &[&str]) {
    let made = Command::new("git").arg("-C").arg(at).args(args).output();
    assert!(made.unwrap().status.success(), "git {args:?}");
}

impl World {
    fn new() -> Self {
        Self::with(CLAUDE)
    }

    /// `script` plays `claude`.
    fn with(script: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(folder.path()).unwrap();
        let project = root.join("notes-app");
        fs::create_dir(&project).unwrap();
        git(&project, &["init", "-q"]);
        let me = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let commit = ["commit", "-q", "--allow-empty", "-m", "first"];
        git(&project, &[&me[..], &commit[..]].concat());

        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        // Windows takes both slashes, and this one needs no care inside JSON.
        let there = project.to_str().unwrap().replace('\\', "/");
        let program = install(&root.join("claude"), &script.replace("PROJECT", &there));

        let (sender, inputs) = mpsc::channel();
        let report: Report = Arc::new(move |input| {
            let _ = sender.send(input);
        });
        let microphone = Arc::new(Deaf::default());
        let settings = Settings {
            agents: rie_agents::Config {
                data_dir: root.join("data"),
                claude: program.clone(),
                codex: root.join("none"),
                agy: root.join("none"),
            },
            brain: rie_brain::Config {
                program: Some(program),
                folder: root.join("brain"),
                home,
                patience: Some(Duration::from_secs(10)),
            },
            voice: rie_voice::Config {
                // Nothing listens here, should a request ever be made.
                address: "http://127.0.0.1:9".into(),
                ..rie_voice::Config::default()
            },
            devices: Parts {
                microphone: microphone.clone(),
                speaker: Arc::new(Nothing),
                key: Arc::new(Nothing),
            },
        };
        let mut state = State::default();
        // The brain only knows the projects Claude Code or a job has been in.
        state.jobs.push(Job {
            id: JobId(1000),
            agent: Agent::Codex,
            title: "옛일".into(),
            project: project.clone(),
            workdir: None,
            session: None,
            phase: Phase::Done,
            after: None,
            asks: Vec::new(),
            log: Vec::new(),
            doing: Vec::new(),
            care: Care::default(),
        });
        Self {
            state,
            hands: Outside::new(settings, report),
            inputs,
            project,
            microphone,
            _folder: folder,
        }
    }

    fn input(&mut self, input: Input) {
        for effect in self.state.update(input, "14:02") {
            self.hands.act(effect, &self.state);
        }
    }

    fn say(&mut self, text: &str) {
        self.input(Input::Typed(text.into()));
    }

    fn until(&mut self, what: &str, so: impl Fn(&State) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !so(&self.state) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.inputs.recv_timeout(left) {
                Ok(input) => self.input(input),
                Err(_) => panic!("never {what}: {:#?}", self.state),
            }
        }
    }

    /// Orders a job and waits until it asks for something.
    fn order(&mut self) {
        self.say("로그인 고쳐 줘");
        self.until("asked", |s| {
            s.jobs.iter().any(|j| j.mark() == Mark::Waiting)
        });
        // The script takes the id of the last job in the list.
        self.until("quiet", |s| !s.thinking());
    }

    fn job(&self) -> &Job {
        self.state.jobs.last().unwrap()
    }
}

fn over(state: &State) -> bool {
    state.jobs.last().is_some_and(|j| !j.goes_on()) && !state.thinking()
}

#[test]
fn a_spoken_yes_lets_the_agent_do_it_in_its_own_folder() {
    let mut w = World::new();
    w.order();
    let workdir = w.job().workdir.clone().unwrap();
    assert_ne!(workdir, w.project);
    assert!(!workdir.join("done").exists(), "nothing ran before the yes");

    w.say("응");
    w.until("over", over);
    assert_eq!(w.job().phase, Phase::Done);
    assert!(workdir.join("done").exists());
    assert!(!w.project.join("done").exists());
    assert_eq!(w.job().preview(), "고쳤어요.");
}

#[test]
fn a_no_by_button_or_word_means_it_never_runs() {
    for by_word in [true, false] {
        let mut w = World::new();
        w.order();
        let (job, workdir) = (w.job().id, w.job().workdir.clone().unwrap());
        if by_word {
            w.say("아니");
        } else {
            let approval = w.job().asks[0].id.clone();
            w.input(Input::Pressed {
                job,
                approval,
                allow: false,
            });
        }
        w.until("over", over);
        assert!(!workdir.join("done").exists());
    }
}

#[test]
fn clearing_a_job_keeps_a_folder_with_work_in_it() {
    let mut w = World::new();
    w.order();
    let workdir = w.job().workdir.clone().unwrap();
    w.say("응");
    w.until("over", over);
    w.say("치워 줘");
    w.until("cleared", |s| s.jobs.len() == 1);
    drop(w.hands);
    assert!(workdir.join("done").exists());
}

#[test]
fn a_reply_that_cannot_be_read_aloud_says_why_once() {
    let mut w = World::new();
    w.order();
    let why = "ElevenLabs 키를 찾지 못했어요.";
    let says = |s: &State| {
        let texts = s.talk.iter().filter(|m| m.body == Body::Text(why.into()));
        texts.count()
    };
    w.until("said why", |s| says(s) == 1);
    w.say("응");
    w.until("over", over);
    assert_eq!(says(&w.state), 1);
}

#[test]
fn the_picked_microphone_is_used_from_the_next_press_on() {
    let mut w = World::new();
    for id in [None, Some("m2"), None] {
        let pick = id.map(|id: &str| Pick {
            id: id.into(),
            name: "AirPods".into(),
        });
        w.input(Input::UseMicrophone(pick));
        w.input(Input::MicDown);
        w.until("failed", |s| s.mic == Mic::Off);
    }
    let asked = w.microphone.0.lock().unwrap().clone();
    assert_eq!(asked, [None, Some("m2".to_owned()), None]);
}

#[test]
fn what_one_job_had_to_be_told_is_asked_for_from_the_start_in_the_next() {
    let mut w = World::new();
    w.order();
    w.say("응");
    w.until("over", over);
    assert!(w.state.lessons.is_empty());

    w.say("시험도");
    w.until("asked again", |s| {
        s.jobs.last().unwrap().mark() == Mark::Waiting && !s.thinking()
    });
    w.say("응");
    w.until("learned", |s| !s.lessons.is_empty());
    assert_eq!(w.state.lessons[0].project, w.project);

    let before = w.state.jobs.len();
    w.say("또");
    w.until("started", |s| s.jobs.len() > before);
    let asked = Body::Text("고쳐 줘. 시험도 돌려 달라고 해요".into());
    assert_eq!(w.job().log[0].body, asked);
}

/// Stops the way Claude Code did in the job "스크립팅 계획 진행" on 2026-12-16 at 17:31: its
/// last report says what is left, and the result holds that report together with an error. The
/// look answers from what it is told, so it only sends on a job whose record shows the cause.
const UNCHECKED: &str = r##"#!/bin/sh
case "$*" in
*'"stands":{'*)
  asked=$(cat)
  id=$(printf '%s' "$asked" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  do=
  case "$asked" in
  *"4단계도 마쳤습니다"*) found='"stands":"done","say":"네 단계를 다 마쳤어요. 커밋은 하지 않았으니 할지 정해 주세요."' ;;
  *"auto_mode_unchecked"*"stopped_by\":\"자동 모드"* | *"stopped_by\":\"자동 모드"*"auto_mode_unchecked"*)
    found='"stands":"going_on","say":"막힌 명령부터 다시 하게 했어요."'
    do="{\"do\":\"tell\",\"job\":$id,\"text\":\"실행되지 않은 명령을 하나씩 다시 하고 4단계를 마쳐 주세요.\"}" ;;
  *) found='"stands":"needs_user","say":"까닭이 기록에 없어요."' ;;
  esac
  printf '{"type":"result","structured_output":{%s,"plan":"keep","actions":[%s]}}\n' "$found" "$do"
  exit ;;
*--json-schema*)
  cat > /dev/null
  echo '{"type":"result","structured_output":{"say":"맡겼어요.","actions":[{"do":"start","agent":"claude_code","project":"PROJECT","title":"계획 진행","prompt":"계획을 끝까지 진행해 줘."}]}}'
  exit ;;
esac
says() {
  printf '{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"text","text":"%s"}]}}\n' "$1"
}
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
  *'"type":"control_request"'*)
    printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$id" ;;
  *'"type":"user"'*"하나씩 다시"*)
    touch done
    says "4단계도 마쳤습니다."
    echo '{"type":"result","subtype":"success","is_error":false,"result":"4단계도 마쳤습니다."}' ;;
  *'"type":"user"'*)
    echo '{"type":"system","subtype":"init","session_id":"s1"}'
    says "3단계까지 마쳤고, 4단계는 일부만 됐습니다."
    echo '{"type":"result","subtype":"success","is_error":true,"result":"3단계까지 마쳤고, 4단계는 일부만 됐습니다.","errors":["Auto mode could not check some actions Claude tried, so they did not run: Bash (4 calls). To run them, try again or use another permission mode. [auto_mode_unchecked]"]}' ;;
  esac
done
"##;

#[test]
fn a_job_stopped_by_unchecked_commands_is_brought_to_its_end_without_a_word_from_the_user() {
    let mut w = World::with(UNCHECKED);
    w.say("계획 맡겨 줘");
    w.until("over", |s| s.jobs.len() > 1 && over(s));
    assert_eq!(w.job().phase, Phase::Done);
    assert!(w.job().workdir.as_ref().unwrap().join("done").exists());
    let texts = |from| {
        let of = w.state.talk.iter().filter(move |m| m.from == from);
        of.filter_map(|m| match &m.body {
            Body::Text(text) if !text.contains("ElevenLabs") => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(texts(rie_core::Speaker::User), ["계획 맡겨 줘"]);
    assert_eq!(
        texts(rie_core::Speaker::Rie),
        [
            "맡겼어요.",
            "막힌 명령부터 다시 하게 했어요.",
            "네 단계를 다 마쳤어요. 커밋은 하지 않았으니 할지 정해 주세요.",
        ]
    );
}
