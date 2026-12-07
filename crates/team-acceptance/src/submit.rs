//! `submit`: signed changes in sequence, reconciled by sending the same bytes again.

use std::io::Write;
use std::thread::sleep;
use std::time::{Duration, Instant};

use vivac_team_client::{Backoff, Error, Session};
use vivac_team_core::transport::Verdict;

use crate::ledger::Ledger;
use crate::link::{error_name, retryable, Target};
use crate::log::{Field, Log};
use crate::plan::{self, Request};
use crate::signal;

/// How many `Conflict` answers one operation may get before the run gives
/// up on it. Other writers moving the revision cause them, and a few are
/// normal.
const MAX_CONFLICTS: u64 = 500;

/// The wait after a `Conflict` answer: random, up to a ceiling that starts
/// here, grows on each further conflict and stops at the cap. Writers that
/// lose the same race then stop retrying in step.
const BACKOFF_BASE: Duration = Duration::from_millis(5);
const BACKOFF_FACTOR: u32 = 2;
const BACKOFF_CAP: Duration = Duration::from_millis(200);

pub struct Settings {
    pub start: u64,
    pub count: u64,
    pub pause: Duration,
    /// How long the server may stay away before the run gives up.
    pub retry: Duration,
}

struct Run<'a> {
    target: &'a Target,
    settings: &'a Settings,
    log: &'a mut Log,
    ledger: Ledger,
    session: Option<Session>,
    opened: bool,
    admitted: u64,
    reconciled: u64,
    conflicts: u64,
    conflict_run: u64,
    peak_run: u64,
    backoff: Backoff,
    lost: u64,
    reconnects: u64,
    /// Requests signed so far, retries of the same bytes not counted.
    signed: u64,
    /// The message to give the person, once a fork has stopped the run.
    forked: Option<String>,
}

pub fn run(target: &Target, settings: &Settings, log: &mut Log) -> bool {
    let mut run = Run {
        target,
        settings,
        log,
        ledger: Ledger::new(settings.count as usize),
        session: None,
        opened: false,
        admitted: 0,
        reconciled: 0,
        conflicts: 0,
        conflict_run: 0,
        peak_run: 0,
        backoff: Backoff::new(BACKOFF_BASE, BACKOFF_FACTOR, BACKOFF_CAP),
        lost: 0,
        reconnects: 0,
        signed: 0,
        forked: None,
    };
    let result = run.sequence();
    run.finish(result)
}

