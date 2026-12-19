//! Removing saved copies, so they do not fill the disk.

use std::fmt;
use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use crate::clock;
use crate::copy::human;
use crate::error::{Context, Error, Result};
use crate::manifest::State;
use crate::store::Store;

const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Records when automatic cleanup last ran. Its name is not an action ID, so
/// the rest of the store ignores it.
const LAST_RUN: &str = "last-cleanup";

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub max_age: Duration,
    pub max_total_bytes: u64,
    /// Finishing an action at least this big triggers a cleanup at once.
    pub big_action_bytes: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            max_age: 7 * DAY,
            max_total_bytes: 5 << 30,
            big_action_bytes: 256 << 20,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Total {
    pub actions: usize,
    pub bytes: u64,
}

impl Total {
    fn add(&mut self, bytes: u64) {
        self.actions += 1;
        self.bytes += bytes;
    }
}

impl fmt::Display for Total {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plural = if self.actions == 1 { "" } else { "s" };
        write!(
            f,
            "{} saved action{plural} ({})",
            self.actions,
            human(self.bytes)
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    pub removed: Total,
    pub kept: Total,
}

/// Cleans up after a command, but seldom: listing every action takes time, and
/// this runs inside the user's `rm`. `id` is the action that just finished.
pub fn automatic(store: &Store, id: &str, policy: Policy, now: SystemTime) -> Result<()> {
    let stamp = store.actions_dir().join(LAST_RUN);
    let last_run = fs::metadata(&stamp).and_then(|m| m.modified()).ok();
    // A time in the future means the clock was changed. Run, to be safe.
    let recent = last_run.is_some_and(|t| now.duration_since(t).is_ok_and(|age| age < HOUR));
    let big = || {
        let action = store.load(id);
        action.is_ok_and(|a| a.stored_bytes() >= policy.big_action_bytes)
    };
    if recent && !big() {
        return Ok(());
    }
    if gc(store, policy, now)?.is_some() {
        File::create(&stamp)
            .and_then(|f| f.set_modified(now))
            .context(|| "record the cleanup".to_owned())?;
    }
    Ok(())
}

/// Removes what is too old, then the oldest actions while the total is too
/// big. Returns `None` if another terminal is using the store.
pub fn gc(store: &Store, policy: Policy, now: SystemTime) -> Result<Option<Report>> {
    let Some(_lock) = store.try_own()? else {
        return Ok(None);
    };
    // IDs start with the time, so comparing them as text compares their age.
    let before = |age: Duration| clock::action_id(now.checked_sub(age).unwrap_or(now));
    let too_old = before(policy.max_age);
    let yesterday = before(DAY);

    let mut report = Report::default();
    // Candidates for the size rule: whether it is still useful, ID, size.
    let mut removable = Vec::new();
    let mut newest = true;
    for id in store.all_ids()? {
        let action = store.load(&id);
        let bytes = action.as_ref().map_or(0, |a| a.stored_bytes());
        // No record means a save was killed halfway. It cannot be one that is
        // still going, because that would hold the lock.
        let half_saved = matches!(action, Err(Error::NoSuchAction(_)));
        if id < too_old || half_saved {
            store.remove(&id)?;
            report.removed.add(bytes);
            continue;
        }
        report.kept.add(bytes);
        if let Ok(action) = action {
            // Its command may still be running and need the copies.
            let maybe_running = action.state == State::Started && id >= yesterday;
            let undone = action.state == State::Undone;
            // The latest action that can be undone is why the user has us.
            let is_newest = !undone && std::mem::take(&mut newest);
            if !maybe_running && !is_newest {
                removable.push((!undone, id, bytes));
            }
        }
    }

    // Already undone first, then oldest first.
    removable.sort_unstable();
    for (_, id, bytes) in removable {
        if report.kept.bytes <= policy.max_total_bytes {
            break;
        }
        // Removing it would not free anything.
        if bytes == 0 {
            continue;
        }
        store.remove(&id)?;
        report.removed.add(bytes);
        report.kept.actions -= 1;
        report.kept.bytes -= bytes;
    }
    Ok(Some(report))
}

/// Everything in the store right now.
pub fn total(store: &Store) -> Result<Total> {
    let mut total = Total::default();
    for id in store.all_ids()? {
        total.add(store.load(&id).map_or(0, |a| a.stored_bytes()));
    }
    Ok(total)
}

/// Removes every action. Returns `None` if another terminal is using the store.
pub fn purge(store: &Store) -> Result<Option<Total>> {
    let Some(_lock) = store.try_own()? else {
        return Ok(None);
    };
    let mut removed = Total::default();
    for id in store.all_ids()? {
        let bytes = store.load(&id).map_or(0, |a| a.stored_bytes());
        store.remove(&id)?;
        removed.add(bytes);
    }
    Ok(Some(removed))
}
