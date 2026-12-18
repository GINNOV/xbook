mod child;
pub mod dashboard;
pub mod recovery;

use crate::ai::{Cache, Dispatch, Response};
use crate::budget::{Ledger, Price, Profile, Request, Work};
use crate::fetch::ego::Round;
use crate::model::v1::{RunId, V1};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

// A single reader owns stdin across the menu and busy pipeline. Only the
// controller consumes commands. An idle reader cannot steal the next prompt.
struct Input {
    rx: mpsc::Receiver<String>,
    menu: std::collections::VecDeque<String>,
}

static INPUT: OnceLock<Mutex<Input>> = OnceLock::new();

pub fn listen() {
    INPUT.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Mutex::new(Input {
            rx,
            menu: Default::default(),
        })
    });
}

pub fn line() -> Option<String> {
    let mut input = INPUT.get()?.lock().unwrap();
    input.menu.pop_front().or_else(|| input.rx.recv().ok())
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum Cancel {
    #[default]
    Active,
    Pause,
    Stop,
    Halt,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Progress {
    version: V1,
    pub run: RunId,
    pub operation: u64,
    pub attempt: RunId,
    pub space: bool,
    ledger: Ledger,
    #[serde(default)]
    pub models: Vec<Dispatch>,
    #[serde(default)]
    pub frames: dashboard::Frames,
    #[serde(default)]
    pub questions: Vec<crate::sampling::QuestionRecord>,
}

#[derive(Debug, Default)]
pub struct Supervisor {
    progress: Option<Progress>,
    restored: recovery::Files,
    // Never carry answers across runs or serialize them in a checkpoint.
    answers: std::collections::HashMap<String, String>,
    live: dashboard::Dashboard,
    resume_requested: bool,
    path: PathBuf,
    clock: Option<Instant>,
    retry_limit: Option<Duration>,
    pub cancel: Cancel,
    browser_stop: Option<&'static str>,
    _lock: Option<std::fs::File>,
}

fn budget<T>(r: Result<T, crate::budget::Denied>) -> Result<T> {
    r.map_err(|e| anyhow::anyhow!("Run budget: {e:?}"))
}

impl Supervisor {
    pub fn open(root: &Path, resume: Option<RunId>, profile: Profile) -> Result<Self> {
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join(".lock"))?;
        lock.try_lock().context("Run already active")?;
        let path = root.join(".jobs.json");
        let progress = if let Some(run) = resume {
            let mut p: Progress = recovery::load(&path).context("Invalid usage checkpoint")?;
            ensure!(p.ledger.profile() == profile, "Checkpoint profile changed");
            ensure!(p.run == run, "Checkpoint run changed");
            ensure!(
                p.operation >= p.ledger.attempts().len() as u64
                    && p.models
                        .iter()
                        .all(|m| matches!(m.cache, Cache::Hit) == m.ticket.is_none())
                    && p.ledger
                        .valid_usage(p.models.iter().filter_map(|m| m.ticket)),
                "Inconsistent saved usage or model charges"
            );
            let pending = p
                .ledger
                .pending()
                .map(|(ticket, _)| ticket)
                .collect::<Vec<_>>();
            for ticket in pending {
                budget(
                    p.ledger
                        .finish(Duration::ZERO, ticket, false, None, Price::Unknown),
                )?;
            }
            p.ledger.discard_unpublished_review();
            budget(p.ledger.resume(p.ledger.profile(), Duration::ZERO))?;
            p
        } else {
            Progress {
                version: V1,
                run: RunId::new()?,
                operation: 0,
                attempt: RunId::new()?,
                space: false,
                frames: Default::default(),
                questions: vec![],
                models: vec![],
                ledger: Ledger::new(
                    profile,
                    0,
                    Request {
                        estimated_input: if profile == Profile::Quick {
                            10_000
                        } else {
                            50_000
                        },
                        max_output: 2048,
                        images: 0,
                    },
                    Duration::ZERO,
                ),
            }
        };
        Ok(Self {
            progress: Some(progress),
            path,
            clock: Some(Instant::now()),
            _lock: Some(lock),
            ..Default::default()
        })
    }

    pub fn begin_attempt(&mut self) -> Result<RunId> {
        self.gate()?;
        let id = RunId::new()?;
        self.progress.as_mut().unwrap().attempt = id;
        Ok(id)
    }

    pub fn progress(&self) -> &Progress {
        self.progress.as_ref().unwrap()
    }

    pub fn questions(&mut self) -> &mut Vec<crate::sampling::QuestionRecord> {
        &mut self.progress.as_mut().unwrap().questions
    }

    pub fn set_space(&mut self, active: bool) -> Result<()> {
        self.progress.as_mut().unwrap().space = active;
        self.persist()
    }

    fn now(&self) -> Duration {
        self.clock.unwrap().elapsed()
    }

    pub fn persist(&mut self) -> Result<()> {
        let now = self.now();
        let p = self.progress.as_mut().unwrap();
        let tick = budget(p.ledger.tick(now));
        recovery::save(&self.path, p)?;
        tick
    }

    fn poll(&mut self) -> Cancel {
        if let Some(input) = INPUT.get() {
            let mut input = input.lock().unwrap();
            // Bound input per turn so a long script cannot starve the child.
            for _ in 0..64 {
                let Ok(cmd) = input.rx.try_recv() else { break };
                match cmd.trim() {
                    "inspect" | "i" => self.inspect(),
                    "p" if !input.menu.is_empty() => input.menu.push_back(cmd),
                    "pause" | "p" if self.cancel == Cancel::Active => {
                        eprintln!("Pause requested");
                        self.cancel = Cancel::Pause;
                    }
                    "resume" if self.cancel == Cancel::Pause => {
                        eprintln!("Resume requested · waiting for checkpoint");
                        self.resume_requested = true;
                    }
                    "stop" | "s" if matches!(self.cancel, Cancel::Active | Cancel::Pause) => {
                        eprintln!("Stop requested");
                        self.cancel = Cancel::Stop;
                    }
                    _ => input.menu.push_back(cmd),
                }
            }
        }
        self.cancel
    }

    pub fn inspect(&self) {
        eprintln!("Inspect · latest progress");
        self.show();
    }

    pub fn wait_for_resume(&mut self) -> bool {
        self.live.paused = true;
        eprintln!("Paused at checkpoint. Type inspect, resume or stop");
        if self.resume_requested {
            return true;
        }
        loop {
            let cmd = line();
            match cmd.as_deref().map(str::trim) {
                Some("resume") => {
                    eprintln!("Resume requested");
                    return true;
                }
                Some("stop" | "s") | None => {
                    self.cancel = Cancel::Stop;
                    eprintln!("Stopped at checkpoint");
                    return false;
                }
                Some("inspect" | "i") => self.inspect(),
                _ => eprintln!("Paused. Type inspect, resume or stop"),
            }
        }
    }

    // Several optional consumers settle charges and check the gate before
    // examining the capture result. Retain the first safe reason until resume.
    pub(crate) fn halt_browser(&mut self, reason: &str) -> anyhow::Error {
        let message = match reason {
            "access_required: sign_in" => {
                "Sign-in prompt visible. Complete sign-in in Ego Lite, return control and explicitly resume."
            }
            "access_required: consent" => {
                "Consent prompt visible. Review your choices in Ego Lite, return control and explicitly resume."
            }
            "access_required: challenge" => {
                "Verification challenge detected. Complete the challenge in Ego Lite, return control and explicitly resume."
            }
            "access_required: denied" => {
                "Access denied. Check your permissions before choosing resume."
            }
            "access_required: rate_limit" => "Request rate limited. Wait before choosing resume.",
            "access_required" => {
                "Access is unclear. Inspect the page in Ego Lite and resume only when readable and back under agent control."
            }
            "ownership_lost" => {
                "Browser ownership lost. Return control in Ego Lite before choosing resume."
            }
            "unsafe_destination" | "unverified_navigation" => {
                "Destination could not be verified. Check the link before choosing resume."
            }
            _ => {
                "Could not verify the capture. Check Ego Lite and the page before choosing resume."
            }
        };
        self.cancel = Cancel::Halt;
        let first = *self.browser_stop.get_or_insert(message);
        anyhow::anyhow!("Ego Lite: {first}")
    }

    pub fn gate(&mut self) -> Result<()> {
        ensure!(self.progress.is_some(), "Resume the run first");
        if let Some(message) = self.browser_stop {
            anyhow::bail!("Ego Lite: {message}");
        }
        ensure!(
            self.poll() == Cancel::Active,
            "Dispatch halted: {:?}",
            self.cancel
        );
        Ok(())
    }

    pub fn dispatch(&mut self) -> Result<u64> {
        self.gate()?;
        let operation = &mut self.progress.as_mut().unwrap().operation;
        *operation = operation
            .checked_add(1)
            .context("Operation limit reached")?;
        if let Err(e) = self.persist() {
            self.cancel = Cancel::Halt;
            return Err(e);
        }
        Ok(self.progress().operation)
    }

    pub fn execute(
        &mut self,
        cmd: &mut Command,
        input: String,
        timeout: Duration,
        mut round: Option<&mut Round>,
    ) -> Result<Output> {
        let p = self.progress();
        let limit = p
            .ledger
            .profile()
            .limits()
            .active
            .saturating_sub(p.ledger.active());
        let deadline = Instant::now() + timeout.min(limit).min(self.retry_limit.unwrap_or(timeout));
        let mut last_save = Instant::now();
        let kind = if round.is_some() {
            "browser"
        } else if p.ledger.pending().next().is_some() {
            "model"
        } else {
            "local"
        };
        if self.live.task.is_empty() {
            self.live.task = "Verify checkpoint";
        }
        self.live.wait = Some((kind, last_save));
        self.show();
        let result = child::run(cmd, input, || {
            if Instant::now() >= deadline && self.cancel == Cancel::Active {
                eprintln!("Deadline exceeded. Stop requested");
                self.cancel = Cancel::Stop;
            }
            if self.cancel == Cancel::Active && last_save.elapsed() >= Duration::from_secs(1) {
                self.persist()?;
                last_save = Instant::now();
                self.show();
            }
            let cancel = self.poll();
            if let Some(r) = round.as_deref_mut() {
                r.poll(cancel, &mut self.live.player)?;
                if r.terminal() {
                    return Ok(true);
                }
            }
            Ok(cancel != Cancel::Active)
        });
        let result = result.and_then(|out| {
            let cancel = self.poll();
            if let Some(r) = &mut round {
                r.poll(cancel, &mut self.live.player)?;
            }
            Ok(out)
        });
        self.live.wait = None;
        if self.cancel != Cancel::Active {
            if let Some(r) = round {
                if r.cancelled {
                    eprintln!("Browser cancellation confirmed");
                } else {
                    eprintln!("Browser stop unconfirmed. No cleanup");
                    self.cancel = Cancel::Halt;
                }
            } else {
                eprintln!("Owned child stopped");
            }
            anyhow::bail!("Interrupted. Last checkpoint retained");
        }
        result
    }

    pub fn local(&mut self, cmd: &mut Command) -> Result<Output> {
        self.dispatch()?;
        self.execute(cmd, String::new(), Duration::from_secs(90), None)
    }

    pub fn ledger(&self) -> &Ledger {
        &self.progress().ledger
    }

    pub fn charge(&mut self, item: crate::budget::Research<'_>) -> Result<()> {
        self.gate()?;
        let now = self.now();
        budget(self.progress.as_mut().unwrap().ledger.charge(now, item))
    }

    pub fn model(
        &mut self,
        mut event: Dispatch,
        request: Request,
        final_check: Option<&dyn Fn(&str) -> bool>,
        invoke: impl FnOnce(&mut Self) -> Result<Response>,
    ) -> Result<String> {
        self.gate()?;
        let now = self.now();
        let p = self.progress.as_mut().unwrap();
        let key = event.key.as_str().to_owned();
        let cacheable = matches!(event.cache, Cache::Miss);
        if cacheable && let Some(answer) = self.answers.get(&key).cloned() {
            event.cache = Cache::Hit;
            event.elapsed_ms = Some(0);
            p.models.push(event);
            self.persist()?;
            return Ok(answer);
        }
        // Intermediate section reviews leave the terminal review reservation intact.
        let work = if final_check.is_some() {
            Work::Review
        } else {
            Work::Supplement(format!("operation-{}", p.operation + 1))
        };
        let ticket = budget(p.ledger.reserve(now, &[(work, request)]))?[0];
        event.ticket = Some(ticket);
        let index = p.models.len();
        p.models.push(event);
        self.dispatch()?;
        let start = Instant::now();
        let result = invoke(self);
        let now = self.now();
        let p = self.progress.as_mut().unwrap();
        p.models[index].elapsed_ms = Some(start.elapsed().as_millis() as u64);
        let accepted = result
            .as_ref()
            .is_ok_and(|r| final_check.is_none_or(|check| check(&r.text)));
        let settlement = budget(p.ledger.finish(
            now,
            ticket,
            accepted,
            result.as_ref().ok().and_then(|r| r.tokens),
            Price::Unknown,
        ));
        self.persist()?;
        settlement?;
        let answer = result?.text;
        if cacheable {
            self.answers.insert(key, answer.clone());
        }
        Ok(answer)
    }
}
