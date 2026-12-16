//! The life of one job: its folder, its program, and the requests waiting for the user.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use rie_core::{Agent, AgentEvent, Approval, ApprovalId, Cure, Halt, Input, JobId, Report};
use uuid::Uuid;

use crate::acp::Acp;
use crate::child::{Child, FromChild};
use crate::claude::Claude;
use crate::codex::Codex;
use crate::protocol::*;
use crate::{Config, folder};

/// A tool that has not taken up the session by then is not going to.
const HELLO: Duration = Duration::from_secs(60);
/// How long a stopped agent has to end its turn, and then at each step to exit.
const TURN: Duration = Duration::from_secs(2);
const EXIT: Duration = Duration::from_secs(1);
const HURRIED: Duration = Duration::from_millis(300);
/// Between the end of a program and the last of its output.
const LAST_WORDS: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub enum Command {
    /// `from_start` is all the job was ever told, for when there is no session to continue.
    Tell {
        text: String,
        from_start: String,
    },
    Answer {
        approval: ApprovalId,
        allow: bool,
    },
    Stop,
    Forget,
    Quit,
}

pub enum Event {
    Command(Command),
    /// From the program started as the given one.
    Child(u64, FromChild),
}

/// Where the folder of a job without one is made from.
pub enum Source {
    /// The job's project as it is committed, and with `carry` as it is now.
    Project { carry: bool },
    /// The folder of the job it takes over from, as it is now.
    Folder(PathBuf),
}

pub struct Worker {
    job: JobId,
    agent: Agent,
    project: PathBuf,
    title: String,
    workdir: Option<PathBuf>,
    session: Option<String>,
    source: Source,
    orders: Sender<Event>,
    /// Commands that came while a program was being closed.
    later: VecDeque<Command>,
    started: u64,
    live: Option<Live>,
}

/// A running program.
struct Live {
    number: u64,
    child: Child,
    protocol: Box<dyn Protocol>,
    /// Whether the user is waiting for it. Otherwise it can report and ask nothing.
    working: bool,
    asks: HashMap<ApprovalId, Box<Ask>>,
    hello_by: Instant,
    silent: bool,
    mute: bool,
    exited: bool,
    /// It ran into something that has to come back from outside, such as the sign-in, and may
    /// never notice that it did.
    stale: bool,
    /// Set once it is ending by itself.
    over_by: Option<Instant>,
}

impl Live {
    fn over(&self) -> bool {
        self.silent && self.mute && self.exited
    }

    /// When to look again although nothing happened.
    fn deadline(&self) -> Option<Instant> {
        let hello = (!self.protocol.ready()).then_some(self.hello_by);
        self.over_by.or(hello)
    }

    fn refuse_all(&mut self) {
        for (_, ask) in self.asks.drain() {
            self.child.send(ask.unanswered.unwrap_or(ask.no));
        }
    }

    fn note(&mut self, event: &FromChild) {
        match event {
            FromChild::Line(_) => return,
            FromChild::Mute => {
                self.mute = true;
                return;
            }
            FromChild::Silent => self.silent = true,
            FromChild::Exited => self.exited = true,
        }
        self.over_by.get_or_insert(Instant::now() + LAST_WORDS);
    }
}

impl Worker {
    pub fn new(
        job: JobId,
        agent: Agent,
        project: PathBuf,
        title: String,
        workdir: Option<PathBuf>,
        session: Option<String>,
        orders: Sender<Event>,
    ) -> Self {
        Self {
            job,
            agent,
            project,
            title,
            workdir,
            session,
            source: Source::Project { carry: false },
            orders,
            later: VecDeque::new(),
            started: 0,
            live: None,
        }
    }

    pub fn beginning_from(mut self, source: Source) -> Self {
        self.source = source;
        self
    }

    fn make_folder(&self, config: &Config) -> Result<PathBuf, String> {
        let (from, carry) = match &self.source {
            Source::Project { carry } => (&self.project, *carry),
            Source::Folder(folder) if !folder.is_dir() => {
                return Err("이어받을 작업 폴더가 없어졌어요.".into());
            }
            Source::Folder(folder) => (folder, true),
        };
        folder::make(&config.data_dir, from, self.job, &self.title, carry)
    }

