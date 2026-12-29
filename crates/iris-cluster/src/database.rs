//! Which timeline of the database is the newest (spec 032).
//!
//! PostgreSQL raises the timeline with each promotion. A primary with a lower one than a node
//! has ever seen is outdated. Each node stores what it has seen, and the nodes tell each other.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use iris_core::DomainError;
use serde::{Deserialize, Serialize};

const FILE: &str = "database.json";
/// A primary that was seen longer ago may be gone.
const SEEN_RECENTLY: Duration = Duration::from_secs(10);

/// What a node knows of one database.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub timeline: i32,
    /// An administrator has promoted it on this node, so no other node has to confirm it.
    #[serde(default)]
    pub decided: bool,
}

impl Known {
    fn merged(self, other: Self) -> Self {
        match self.timeline.cmp(&other.timeline) {
            std::cmp::Ordering::Greater => self,
            std::cmp::Ordering::Less => other,
            std::cmp::Ordering::Equal => Self {
                timeline: self.timeline,
                decided: self.decided || other.decided,
            },
        }
    }
}

/// By the system identifier of the database, which all copies share.
type All = BTreeMap<String, Known>;

/// The stored timelines of this node.
#[derive(Debug)]
pub struct Timelines {
    path: PathBuf,
    all: Mutex<All>,
    /// The timeline of the primary that this node reached last.
    seen: Mutex<Option<(i32, Instant)>>,
}

fn failed(path: &Path, what: &str, e: impl std::fmt::Display) -> DomainError {
    DomainError::dependency(format!("{} cannot be {what}: {e}", path.display()))
}

impl Timelines {
    /// # Errors
    /// Returns an error if the file is there but cannot be read. It is not taken for empty:
    /// then this node could use an outdated database.
    pub fn open(folder: &Path) -> Result<Self, DomainError> {
        let path = folder.join(FILE);
        let all = Self::read(&path)?;
        Ok(Self {
            path,
            all: Mutex::new(all),
            seen: Mutex::new(None),
        })
    }

    fn read(path: &Path) -> Result<All, DomainError> {
        match std::fs::read(path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| failed(path, "read", e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(All::new()),
            Err(e) => Err(failed(path, "read", e)),
        }
    }

    fn write(path: &Path, all: &All) -> std::io::Result<()> {
        let folder = path.parent().unwrap_or(Path::new("/"));
        std::fs::create_dir_all(folder)?;
        // The command and the service may write at the same time. `create_new` follows no link.
        let new = path.with_extension(format!("{}.new", std::process::id()));
        let _ = std::fs::remove_file(&new);
        let mut file = std::fs::File::create_new(&new)?;
        file.write_all(&serde_json::to_vec(all)?)?;
        // The command writes it as root, whatever its umask is; the service must read it.
        file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        file.sync_all()?;
        std::fs::rename(&new, path)?;
        // Without this a power failure could bring the earlier file back.
        std::fs::File::open(folder)?.sync_all()
    }

    /// Stores what was seen, and gives the highest that is known.
    ///
    /// # Errors
    /// Returns an error if it cannot be stored.
    pub fn learn(&self, system: &str, seen: Known) -> Result<Known, DomainError> {
        if system.len() > 20 || !system.chars().all(|c| c.is_ascii_digit()) {
            return Err(DomainError::validation("not an identifier of a database"));
        }
        let mut all = self
            .all
            .lock()
            .map_err(|_| DomainError::internal("timelines: poisoned lock"))?;
        // `iris database promote` changes the file while Iris runs.
        let mut stored = Self::read(&self.path)?;
        let mut now = all.clone();
        for (id, known) in &stored {
            let e = now.entry(id.clone()).or_default();
            *e = e.merged(*known);
        }
        if seen.timeline > 0 {
            let e = now.entry(system.to_string()).or_default();
            *e = e.merged(seen);
        }
        if stored != now {
            Self::write(&self.path, &now).map_err(|e| failed(&self.path, "written", e))?;
            stored = now;
        }
        *all = stored;
        Ok(all.get(system).copied().unwrap_or_default())
    }

    /// More than half of the nodes have stored `timeline`, so the decision is not needed any
    /// more. It would let this node use the database without the others after a later switch.
    ///
    /// # Errors
    /// Returns an error if it cannot be stored.
    pub fn settle(&self, system: &str, timeline: i32) -> Result<(), DomainError> {
        let mut all = self
            .all
            .lock()
            .map_err(|_| DomainError::internal("timelines: poisoned lock"))?;
        let mut stored = Self::read(&self.path)?;
        for known in [all.get_mut(system), stored.get_mut(system)] {
            if let Some(known) = known.filter(|k| k.timeline == timeline) {
                known.decided = false;
            }
        }
        Self::write(&self.path, &stored).map_err(|e| failed(&self.path, "written", e))
    }

    /// Tells the other nodes whether this one reaches a primary.
    pub fn set_seen(&self, timeline: Option<i32>) {
        if let Ok(mut seen) = self.seen.lock() {
            *seen = timeline.map(|t| (t, Instant::now()));
        }
    }

    #[must_use]
    pub fn seen(&self) -> Option<i32> {
        let seen = *self.seen.lock().ok()?;
        seen.filter(|(_, at)| at.elapsed() < SEEN_RECENTLY)
            .map(|(timeline, _)| timeline)
    }
}

/// What another node answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerAnswer {
    /// The highest that it knows, after it has stored what it was told.
    pub timeline: i32,
    /// The timeline of the primary that it reaches now.
    pub reaches: Option<i32>,
    /// Whether the node knows the entries of the log for the automatic switch (spec 033).
    #[serde(default)]
    pub switches: bool,
    /// Whether the node can repair its database server by itself.
    #[serde(default)]
    pub helper: bool,
}

