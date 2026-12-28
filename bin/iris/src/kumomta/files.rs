//! Changes files in the folders of KumoMTA. Its user can change these folders at any time, so
//! root follows no symbolic links there: folders are opened once and used through the handle.

use std::fs::{File, OpenOptions, Permissions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{fchown, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;

fn problem(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// The number of `name` in `/etc/passwd` or `/etc/group`.
pub fn id_of(file: &str, name: &str) -> Result<u32, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'));
    line.and_then(|l| l.split(':').nth(1)?.parse().ok())
        .ok_or_else(|| format!("{file} has no {name}"))
}

pub struct Folder {
    handle: File,
    path: PathBuf,
}

impl Folder {
    fn open_at(real: &Path, shown: PathBuf) -> Result<Self, String> {
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(flags.bits() as i32)
            .open(real)
            .map_err(problem(&shown))?;
        Ok(Self {
            handle,
            path: shown,
        })
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_at(path, path.into())
    }

    /// Through the handle, whatever happens to the name of the folder.
    fn at(&self, name: &str) -> PathBuf {
        Path::new("/proc/self/fd")
            .join(self.handle.as_raw_fd().to_string())
            .join(name)
    }

    /// A folder in it, which is made if it is missing. The group may write to it, and gets
    /// what is made in it.
    pub fn shared(&self, name: &str, uid: u32, gid: u32, mode: u32) -> Result<Self, String> {
        let shown = self.path.join(name);
        let made = match std::fs::create_dir(self.at(name)) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(problem(&shown)(e)),
        };
        let folder = Self::open_at(&self.at(name), shown)?;
        folder.share(made.then_some(uid), gid, made.then_some(mode))?;
        Ok(folder)
    }

    fn share(&self, uid: Option<u32>, gid: u32, mode: Option<u32>) -> Result<(), String> {
        let failed = problem(&self.path);
        let present = self.handle.metadata().map_err(&failed)?.permissions();
        let mode = mode.unwrap_or(present.mode() | 0o2070);
        fchown(&self.handle, uid, Some(gid)).map_err(&failed)?;
        let rights = Permissions::from_mode(mode & 0o7777);
        self.handle.set_permissions(rights).map_err(&failed)
    }

    /// Replaces the file in one step.
    pub fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let shown = self.path.join(name);
        let new = self.at(&format!("{name}.iris-new"));
        // Of a run that was interrupted.
        let _ = std::fs::remove_file(&new);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&new)
            .map_err(problem(&shown))?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.set_permissions(Permissions::from_mode(0o644)))
            .and_then(|()| file.sync_all())
            .and_then(|()| std::fs::rename(&new, self.at(name)))
            .map_err(problem(&shown))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        std::fs::rename(self.at(from), self.at(to)).map_err(problem(&self.path.join(from)))
    }

    pub fn has(&self, name: &str) -> bool {
        self.at(name).symlink_metadata().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn no_symbolic_links_are_followed() {
        let dir = std::env::temp_dir().join(format!("iris-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("other")).unwrap();
        std::fs::write(dir.join("other/secret"), "keep").unwrap();
        let me = std::fs::metadata(&dir).unwrap();
        let top = Folder::open(&dir).unwrap();

        let made = top.shared("policy", me.uid(), me.gid(), 0o2775).unwrap();
        made.write("init.lua", "one").unwrap();
        made.write("init.lua", "two").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("policy/init.lua")).unwrap(),
            "two"
        );
        let mode = std::fs::metadata(dir.join("policy")).unwrap().mode();
        assert_eq!(mode & 0o7777, 0o2775);

        std::os::unix::fs::symlink(dir.join("other"), dir.join("trap")).unwrap();
        assert!(top.shared("trap", me.uid(), me.gid(), 0o2775).is_err());
        // A link instead of the file is replaced, not written through.
        std::os::unix::fs::symlink(dir.join("other/secret"), dir.join("policy/x.lua")).unwrap();
        made.write("x.lua", "new").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("other/secret")).unwrap(),
            "keep"
        );
        assert!(made.has("x.lua") && !made.has("y.lua"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn numbers_of_users() {
        assert_eq!(id_of("/etc/passwd", "root"), Ok(0));
        assert!(id_of("/etc/group", "roo").is_err());
    }
}
