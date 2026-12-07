//! The self-check of a `submit` run: every planned operation is admitted
//! exactly once, and no revision the server reported ever went down.

use std::fmt;

#[derive(Debug, Eq, PartialEq)]
pub enum Fault {
    /// A durable revision lower than one already seen.
    Lowered { seen: u64, highest: u64 },
    /// An operation reported admitted a second time.
    Duplicate { position: usize },
    /// This client's admissions must grow in the order it sent them.
    OutOfOrder { position: usize, revision: u64 },
    /// A historical checkpoint above every revision seen.
    Beyond { position: usize, revision: u64 },
    /// An operation that was never admitted.
    Missing { position: usize },
    /// The final revision is below one the server reported before.
    Behind { revision: u64, highest: u64 },
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lowered { seen, highest } => {
                write!(out, "revision {seen} after revision {highest}")
            }
            Self::Duplicate { position } => {
                write!(out, "operation {position} was admitted more than once")
            }
            Self::OutOfOrder { position, revision } => write!(
                out,
                "operation {position} was admitted at revision {revision}, not after the one before it"
            ),
            Self::Beyond { position, revision } => write!(
                out,
                "operation {position} reports revision {revision}, above every revision seen"
            ),
            Self::Missing { position } => write!(out, "operation {position} was never admitted"),
            Self::Behind { revision, highest } => {
                write!(out, "final revision {revision} is below revision {highest}")
            }
        }
    }
}

pub struct Ledger {
    admitted: Vec<Option<u64>>,
    highest: u64,
    last: u64,
}

impl Ledger {
    pub fn new(planned: usize) -> Self {
        Self {
            admitted: vec![None; planned],
            highest: 0,
            last: 0,
        }
    }

    /// The highest durable revision seen so far.
    pub fn highest(&self) -> u64 {
        self.highest
    }

    /// A revision from `Session`, `Advanced` or an `Outcome` other than codes 1 and 5.
    pub fn observe(&mut self, revision: u64) -> Result<(), Fault> {
        if revision < self.highest {
            return Err(Fault::Lowered {
                seen: revision,
                highest: self.highest,
            });
        }
        self.highest = revision;
        Ok(())
    }

    /// The operation at `position` was admitted at `revision`. With `exact`
    /// the answer was code 1, whose revision is the checkpoint of the
    /// admission and so may be below the current one.
    pub fn admit(&mut self, position: usize, revision: u64, exact: bool) -> Result<(), Fault> {
        if self.admitted[position].is_some() {
            return Err(Fault::Duplicate { position });
        }
        if exact {
            if revision > self.highest {
                return Err(Fault::Beyond { position, revision });
            }
        } else {
            self.observe(revision)?;
        }
        if revision <= self.last {
            return Err(Fault::OutOfOrder { position, revision });
        }
        self.last = revision;
        self.admitted[position] = Some(revision);
        Ok(())
    }

    /// What the run got wrong, given the revision the server reports after
    /// the last operation. Nothing means the run passed.
    pub fn finish(&self, revision: u64) -> Vec<Fault> {
        let mut faults: Vec<Fault> = self
            .admitted
            .iter()
            .enumerate()
            .filter(|(_, revision)| revision.is_none())
            .map(|(position, _)| Fault::Missing { position })
            .collect();
        if revision < self.highest {
            faults.push(Fault::Behind {
                revision,
                highest: self.highest,
            });
        }
        faults
    }
}
