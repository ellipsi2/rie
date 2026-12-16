//! Still moments of the window for headless pictures, each reached the way the app would.

use rie_core::{
    Action, Agent, AgentEvent, Approval, ApprovalId, Cure, Decision, Deed, Effect, FileChange,
    Halt, Input, JobId, Knob, Microphones, Pick, Reply, Room, Speaking, Stand, State, Voice, Work,
};

use crate::Ui;

type Scene = (&'static str, fn(&mut Ui));

pub const SCENES: &[Scene] = &[
    ("1-talk", |ui| ui.show(past())),
    ("2-listening", |ui| {
        ui.show(then(past(), |s| {
            s.at("14:11", Input::MicDown);
            for loudness in [
                0, 0, 20, 160, 230, 190, 90, 30, 140, 210, 250, 120, 40, 180, 220,
            ] {
                s.at("14:11", Input::Loudness(loudness));
            }
            s.at(
                "14:11",
                Input::Hearing("주문 목록 화면은 안티그래비티한테".into()),
            );
        }))
    }),
    ("3-answer", |ui| {
        ui.show(then(past(), |s| {
            s.order(
                "14:11",
                ORDER,
                Agent::Antigravity,
                "admin-web",
                "주문 목록 화면 만들기",
                "",
            );
            s.speak(1);
        }))
    }),
    ("4-approval", |ui| ui.show(waiting())),
    ("5-job", |ui| {
        ui.show(then(waiting(), |s| {
            let login = s.job(LOGIN);
            s.at("14:12", Input::Open(Room::Job(login)));
        }))
    }),
    ("settings", |ui| {
        ui.show(then(past(), |s| {
            s.settings();
            s.at("14:13", Input::Voices(voices()));
            s.at(
                "14:13",
                Input::UseMicrophone(Some(microphones().all[1].clone())),
            );
            s.at("14:13", Input::UseVoice(voices()[2].pick.clone()));
            s.at("14:13", Input::Sample("v4".into()));
        }))
    }),
    // Two voices only, so that the rows under them are in sight.
    ("settings-tuning", |ui| {
        ui.show(then(past(), |s| {
            s.settings();
            s.at("14:13", Input::Voices(voices()[..2].to_vec()));
            s.at("14:13", Input::Tune(Knob::SpeechModel, "eleven_v4_turbo"));
        }))
    }),
    ("settings-first", |ui| {
        ui.show(then(past(), Story::settings))
    }),
    ("settings-trouble", |ui| {
        ui.show(then(past(), |s| {
            s.settings();
            let gone = Pick {
                id: "gone".into(),
                name: "Yeti Stereo Microphone".into(),
            };
            s.at("14:13", Input::UseMicrophone(Some(gone)));
            let why = "ElevenLabs 키가 맞지 않아요.";
            s.at("14:13", Input::VoicesFailed(why.into()));
        }))
    }),
    ("settings-long", |ui| {
        ui.show(then(past(), |s| {
            s.settings();
            let many = (0..60).map(|i| Voice {
                pick: Pick {
                    id: format!("many{i}"),
                    name: format!("{i}번째 목소리, 이름이 아주 길어서 한 줄에 다 들어가지 않는 차분하고 또렷한 목소리"),
                },
                sample: Some("https://example.com/a.mp3".into()),
            });
            s.at("14:13", Input::Voices(many.collect()));
            s.at("14:13", Input::Sample("many1".into()));
            let why = "들려주지 못했어요.".into();
            let voice = "many1".into();
            s.at("14:13", Input::SampleFailed { voice, why });
        }))
    }),
    ("thinking", |ui| {
        ui.show(then(past(), |s| {
            s.at("14:11", Input::Typed("지금 어디까지 했어?".into()));
        }))
    }),
    ("finished", |ui| {
        ui.show(then(past(), |s| {
            let login = s.job(LOGIN);
            s.at("14:13", Input::Agent(login, AgentEvent::Finished));
            s.decided("14:13", done());
            s.at("14:13", Input::Open(Room::Job(login)));
        }))
    }),
    ("briefed", |ui| {
        ui.show(then(past(), |s| {
            let login = s.job(LOGIN);
            s.at("14:13", Input::Agent(login, AgentEvent::Finished));
            s.decided("14:13", done());
        }))
    }),
    ("checking", |ui| {
        ui.show(then(past(), |s| {
            let login = s.job(LOGIN);
            s.at("14:13", Input::Agent(login, AgentEvent::Finished));
            s.at("14:13", Input::Open(Room::Job(login)));
        }))
    }),
    ("sent-on", |ui| ui.show(sent_on())),
    ("sent-on-job", |ui| {
        ui.show(then(sent_on(), |s| {
            let login = s.job(LOGIN);
            s.at("14:13", Input::Open(Room::Job(login)));
        }))
    }),
    ("waiting-to-go-on", |ui| {
        ui.show(then(past(), |s| {
            let pay = s.job("결제 오류 찾기");
            let halt = Halt::new(Cure::Later, "Codex의 사용량을 다 썼어요.");
            s.at("14:13", Input::Agent(pay, AgentEvent::Failed(halt)));
        }))
    }),
    ("failed", |ui| {
        ui.show(then(past(), |s| {
            let pay = s.job("결제 오류 찾기");
            let halt = Halt::new(Cure::User, "작업하던 폴더가 없어졌어요.");
            s.at("14:13", Input::Agent(pay, AgentEvent::Failed(halt)));
            s.at("14:13", Input::Open(Room::Job(pay)));
        }))
    }),
    ("long-request", |ui| {
        ui.show(then(past(), |s| {
            let login = s.job(LOGIN);
            s.at(
                "14:12",
                Input::Agent(login, AgentEvent::Asked(long_request())),
            );
        }))
    }),
    ("long-talk", |ui| {
        ui.show(then(past(), |s| {
            for i in 0..200 {
                let now = format!("{:02}:{:02}", 15 + i / 60, i % 60);
                s.at(
                    &now,
                    Input::Typed(format!("{}번째로 물어볼게. 지금 어디까지 했어?", i + 1)),
                );
                s.say(&now, "블로그 글꼴과 결제 오류를 하고 있어요.");
            }
        }))
    }),
    ("many-jobs", |ui| {
        ui.show(then(waiting(), |s| {
            for i in 0..18 {
                let agent = Agent::ALL[i % 3];
                let title = format!(
                    "아주 긴 이름을 가진 {}번째 일을 처음부터 끝까지 고치기",
                    i + 1
                );
                s.order(
                    "14:20",
                    "하나 더 맡겨 줘.",
                    agent,
                    "notes-app",
                    &title,
                    "고쳐 줘.",
                );
            }
        }))
    }),
    ("doing", |ui| {
        ui.show(then(past(), |s| {
            let login = s.job(LOGIN);
            for event in [
                began("1", Deed::Read, "/Users/me/notes-app/src/login.ts"),
                AgentEvent::Over("1".into(), true),
                began("2", Deed::Search, "password"),
                AgentEvent::Over("2".into(), true),
                began("3", Deed::Run, "bun test --coverage"),
                began(
                    "4",
                    Deed::Run,
                    "grep -rn \"password\" src tests --include='*.ts' | sort | uniq -c | sort -rn | head -40",
                ),
            ] {
                s.at("14:11", Input::Agent(login, event));
            }
            s.at("14:11", Input::Open(Room::Job(login)));
        }))
    }),
    ("doing-nothing-said", |ui| {
        ui.show(then(past(), |s| {
            let login = s.job(LOGIN);
            s.at("14:11", Input::Agent(login, AgentEvent::Finished));
            s.decided("14:11", done());
            let more = Action::Tell {
                job: login,
                text: "로그아웃도 봐 줘.".into(),
            };
            s.at("14:11", Input::Typed("로그아웃도 봐 줘.".into()));
            let reply = Reply {
                say: "더 맡겼어요.".into(),
                actions: vec![more],
                ..Reply::default()
            };
            s.at("14:11", Input::Replied(reply));
            s.at("14:11", Input::Open(Room::Job(login)));
        }))
    }),
];

pub const ORDER: &str = "주문 목록 화면은 안티그래비티한테 맡겨 줘.";
pub const LOGIN: &str = "로그인 화면 고치기";

/// The clock of a headless run, so its pictures do not change.
pub fn noon() -> String {
    "14:13".into()
}

struct Story {
    state: State,
    /// The number of the last run that was to decide something.
    run: u64,
}

impl Story {
    fn at(&mut self, now: &str, input: Input) {
        for effect in self.state.update(input, now) {
            if let Effect::Weigh { run, .. } = effect {
                self.run = run;
            }
        }
    }

    /// What rie decided about the last thing that happened.
    fn decided(&mut self, now: &str, decision: Decision) {
        let run = self.run;
        let decision = Ok(decision);
        self.at(now, Input::Weighed { run, decision });
    }

    fn settings(&mut self) {
        self.at("14:13", Input::Open(Room::Settings));
        self.at("14:13", Input::Microphones(microphones()));
    }

    fn say(&mut self, now: &str, say: &str) {
        let reply = Reply {
            say: say.into(),
            ..Reply::default()
        };
        self.at(now, Input::Replied(reply));
    }

    fn order(
        &mut self,
        now: &str,
        said: &str,
        agent: Agent,
        project: &str,
        title: &str,
        prompt: &str,
    ) {
        self.at(now, Input::Typed(said.into()));
        let start = Action::Start {
            agent,
            project: format!("/Users/me/{project}").into(),
            title: title.into(),
            prompt: prompt.into(),
            after: None,
        };
        let reply = Reply {
            say: format!("{}에 맡겼어요.", agent.name()),
            // An order without a prompt is still being read aloud, before the job shows up.
            actions: if prompt.is_empty() {
                Vec::new()
            } else {
                vec![start]
            },
            ..Reply::default()
        };
        self.at(now, Input::Replied(reply));
    }

    fn job(&self, title: &str) -> JobId {
        let found = self.state.jobs.iter().find(|j| j.title == title);
        found.expect("the story has this job").id
    }

    fn said(&mut self, now: &str, title: &str, text: &str) {
        let job = self.job(title);
        self.at(now, Input::Agent(job, AgentEvent::Said(text.into())));
    }

    fn speak(&mut self, words: usize) {
        let message = self.state.talk.last().expect("someone said something").id;
        self.at("14:11", Input::Spoken(Speaking { message, words }));
        self.at("14:11", Input::VoiceLoudness(220));
    }
}

pub fn began(id: &str, deed: Deed, what: &str) -> AgentEvent {
    let what = what.into();
    AgentEvent::Began(id.into(), Work { deed, what })
}

fn then(state: State, more: impl FnOnce(&mut Story)) -> State {
    let mut story = Story { state, run: 0 };
    more(&mut story);
    story.state
}

/// What has happened when the story begins: three jobs are running.
pub fn past() -> State {
    then(State::default(), |s| {
        s.order(
            "14:02",
            "노트 앱 로그인 화면 고쳐 줘. 클로드로.",
            Agent::ClaudeCode,
            "notes-app",
            LOGIN,
            "로그인 화면을 고쳐 줘.",
        );
        s.order(
            "14:03",
            "블로그 첫 화면 글꼴도 바꿔 줘. 클로드로.",
            Agent::ClaudeCode,
            "blog",
            "첫 화면 글꼴 바꾸기",
            "첫 화면 글꼴을 바꿔 줘.",
        );
        s.said("14:04", LOGIN, "빈 비밀번호가 그대로 넘어가고 있었어요.");
        s.order(
            "14:05",
            "결제 오류도 찾아 줘. 코덱스로.",
            Agent::Codex,
            "shop-web",
            "결제 오류 찾기",
            "결제 오류를 찾아 줘.",
        );
        s.said("14:08", LOGIN, "고쳤어요.");
        let login = s.job(LOGIN);
        let change = FileChange {
            path: "login.ts".into(),
            lines: vec![
                "- if (password !== null) submit()".into(),
                "+ if (password.trim()) submit()".into(),
            ],
        };
        s.at("14:08", Input::Agent(login, AgentEvent::Changed(change)));
        s.said("14:09", "첫 화면 글꼴 바꾸기", "글꼴 파일을 줄이고 있어요.");
        s.said(
            "14:09",
            "결제 오류 찾기",
            "금액 반올림이 원인이에요. cart.ts를 고치고 있어요.",
        );
        s.said("14:10", LOGIN, "테스트 24개를 통과했어요.");
    })
}

pub fn done() -> Decision {
    let say = "로그인 화면 고치기를 마쳤어요. 빈 비밀번호로는 이제 들어갈 수 없어요. 진짜 서버에서는 확인하지 못했어요. 커밋할지 정해 주세요.";
    Decision {
        stands: Stand::Done,
        reply: Reply {
            say: say.into(),
            ..Reply::default()
        },
    }
}

pub fn microphones() -> Microphones {
    let pick = |id: &str, name: &str| Pick {
        id: id.into(),
        name: name.into(),
    };
    Microphones {
        usual: Some("MacBook Pro 마이크".into()),
        all: vec![
            pick("m1", "MacBook Pro 마이크"),
            pick("m2", "AirPods Pro"),
            pick("m3", "Studio Display 마이크"),
        ],
    }
}

pub fn voices() -> Vec<Voice> {
    let names = ["Sarah", "Roger", "Jessica", "Chris", "Lily"];
    (1..)
        .zip(names)
        .map(|(i, name)| Voice {
            pick: Pick {
                id: format!("v{i}"),
                name: name.into(),
            },
            // One without a recording.
            sample: (i != 5).then(|| format!("https://example.com/{i}.mp3")),
        })
        .collect()
}

pub fn request() -> Approval {
    Approval {
        id: ApprovalId("push".into()),
        reason: Some("원격 저장소의 login-fix를 덮어써야 해요.".into()),
        detail: "git push --force origin login-fix".into(),
    }
}

fn waiting() -> State {
    then(past(), |s| {
        s.order(
            "14:11",
            ORDER,
            Agent::Antigravity,
            "admin-web",
            "주문 목록 화면 만들기",
            "주문 목록 화면을 만들어 줘.",
        );
        s.said(
            "14:11",
            "주문 목록 화면 만들기",
            "표와 검색 칸을 만들고 있어요.",
        );
        let login = s.job(LOGIN);
        s.at("14:12", Input::Agent(login, AgentEvent::Asked(request())));
    })
}

/// The login job broke off and rie sent it on by itself.
fn sent_on() -> State {
    then(past(), |s| {
        let login = s.job(LOGIN);
        let why = "자동 모드가 명령 몇 개의 안전을 확인하지 못해서 그 명령이 실행되지 않았어요.";
        s.at("14:12", Input::Agent(login, AgentEvent::Failed(why.into())));
        let text = "실행되지 않은 명령을 한 번에 하나씩 다시 해 주세요. 그다음 로그아웃 화면까지 마쳐 주세요.";
        let reply = Reply {
            say: "자동 모드가 안전을 확인하지 못한 명령이 있었고, 로그아웃 화면이 남았어요. 막힌 명령을 하나씩 다시 해 보고 로그아웃 화면까지 이어서 하게 했어요.".into(),
            actions: vec![Action::Tell { job: login, text: text.into() }],
            ..Reply::default()
        };
        let stands = Stand::GoingOn;
        s.decided("14:12", Decision { stands, reply });
    })
}

fn long_request() -> Approval {
    let mut detail =
        String::from("cat > scripts/release.sh <<'EOF'\n#!/bin/bash\nset -euo pipefail\n");
    for i in 1..=60 {
        detail.push_str(&format!(
            "curl --fail --silent --show-error --output build/part-{i:02}.tar.gz https://downloads.example.com/releases/2026-12/part-{i:02}.tar.gz\n"
        ));
    }
    detail.push_str("EOF\nchmod +x scripts/release.sh && rm -rf build && ./scripts/release.sh");
    Approval {
        id: ApprovalId("release".into()),
        reason: Some("배포 스크립트를 만들고 실행해야 해요.".into()),
        detail,
    }
}
