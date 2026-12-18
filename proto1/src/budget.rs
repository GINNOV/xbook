//! Run-wide accounting. One owner (or one shared mutex) admits work before dispatch.
//! Persist the ledger at a checkpoint, never the process-local monotonic clock.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Profile {
    Quick,
    #[default]
    Deep,
    Comprehensive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub comments: u32,
    pub pages: u32,
    pub depth: u32,
    pub candidates: u32,
    pub images: u32,
    pub kept_per_topic: u32,
    pub retries: u32,
    pub recovery: Duration,
    pub extra_edits: u32,
    pub calls: u32,
    pub tokens: u64,
    pub active: Duration,
    pub annotations: bool,
    pub freshness: bool,
}

impl Profile {
    /// Initial engineering parameters for the benchmark suite.
    pub fn limits(self) -> Limits {
        let i = self as usize;
        Limits {
            comments: [10, 30, 30][i],
            pages: [3, 8, 8][i],
            depth: [1, 2, 2][i],
            candidates: [8, 40, 100][i],
            images: [4, 20, 40][i],
            kept_per_topic: [1, 2, 4][i],
            retries: [1, 2, 3][i],
            recovery: Duration::from_secs([60, 180, 360][i]),
            extra_edits: [1, 2, 3][i],
            calls: [16, 64, 128][i],
            tokens: [60_000, 240_000, 480_000][i],
            active: Duration::from_secs([8, 25, 50][i] * 60),
            annotations: self != Self::Quick,
            freshness: self != Self::Quick,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Work {
    Transcript(u32),
    Required(String),
    Supplement(String),
    Annotation(String),
    Freshness(String),
    Review,
}

impl Work {
    fn mandatory(&self) -> bool {
        matches!(self, Self::Transcript(_) | Self::Required(_) | Self::Review)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub estimated_input: u64,
    pub max_output: u64,
    pub images: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tokens {
    Estimated,
    Reported { input: u64, output: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Price {
    Unknown,
    EstimatedMicrousd(u64),
    ReportedMicrousd(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket(usize);

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub work: Work,
    pub request: Request,
    pub tokens: Tokens,
    pub price: Price,
    /// None means dispatched with no result yet. A failed call still costs usage.
    pub succeeded: Option<bool>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub calls: u32,
    pub tokens: u64,
    pub images: u32,
}

impl Usage {
    fn add(&mut self, input: u64, output: u64, images: u32) {
        self.calls += 1;
        self.tokens = self.tokens.saturating_add(input).saturating_add(output);
        self.images = self.images.saturating_add(images);
    }

    fn reserve(&mut self, request: Request) {
        self.add(request.estimated_input, request.max_output, request.images);
    }

    fn fits(&self, limits: Limits) -> bool {
        self.calls <= limits.calls && self.tokens <= limits.tokens && self.images <= limits.images
    }
}

pub enum Research<'a> {
    Comments(u32),
    Page {
        depth: u32,
    },
    Candidates(u32),
    Keep(&'a str),
    Retry(&'a str),
    /// Reserve before waiting. The next clock reading charges actual active time.
    Recovery(Duration),
    ExtraEdit,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ResearchUsage {
    comments: u32,
    pages: u32,
    #[serde(default)]
    targets: BTreeSet<String>,
    candidates: u32,
    kept: BTreeMap<String, u32>,
    retries: BTreeMap<String, u32>,
    recovery: Duration,
    extra_edits: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    SkipOptional,
    CheckpointRequired,
    Paused,
    InvalidClock,
    InvalidWork,
    AlreadyStartedOrDone,
    NotReadyForReview,
    InvalidTicket,
    HigherProfileRequired,
}

type Result<T> = std::result::Result<T, Denied>;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    profile: Profile,
    review: Request,
    transcript_parts: u32,
    required: BTreeSet<Work>,
    attempts: Vec<Attempt>,
    research: ResearchUsage,
    active: Duration,
    #[serde(skip)]
    last_tick: Option<Duration>,
    incomplete: bool,
}

impl Ledger {
    /// Supply the number of ALL available transcript parts (zero if unavailable).
    /// The review hold is included in every admission decision from creation.
    pub fn new(profile: Profile, transcript_parts: u32, review: Request, now: Duration) -> Self {
        let mut ledger = Self {
            profile,
            review,
            transcript_parts,
            required: BTreeSet::new(),
            attempts: Vec::new(),
            research: ResearchUsage::default(),
            active: Duration::ZERO,
            last_tick: Some(now),
            incomplete: false,
        };
        let _ = ledger.check_capacity();
        ledger
    }

    pub fn profile(&self) -> Profile {
        self.profile
    }
    pub fn incomplete(&self) -> bool {
        self.incomplete
    }
    pub fn candidates_used(&self) -> u32 {
        self.research.candidates
    }

    pub fn kept(&self, topic: &str) -> u32 {
        self.research.kept.get(topic).copied().unwrap_or_default()
    }

    pub fn active(&self) -> Duration {
        self.active
    }
    pub fn attempts(&self) -> &[Attempt] {
        &self.attempts
    }

    pub fn valid_usage(&self, tickets: impl Iterator<Item = Ticket>) -> bool {
        let limits = self.profile.limits();
        let used = &self.research;
        tickets.eq((0..self.attempts.len()).map(Ticket))
            && used.comments <= limits.comments
            && used.pages <= limits.pages
            && used.targets.len() <= used.pages as usize
            && used.candidates <= limits.candidates
            && used.kept.values().all(|n| *n <= limits.kept_per_topic)
            && used.retries.values().all(|n| *n <= limits.retries)
            && used.recovery <= limits.recovery
            && used.extra_edits <= limits.extra_edits
    }

    /// On restore, reconcile interrupted dispatches before retrying them.
    pub fn pending(&self) -> impl Iterator<Item = (Ticket, &Attempt)> {
        self.attempts
            .iter()
            .enumerate()
            .filter(|(_, a)| a.succeeded.is_none())
            .map(|(i, a)| (Ticket(i), a))
    }

    // A final ownership check or stage commit can fail after a passing verdict.
    // On restore that draft is gone. Keep its charge and require a new review.
    pub fn discard_unpublished_review(&mut self) {
        if let Some(last) = self.attempts.last_mut()
            && last.work == Work::Review
            && last.succeeded == Some(true)
        {
            last.succeeded = Some(false);
        }
    }

    pub fn reviewed(&self) -> bool {
        !self.incomplete
            && self
                .attempts
                .iter()
                .any(|a| a.work == Work::Review && a.succeeded == Some(true))
    }

    pub fn usage(&self) -> Usage {
        let mut usage = Usage::default();
        for a in &self.attempts {
            match a.tokens {
                Tokens::Estimated => usage.reserve(a.request),
                Tokens::Reported { input, output } => usage.add(input, output, a.request.images),
            }
        }
        usage
    }

    fn attempts_exhausted(&self, work: &Work) -> bool {
        self.attempts.iter().filter(|a| &a.work == work).count()
            > self.profile.limits().retries as usize
    }

    fn started_or_done(&self, work: &Work) -> bool {
        self.attempts
            .iter()
            .any(|a| &a.work == work && a.succeeded != Some(false))
    }

    pub fn with_review(&self) -> Usage {
        let mut usage = self.usage();
        if !self.started_or_done(&Work::Review) {
            usage.reserve(self.review);
        }
        usage
    }

    fn checkpoint(&mut self) -> Denied {
        self.incomplete = true;
        self.last_tick = None;
        Denied::CheckpointRequired
    }

    fn check_capacity(&mut self) -> Result<()> {
        let limits = self.profile.limits();
        if self.incomplete || self.active > limits.active || !self.with_review().fits(limits) {
            Err(self.checkpoint())
        } else {
            Ok(())
        }
    }

    /// Use monotonic elapsed time, including provider, browser and recovery waits.
    pub fn tick(&mut self, now: Duration) -> Result<()> {
        if self.incomplete {
            return Err(Denied::CheckpointRequired);
        }
        self.advance(now)?;
        self.check_capacity()
    }

    fn advance(&mut self, now: Duration) -> Result<()> {
        let last = self.last_tick.ok_or(Denied::Paused)?;
        let elapsed = now.checked_sub(last).ok_or(Denied::InvalidClock)?;
        self.active = self.active.saturating_add(elapsed);
        self.last_tick = Some(now);
        Ok(())
    }

    pub fn pause(&mut self, now: Duration) -> Result<()> {
        self.tick(now)?;
        self.last_tick = None;
        Ok(())
    }

    /// Restored ledgers always start paused. No automatic changes of profile.
    pub fn resume(&mut self, profile: Profile, now: Duration) -> Result<()> {
        if self.last_tick.is_some() {
            return Err(Denied::InvalidWork);
        }
        if profile < self.profile || (self.incomplete && profile == self.profile) {
            return Err(Denied::HigherProfileRequired);
        }
        self.profile = profile;
        self.last_tick = Some(now);
        self.incomplete = false;
        self.check_capacity()
    }

    fn deny(&mut self, mandatory: bool) -> Denied {
        if mandatory {
            self.checkpoint()
        } else {
            Denied::SkipOptional
        }
    }

    // A resumed stage may repeat an interrupted page. It must pay recovery
    // instead of either refunding pages or spending a second distinct slot.
    pub fn reserve_page(
        &mut self,
        now: Duration,
        key: &str,
        depth: u32,
        cap: usize,
    ) -> Result<Option<Duration>> {
        if depth == 0 || depth > self.profile.limits().depth || cap == 0 {
            return Err(Denied::SkipOptional);
        }
        if self.research.targets.contains(key) {
            return self.reserve_frame(now, Some(key)).map(Some);
        }
        if self.research.pages as usize >= cap {
            return Err(Denied::SkipOptional);
        }
        self.charge(now, Research::Page { depth })?;
        self.research.targets.insert(key.into());
        Ok(None)
    }

    /// One browser attempt at a time. Persist the reservation before dispatch
    /// so a crash cannot reset the run's recovery allowance.
    pub fn reserve_frame(&mut self, now: Duration, retry: Option<&str>) -> Result<Duration> {
        self.tick(now)?;
        let limits = self.profile.limits();
        let wait = limits
            .recovery
            .saturating_sub(self.research.recovery)
            .min(limits.active.saturating_sub(self.active))
            // Leave room for setup and final checks in the 120s browser round.
            .min(Duration::from_secs(105));
        if let Some(target) = retry {
            if wait.as_millis() == 0 {
                return Err(Denied::SkipOptional);
            }
            self.charge(now, Research::Retry(target))?;
        }
        self.charge(now, Research::Recovery(wait))?;
        Ok(wait)
    }

    pub fn settle_frame(&mut self, reserved: Duration, spent: Duration) {
        self.research.recovery -= reserved.saturating_sub(spent);
    }

    /// Independent research caps. Retry counts here apply to non-model targets only.
    pub fn charge(&mut self, now: Duration, item: Research<'_>) -> Result<()> {
        self.tick(now)?;
        if self.started_or_done(&Work::Review) {
            return Err(Denied::InvalidWork);
        }
        let limits = self.profile.limits();
        if self.active >= limits.active {
            return Err(Denied::SkipOptional);
        }
        let used = &mut self.research;
        let (counter, amount, max) = match item {
            Research::Comments(n) => (&mut used.comments, n, limits.comments),
            Research::Page { depth } if depth <= limits.depth => (&mut used.pages, 1, limits.pages),
            Research::Page { .. } => return Err(Denied::SkipOptional),
            Research::Candidates(n) => (&mut used.candidates, n, limits.candidates),
            Research::Keep(topic) => (
                used.kept.entry(topic.into()).or_default(),
                1,
                limits.kept_per_topic,
            ),
            Research::Retry(target) => (
                used.retries.entry(target.into()).or_default(),
                1,
                limits.retries,
            ),
            Research::ExtraEdit => (&mut used.extra_edits, 1, limits.extra_edits),
            Research::Recovery(wait) => {
                if wait > limits.recovery.saturating_sub(used.recovery)
                    || wait > limits.active.saturating_sub(self.active)
                {
                    return Err(Denied::SkipOptional);
                }
                used.recovery += wait;
                return Ok(());
            }
        };
        if amount > max.saturating_sub(*counter) {
            return Err(Denied::SkipOptional);
        }
        *counter += amount;
        Ok(())
    }

    fn ready_for_review(&self) -> bool {
        let completed = self
            .attempts
            .iter()
            .filter(|a| matches!(a.work, Work::Transcript(_)) && a.succeeded == Some(true))
            .count();
        completed == self.transcript_parts as usize
            && self.required.is_empty()
            && self.pending().next().is_none()
    }

    pub fn reserve_review(&mut self, now: Duration) -> Result<Ticket> {
        self.reserve(now, &[(Work::Review, self.review)])
            .map(|tickets| tickets[0])
    }

    /// Submit mandatory and optional batches separately, so a declined supplement
    /// can never mask a required call. Release the lock before I/O.
    pub fn reserve(&mut self, now: Duration, batch: &[(Work, Request)]) -> Result<Vec<Ticket>> {
        self.tick(now)?;
        if batch.is_empty() || self.started_or_done(&Work::Review) {
            return Err(Denied::InvalidWork);
        }
        let limits = self.profile.limits();
        let mandatory = batch[0].0.mandatory();
        if batch.iter().any(|(work, _)| work.mandatory() != mandatory) {
            return Err(Denied::InvalidWork);
        }
        let mut projected = self.with_review();
        let mut seen = BTreeSet::new();
        for (work, request) in batch {
            if !seen.insert(work) || self.started_or_done(work) {
                return Err(Denied::AlreadyStartedOrDone);
            }
            match work {
                Work::Review => {
                    if batch.len() != 1 {
                        return Err(Denied::InvalidWork);
                    }
                    // Replace the hold with the actual review request, never charge both.
                    projected = self.usage();
                    projected.reserve(*request);
                    if !self.ready_for_review() {
                        return Err(Denied::NotReadyForReview);
                    }
                }
                Work::Transcript(i) if *i >= self.transcript_parts => {
                    return Err(Denied::InvalidWork);
                }
                Work::Annotation(_) if !limits.annotations => return Err(Denied::SkipOptional),
                Work::Freshness(_) if !limits.freshness => return Err(Denied::SkipOptional),
                _ => projected.reserve(*request),
            }
            if self.attempts_exhausted(work) {
                return Err(self.deny(mandatory));
            }
        }
        self.required.extend(
            seen.into_iter()
                .filter(|w| matches!(w, Work::Required(_)))
                .cloned(),
        );
        if self.active >= limits.active || !projected.fits(limits) {
            return Err(self.deny(mandatory));
        }
        let start = self.attempts.len();
        self.attempts
            .extend(batch.iter().map(|(work, request)| Attempt {
                work: work.clone(),
                request: *request,
                tokens: Tokens::Estimated,
                price: Price::Unknown,
                succeeded: None,
            }));
        Ok((start..self.attempts.len()).map(Ticket).collect())
    }

    /// Settle once, even on failure. Missing usage keeps the conservative estimate.
    pub fn finish(
        &mut self,
        now: Duration,
        ticket: Ticket,
        succeeded: bool,
        reported: Option<(u64, u64)>,
        price: Price,
    ) -> Result<()> {
        if self
            .attempts
            .get(ticket.0)
            .is_none_or(|a| a.succeeded.is_some())
        {
            return Err(Denied::InvalidTicket);
        }
        if self.last_tick.is_some() {
            self.advance(now)?;
        }
        let a = &mut self.attempts[ticket.0];
        if let Some((input, output)) = reported {
            a.tokens = Tokens::Reported { input, output };
        }
        a.price = price;
        a.succeeded = Some(succeeded);
        if succeeded {
            self.required.remove(&a.work);
        } else if a.work.mandatory() {
            let work = a.work.clone();
            if self.attempts_exhausted(&work) {
                return Err(self.checkpoint());
            }
        }
        self.check_capacity()
    }
}