    pub fn run(mut self, config: &Config, report: &Report, events: &Receiver<Event>) {
        loop {
            let event = match self.later.pop_front() {
                Some(command) => Some(Event::Command(command)),
                None => next(events, self.live.as_ref().and_then(Live::deadline)),
            };
            match event {
                Some(Event::Command(Command::Tell { text, from_start })) => {
                    let text = match (&self.live, &self.session) {
                        (None, None) => from_start,
                        _ => text,
                    };
                    self.tell(&text, config, report, events);
                }
                Some(Event::Command(Command::Answer { approval, allow })) => {
                    self.answer(&approval, allow);
                }
                Some(Event::Command(Command::Stop)) => self.close(report, events),
                Some(Event::Command(Command::Forget)) => {
                    self.close(report, events);
                    if let Some(workdir) = &self.workdir {
                        folder::remove(&config.data_dir, workdir);
                    }
                    return;
                }
                Some(Event::Command(Command::Quit)) => {
                    self.later.push_back(Command::Quit);
                    self.close(report, events);
                    return;
                }
                Some(Event::Child(number, event)) => self.hear(number, event, report, events),
                None => self.too_late(report, events),
            }
        }
    }

    fn report(&self, report: &Report, event: AgentEvent) {
        report(Input::Agent(self.job, event));
    }

