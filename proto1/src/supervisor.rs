mod child;
pub mod recovery;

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
static INPUT: OnceLock<Mutex<mpsc::Receiver<String>>> = OnceLock::new();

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
        Mutex::new(rx)
    });
}

pub fn line() -> Option<String> {
    INPUT.get()?.lock().unwrap().recv().ok()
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
}

#[derive(Debug, Default)]
pub struct Supervisor {
    progress: Option<Progress>,
    path: PathBuf,
    clock: Option<Instant>,
    pub cancel: Cancel,
    _lock: Option<std::fs::File>,
}

fn budget<T>(r: Result<T, crate::budget::Denied>) -> Result<T> {
    r.map_err(|e| anyhow::anyhow!("Run budget: {e:?}"))
}

impl Supervisor {
    pub fn open(root: &Path, resume: Option<RunId>) -> Result<Self> {
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join(".lock"))?;
        lock.try_lock().context("Run already active")?;
        let path = root.join(".jobs.json");
        let progress = if let Some(run) = resume {
            let mut p: Progress = recovery::load(&path)?;
            ensure!(p.run == run, "Checkpoint run changed");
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
            budget(p.ledger.resume(p.ledger.profile(), Duration::ZERO))?;
            p
        } else {
            Progress {
                version: V1,
                run: RunId::new()?,
                operation: 0,
                attempt: RunId::new()?,
                space: false,
                ledger: Ledger::new(
                    Profile::Deep,
                    0,
                    Request {
                        estimated_input: 50_000,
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
        if self.cancel == Cancel::Active
            && let Some(input) = INPUT.get()
        {
            let rx = input.lock().unwrap();
            while let Ok(cmd) = rx.try_recv() {
                match cmd.trim() {
                    "pause" | "p" => {
                        eprintln!("Pause requested");
                        self.cancel = Cancel::Pause;
                        break;
                    }
                    "stop" | "s" => {
                        eprintln!("Stop requested");
                        self.cancel = Cancel::Stop;
                        break;
                    }
                    _ => {}
                }
            }
        }
        self.cancel
    }

    pub fn gate(&mut self) -> Result<()> {
        ensure!(self.progress.is_some(), "Resume the run first");
        ensure!(
            self.poll() == Cancel::Active,
            "Dispatch halted: {:?}",
            self.cancel
        );
        Ok(())
    }

    pub fn dispatch(&mut self) -> Result<u64> {
        self.gate()?;
        self.progress.as_mut().unwrap().operation += 1;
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
        let deadline = Instant::now() + timeout.min(limit);
        let mut last_save = Instant::now();
        let result = child::run(cmd, input, || {
            if Instant::now() >= deadline && self.cancel == Cancel::Active {
                eprintln!("Deadline exceeded. Stop requested");
                self.cancel = Cancel::Stop;
            }
            if self.cancel == Cancel::Active && last_save.elapsed() >= Duration::from_secs(1) {
                self.persist()?;
                last_save = Instant::now();
            }
            let cancel = self.poll();
            if let Some(r) = round.as_deref_mut() {
                r.poll(cancel)?;
                if r.terminal() {
                    return Ok(true);
                }
            }
            Ok(cancel != Cancel::Active)
        });
        let result = result.and_then(|out| {
            let cancel = self.poll();
            if let Some(r) = &mut round {
                r.poll(cancel)?;
            }
            Ok(out)
        });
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

    pub fn model(&mut self, cmd: &mut Command, input: String, images: usize) -> Result<Output> {
        self.gate()?;
        let now = self.now();
        let p = self.progress.as_mut().unwrap();
        let request = Request {
            estimated_input: input.len().div_ceil(4) as u64,
            max_output: 4096,
            images: images as u32,
        };
        let work = Work::Supplement(format!("operation-{}", p.operation + 1));
        let ticket = budget(p.ledger.reserve(now, &[(work, request)]))?[0];
        self.dispatch()?;
        let out = self.execute(cmd, input, Duration::from_secs(300), None);
        let now = self.now();
        budget(self.progress.as_mut().unwrap().ledger.finish(
            now,
            ticket,
            out.as_ref().is_ok_and(|o| o.status.success()),
            None,
            Price::Unknown,
        ))?;
        self.persist()?;
        out
    }
}