#[async_trait]
pub trait DatabasePeers: Send + Sync {
    /// The name of each other node, and its answer if it gave one. With the timeline 0 it only
    /// asks.
    async fn tell(&self, system: &str, timeline: i32) -> Vec<(String, Option<PeerAnswer>)>;
}

/// Whether more than half of the nodes, this one included, have stored `timeline` as the
/// highest.
#[must_use]
pub fn confirmed(timeline: i32, answers: &[(String, Option<PeerAnswer>)]) -> bool {
    let same = |a: &&(String, Option<PeerAnswer>)| {
        a.1.as_ref()
            .is_some_and(|answer| answer.timeline == timeline)
    };
    let nodes = answers.len() + 1;
    (answers.iter().filter(same).count() + 1) * 2 > nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("iris-timelines-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn seen(timeline: i32) -> Known {
        Known {
            timeline,
            decided: false,
        }
    }

    #[test]
    fn the_highest_is_kept_over_a_restart() {
        let dir = folder("restart");
        let t = Timelines::open(&dir).unwrap();
        assert_eq!(t.learn("7", seen(2)).unwrap(), seen(2));
        assert_eq!(t.learn("7", seen(1)).unwrap(), seen(2));
        assert_eq!(t.learn("8", seen(1)).unwrap(), seen(1), "another database");
        let t = Timelines::open(&dir).unwrap();
        assert_eq!(t.learn("7", seen(0)).unwrap(), seen(2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_decision_of_the_command_reaches_the_service_and_ends_with_the_next_promotion() {
        let dir = folder("decided");
        let service = Timelines::open(&dir).unwrap();
        service.learn("7", seen(1)).unwrap();
        let decided = Known {
            timeline: 2,
            decided: true,
        };
        Timelines::open(&dir).unwrap().learn("7", decided).unwrap();
        assert_eq!(service.learn("7", seen(1)).unwrap(), decided);
        service.settle("7", 2).unwrap();
        assert_eq!(service.learn("7", seen(1)).unwrap(), seen(2), "confirmed");
        assert_eq!(service.learn("7", seen(3)).unwrap(), seen(3));
        let mode = std::fs::metadata(dir.join(FILE)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o644);
        assert!(service.learn("x", seen(3)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_not_taken_for_empty() {
        let dir = folder("damaged");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), "{").unwrap();
        assert!(Timelines::open(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn more_than_half_must_agree() {
        let answer = |t: Option<i32>| {
            let answer = t.map(|timeline| PeerAnswer {
                timeline,
                reaches: None,
                switches: true,
                helper: true,
            });
            (String::new(), answer)
        };
        assert!(confirmed(2, &[]), "without a cluster");
        assert!(!confirmed(2, &[answer(None)]), "one of two");
        assert!(confirmed(2, &[answer(Some(2)), answer(None)]));
        assert!(!confirmed(1, &[answer(Some(2)), answer(None)]));
        assert!(!confirmed(1, &[answer(None), answer(None)]));
    }
}