    fn tell(&mut self, text: &str, config: &Config, report: &Report, events: &Receiver<Event>) {
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.over_by.is_some())
        {
            // It died before this was said. Its requests died with it.
            let asks = self.bury().map(|live| live.asks).unwrap_or_default();
            for id in asks.into_keys() {
                self.report(report, AgentEvent::AskGone(id));
            }
        }
        if self.live.as_ref().is_some_and(|live| live.stale) {
            self.close(report, events);
        }
        if self.live.is_none() {
            match self.open(config, report, events) {
                Ok(live) => self.live = live,
                Err(halt) => self.report(report, AgentEvent::Failed(halt)),
            }
        }
        if let Some(live) = &mut self.live {
            let mut out = Vec::new();
            live.working = true;
            live.protocol.say(text, &mut out);
            self.carry_out(out, report, events);
        }
    }

    /// Starts the program. `None` when the job was stopped in the meantime.
    fn open(
        &mut self,
        config: &Config,
        report: &Report,
        events: &Receiver<Event>,
    ) -> Result<Option<Live>, Halt> {
        let workdir = match &self.workdir {
            Some(workdir) => workdir.clone(),
            None => self
                .make_folder(config)
                .map_err(|why| Halt::new(Cure::User, why))?,
        };
        if self.workdir.is_none() {
            self.workdir = Some(workdir.clone());
            self.report_session(report);
        }
        if !workdir.is_dir() {
            return Err(Halt::new(Cure::User, "작업하던 폴더가 없어졌어요."));
        }
        while let Ok(event) = events.try_recv() {
            if let Event::Command(command) = event {
                self.later.push_back(command);
            }
        }
        let called_off = |c: &Command| matches!(c, Command::Stop | Command::Forget | Command::Quit);
        if self.later.iter().any(called_off) {
            return Ok(None);
        }
        let session = self.session.clone();
        let mut protocol: Box<dyn Protocol> = match self.agent {
            Agent::ClaudeCode => Box::new(Claude::new(session)),
            Agent::Codex => Box::new(Codex::new(workdir.clone(), session)),
            Agent::Antigravity => Box::new(Acp::new(workdir.clone(), session)),
        };
        self.started += 1;
        let (number, orders) = (self.started, self.orders.clone());
        let tell = move |event| {
            let _ = orders.send(Event::Child(number, event));
        };
        let program = config.program(self.agent);
        let child = Child::start(program, &protocol.args(), &workdir, tell).map_err(|_| {
            let name = self.agent.name();
            let why = if program.is_file() {
                format!("{name}를 실행하지 못했어요.")
            } else {
                format!("{name}를 찾지 못했어요. 설치되어 있는지 확인해 주세요.")
            };
            // A tool that updates itself is gone for a moment, too.
            Halt::new(Cure::Later, why)
        })?;
        let mut hello = Vec::new();
        protocol.open(&mut hello);
        for out in hello {
            if let Out::Send(line) = out {
                child.send(line);
            }
        }
        Ok(Some(Live {
            number,
            child,
            protocol,
            working: false,
            asks: HashMap::new(),
            hello_by: Instant::now() + HELLO,
            silent: false,
            mute: false,
            exited: false,
            stale: false,
            over_by: None,
        }))
    }

    fn answer(&mut self, approval: &ApprovalId, allow: bool) {
        if let Some(live) = &mut self.live
            && let Some(ask) = live.asks.remove(approval)
        {
            live.child.send(if allow { ask.yes } else { ask.no });
        }
    }

    fn hear(&mut self, number: u64, event: FromChild, report: &Report, events: &Receiver<Event>) {
        let Some(live) = self.live.as_mut().filter(|live| live.number == number) else {
            return;
        };
        live.note(&event);
        if let FromChild::Line(line) = event {
            let mut out = Vec::new();
            live.protocol.line(&line, &mut out);
            self.carry_out(out, report, events);
        } else if live.over() {
            self.gone(report);
        }
    }

    fn carry_out(&mut self, out: Vec<Out>, report: &Report, events: &Receiver<Event>) {
        for out in out {
            let Some(live) = &mut self.live else {
                return;
            };
            let event = match out {
                Out::Send(line) => {
                    live.child.send(line);
                    continue;
                }
                Out::Session(session) => {
                    self.session = Some(session);
                    self.report_session(report);
                    continue;
                }
                // Nobody sees what is asked now, so nobody can allow it.
                Out::Ask(ask) if !live.working => {
                    live.child.send(ask.unanswered.unwrap_or(ask.no));
                    continue;
                }
                _ if !live.working => continue,
                Out::Said(text) => AgentEvent::Said(text),
                Out::Changed(change) => AgentEvent::Changed(change),
                Out::Began(step, work) => AgentEvent::Began(step, work),
                Out::Over(step, worked) => AgentEvent::Over(step, worked),
                Out::Ask(ask) => {
                    // Tools count their requests from zero again in every session, and an
                    // old yes must never fit a new request.
                    let id = ApprovalId(Uuid::new_v4().to_string());
                    // A yes to the older one would reach the tool as a yes to this one.
                    let same = live.asks.iter().find(|(_, old)| old.key == ask.key);
                    let replaced = same.map(|(id, _)| id.clone());
                    if let Some(old) = &replaced {
                        live.asks.remove(old);
                    }
                    let approval = Approval {
                        id: id.clone(),
                        reason: ask.reason.clone(),
                        detail: ask.detail.clone(),
                    };
                    live.asks.insert(id, ask);
                    if let Some(old) = replaced {
                        self.report(report, AgentEvent::AskGone(old));
                    }
                    AgentEvent::Asked(approval)
                }
                Out::AskGone(key) => {
                    let gone = live.asks.iter().find(|(_, ask)| ask.key == key);
                    let Some(id) = gone.map(|(id, _)| id.clone()) else {
                        continue;
                    };
                    if let Some(unanswered) = live.asks.remove(&id).and_then(|ask| ask.unanswered) {
                        live.child.send(unanswered);
                    }
                    AgentEvent::AskGone(id)
                }
                Out::Ended(how) => {
                    live.working = false;
                    live.refuse_all();
                    live.stale = matches!(&how, Err(halt) if halt.cure == Cure::Later);
                    how.map_or_else(AgentEvent::Failed, |()| AgentEvent::Finished)
                }
                Out::Broken(halt) => {
                    self.forget_lost(&halt);
                    self.report(report, AgentEvent::Failed(halt));
                    self.close(report, events);
                    return;
                }
            };
            self.report(report, event);
        }
    }

    fn report_session(&self, report: &Report) {
        if let Some(workdir) = &self.workdir {
            let event = AgentEvent::Started {
                session: self.session.clone(),
                workdir: workdir.clone(),
            };
            self.report(report, event);
        }
    }

    fn too_late(&mut self, report: &Report, events: &Receiver<Event>) {
        let Some(live) = &self.live else {
            return;
        };
        if live.over_by.is_some() {
            self.gone(report);
        } else if !live.protocol.ready() {
            if live.working {
                let why = format!("{}가 대답하지 않아요.", self.agent.name());
                self.report(report, AgentEvent::Failed(why.into()));
            }
            self.close(report, events);
        }
    }

    /// The program ended by itself.
    fn gone(&mut self, report: &Report) {
        let Some(live) = self.bury() else {
            return;
        };
        if live.working {
            let complaint = live.child.complaint();
            let signed_out_words = ["/login", "not logged in", "Authentication required"];
            let why = if complaint.contains("No conversation found") {
                lost_session()
            } else if signed_out_words
                .iter()
                .any(|words| complaint.contains(words))
            {
                signed_out(self.agent)
            } else {
                format!("{}가 갑자기 꺼졌어요.", self.agent.name()).into()
            };
            self.forget_lost(&why);
            self.report(report, AgentEvent::Failed(why));
        }
    }

    /// Without a session to go by, the next message starts a new one with all that was said.
    fn forget_lost(&mut self, halt: &Halt) {
        if halt.cure == Cure::Afresh {
            self.session = None;
        }
    }

    fn bury(&mut self) -> Option<Live> {
        let live = self.live.take()?;
        live.child.kill();
        Some(live)
    }

    /// Refuses what is still asked, interrupts the work and ends the program.
    fn close(&mut self, report: &Report, events: &Receiver<Event>) {
        let Some(live) = &mut self.live else {
            return;
        };
        let was_working = std::mem::take(&mut live.working);
        live.refuse_all();
        if was_working {
            let mut out = Vec::new();
            live.protocol.interrupt(&mut out);
            for out in out {
                if let Out::Send(line) = out {
                    live.child.send(line);
                }
            }
            self.wait(TURN, true, report, events);
        }
        if let Some(live) = &mut self.live {
            live.child.hang_up();
        }
        if !self.wait(EXIT, false, report, events) {
            if let Some(live) = &self.live {
                live.child.ask_to_exit();
            }
            self.wait(EXIT, false, report, events);
        }
        self.bury();
    }

    /// Waits for the turn to end, or for the program to. Commands stay for later, except
    /// that quitting cuts the wait short.
    fn wait(
        &mut self,
        time: Duration,
        for_turn: bool,
        report: &Report,
        events: &Receiver<Event>,
    ) -> bool {
        let quitting = |later: &VecDeque<Command>| later.iter().any(|c| matches!(c, Command::Quit));
        let begun = Instant::now();
        loop {
            let Some(live) = &self.live else {
                return true;
            };
            if live.exited {
                return true;
            }
            let time = if quitting(&self.later) {
                HURRIED.min(time)
            } else {
                time
            };
            match next(events, Some(begun + time)) {
                None => return false,
                Some(Event::Command(command)) => self.later.push_back(command),
                Some(Event::Child(number, event)) if number == live.number => {
                    if self.overhear(&event, report) && for_turn {
                        return true;
                    }
                }
                Some(Event::Child(..)) => {}
            }
        }
    }

    /// Follows a program that is being closed. Returns whether its turn ended.
    fn overhear(&mut self, event: &FromChild, report: &Report) -> bool {
        let Some(live) = &mut self.live else {
            return true;
        };
        live.note(event);
        let FromChild::Line(line) = event else {
            return false;
        };
        let mut out: Vec<Out> = Vec::new();
        live.protocol.line(line, &mut out);
        let (mut ended, mut session) = (false, None);
        for out in out {
            match out {
                Out::Ask(ask) => live.child.send(ask.unanswered.unwrap_or(ask.no)),
                Out::Session(name) => session = Some(name),
                Out::Ended(_) | Out::Broken(_) => ended = true,
                _ => {}
            }
        }
        // Still worth knowing: it is how the job is continued later.
        if session.is_some() {
            self.session = session;
            self.report_session(report);
        }
        ended
    }
}

/// The next event, or `None` at the deadline.
fn next(events: &Receiver<Event>, deadline: Option<Instant>) -> Option<Event> {
    match deadline {
        Some(deadline) => events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok(),
        // The worker keeps a sender itself, so this only ever waits.
        None => events.recv().ok(),
    }
}