impl Run<'_> {
    fn device(&self) -> Field {
        Field::from(self.target.device)
    }

    fn sequence(&mut self) -> Result<(), String> {
        for position in 0..self.settings.count as usize {
            if signal::stopped() {
                return Err("interrupted".to_owned());
            }
            self.operation(position)?;
            if !self.settings.pause.is_zero() {
                sleep(self.settings.pause);
            }
        }
        Ok(())
    }

    /// Takes one operation to an admission, however many connections that needs.
    fn operation(&mut self, position: usize) -> Result<(), String> {
        let index = self.settings.start + position as u64;
        let mut unresolved: Option<Request> = None;
        let mut conflicts = 0_u64;
        let mut unavailable_since: Option<Instant> = None;
        loop {
            if signal::stopped() {
                return Err("interrupted".to_owned());
            }
            self.ensure_session()?;
            let retried = unresolved.is_some();
            let request = match unresolved.take() {
                Some(request) => request,
                None => {
                    self.catch_up()?;
                    // The newest notice, whole: its revision and its digest together.
                    let Some(at) = self.session.as_ref().map(Session::newest) else {
                        continue;
                    };
                    self.signed += 1;
                    plan::build(
                        &self.target.identity,
                        &self.target.key,
                        self.target.device,
                        index,
                        at,
                    )?
                }
            };
            let Some(session) = self.session.as_mut() else {
                unresolved = Some(request);
                continue;
            };
            let started = Instant::now();
            let result = session.submit(
                plan::KIND,
                request.bytes.clone(),
                request.signature,
                self.target.request,
            );
            let micros = started.elapsed().as_micros() as u64;
            match result {
                Ok(Verdict::Admitted(notice)) => {
                    self.ledger
                        .admit(position, notice.revision, false)
                        .map_err(|fault| fault.to_string())?;
                    self.admitted += 1;
                    self.conflict_run = 0;
                    self.backoff.reset();
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("revision", Field::from(notice.revision)),
                        ("us", Field::from(micros)),
                        ("conflicts", Field::from(conflicts)),
                    ];
                    self.log.write("admitted", &fields);
                    return Ok(());
                }
                Ok(Verdict::ExactRetry(notice)) => {
                    if !retried {
                        return Err(format!(
                            "operation {index} was reported admitted before it was ever retried"
                        ));
                    }
                    self.ledger
                        .admit(position, notice.revision, true)
                        .map_err(|fault| fault.to_string())?;
                    self.admitted += 1;
                    self.reconciled += 1;
                    self.conflict_run = 0;
                    self.backoff.reset();
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("revision", Field::from(notice.revision)),
                        ("us", Field::from(micros)),
                    ];
                    self.log.write("reconciled", &fields);
                    return Ok(());
                }
                Ok(Verdict::Conflict(notice)) => {
                    self.ledger
                        .observe(notice.revision)
                        .map_err(|fault| fault.to_string())?;
                    conflicts += 1;
                    self.conflicts += 1;
                    self.conflict_run += 1;
                    self.peak_run = self.peak_run.max(self.conflict_run);
                    let wait = self.backoff.next_wait();
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("revision", Field::from(notice.revision)),
                        ("retried", Field::from(retried)),
                        ("wait_us", Field::from(wait.as_micros() as u64)),
                    ];
                    self.log.write("conflict", &fields);
                    if conflicts > MAX_CONFLICTS {
                        return Err(format!("operation {index} met {MAX_CONFLICTS} conflicts"));
                    }
                    sleep(wait);
                }
                Ok(Verdict::Refused(notice)) => {
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("revision", Field::from(notice.revision)),
                    ];
                    self.log.write("refused", &fields);
                    return Err(format!("operation {index} was refused"));
                }
                Ok(Verdict::Unavailable(notice)) => {
                    self.ledger
                        .observe(notice.revision)
                        .map_err(|fault| fault.to_string())?;
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("revision", Field::from(notice.revision)),
                    ];
                    self.log.write("unavailable", &fields);
                    let since = *unavailable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= self.settings.retry {
                        return Err(format!("operation {index} stayed unavailable"));
                    }
                    sleep(Duration::from_millis(200));
                }
                Ok(Verdict::CommitUnknown) => {
                    self.lost += 1;
                    let fields = [("device", self.device()), ("index", Field::from(index))];
                    self.log.write("unknown", &fields);
                    // The server closes every session after code 5.
                    self.session = None;
                    unresolved = Some(request);
                }
                Err(Error::Fork) => {
                    // Stop: no rebuild and no new signature, whatever the cause.
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("signed_revision", Field::from(request.at.revision)),
                        ("signed", Field::from(self.signed)),
                    ];
                    self.log.write("fork", &fields);
                    self.session = None;
                    let message = format!(
                        "the server reported a different history for revision {} than the one operation {index} was signed for; the cause cannot be settled from this side, and nothing was signed again",
                        request.at.revision
                    );
                    self.forked = Some(message.clone());
                    return Err(message);
                }
                Err(error) => {
                    self.lost += 1;
                    let fields = [
                        ("device", self.device()),
                        ("index", Field::from(index)),
                        ("error", Field::from(error_name(&error))),
                    ];
                    self.log.write("lost", &fields);
                    self.session = None;
                    if !retryable(&error) {
                        return Err(format!("operation {index} failed: {error}"));
                    }
                    unresolved = Some(request);
                }
            }
        }
    }

    /// Takes in the newest revision the server announced, so a fresh request
    /// expects it instead of one that other writers have already passed.
    fn catch_up(&mut self) -> Result<(), String> {
        let Some(session) = self.session.as_mut() else {
            return Ok(());
        };
        match session.poll(Duration::from_millis(1)) {
            Ok(Some(notice)) => self
                .ledger
                .observe(notice.revision)
                .map_err(|fault| fault.to_string()),
            Ok(None) => Ok(()),
            Err(error) => {
                self.session = None;
                if retryable(&error) {
                    Ok(())
                } else {
                    Err(format!("the session failed: {error}"))
                }
            }
        }
    }

    /// Opens a session when there is none, trying again until `retry`
    /// has passed.
    fn ensure_session(&mut self) -> Result<(), String> {
        if self.session.is_some() {
            return Ok(());
        }
        let limit = Instant::now() + self.settings.retry;
        let mut attempt = 0_u64;
        loop {
            if signal::stopped() {
                return Err("interrupted".to_owned());
            }
            attempt += 1;
            match self.target.open() {
                Ok(session) => {
                    let opening = session.opening();
                    self.ledger
                        .observe(opening.revision)
                        .map_err(|fault| fault.to_string())?;
                    let reconnect = self.opened;
                    if reconnect {
                        self.reconnects += 1;
                    }
                    self.opened = true;
                    let fields = [
                        ("device", self.device()),
                        ("revision", Field::from(opening.revision)),
                        ("attempts", Field::from(attempt)),
                        ("reconnect", Field::from(reconnect)),
                    ];
                    self.log.write("session", &fields);
                    self.session = Some(session);
                    return Ok(());
                }
                Err(error) => {
                    let fields = [
                        ("device", self.device()),
                        ("attempt", Field::from(attempt)),
                        ("error", Field::from(error_name(&error))),
                    ];
                    self.log.write("connect-failed", &fields);
                    if !retryable(&error) || Instant::now() >= limit {
                        return Err(format!("cannot open a session: {error}"));
                    }
                    sleep(Duration::from_millis((100 * attempt).min(500)));
                }
            }
        }
    }

    /// The revision the server reports after the last operation.
    fn final_revision(&mut self) -> Result<u64, String> {
        self.ensure_session()?;
        let session = self.session.as_mut().ok_or("no session")?;
        let notice = session
            .query()
            .map_err(|error| format!("the final query failed: {error}"))?;
        Ok(notice.revision)
    }

    fn finish(mut self, result: Result<(), String>) -> bool {
        let mut ok = result.is_ok();
        if let Err(reason) = &result {
            self.log
                .write("halt", &[("reason", Field::from(reason.as_str()))]);
        }
        let mut last = self.ledger.highest();
        if ok {
            match self.final_revision() {
                Ok(revision) => {
                    last = revision;
                    for fault in self.ledger.finish(revision) {
                        ok = false;
                        self.log
                            .write("fault", &[("detail", Field::from(fault.to_string()))]);
                    }
                }
                Err(reason) => {
                    ok = false;
                    self.log.write("halt", &[("reason", Field::from(reason))]);
                }
            }
        }
        let fields = [
            ("ok", Field::from(ok)),
            ("device", self.device()),
            ("planned", Field::from(self.settings.count)),
            ("admitted", Field::from(self.admitted)),
            ("reconciled", Field::from(self.reconciled)),
            ("conflicts", Field::from(self.conflicts)),
            ("longest_conflicts", Field::from(self.peak_run)),
            ("lost", Field::from(self.lost)),
            ("reconnects", Field::from(self.reconnects)),
            ("final_revision", Field::from(last)),
            ("signed", Field::from(self.signed)),
            ("fork", Field::from(self.forked.is_some())),
        ];
        self.log.write("summary", &fields);
        if let Some(message) = &self.forked {
            let _ = writeln!(std::io::stderr(), "vivac-team-acceptance: {message}");
        }
        if let Some(session) = self.session.take() {
            session.close();
        }
        ok && !self.log.failed()
    }
}
