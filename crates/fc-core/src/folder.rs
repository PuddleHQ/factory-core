//! A folder that is held open: that of the dumps, that of the markers of crash loops,
//! and those of the page. Every file is named inside the handle and no link is followed, so nothing
//! here reads, writes or removes a file outside the folder, also when the folder or a
//! file in it is swapped for a link meanwhile.

use nix::dir::Dir;
use nix::fcntl::{
    AT_FDCWD, AtFlags, OFlag, OpenHow, RenameFlags, ResolveFlag, openat, openat2, renameat,
    renameat2,
};
use nix::sys::stat::{FileStat, Mode, fstat, fstatat};
use nix::unistd::{UnlinkatFlags, unlinkat};
use std::fs::File;
use std::io;
use std::path::Path;

pub(crate) struct Folder {
    /// Its `sync_all` makes the names durable. The files have one of their own.
    pub(crate) handle: File,
}

/// Which file it is, and in which state.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The device and the inode.
    id: (u64, u64),
    size: i64,
    written: (i64, i64),
}

impl Seen {
    pub(crate) fn of(file: &File) -> io::Result<Self> {
        Ok(fstat(file)?.into())
    }
}

impl From<FileStat> for Seen {
    fn from(stat: FileStat) -> Self {
        Self {
            id: (stat.st_dev, stat.st_ino),
            size: stat.st_size,
            written: (stat.st_mtime, stat.st_mtime_nsec),
        }
    }
}

const NO_LINK: OFlag = OFlag::O_NOFOLLOW.union(OFlag::O_CLOEXEC);

impl Folder {
    /// Fails with `ELOOP` when any part of the path is a link.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let how = OpenHow::new()
            .flags(OFlag::from_iter([OFlag::O_DIRECTORY, OFlag::O_CLOEXEC]))
            .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS);
        let handle = openat2(AT_FDCWD, path, how)?.into();
        Ok(Self { handle })
    }

    /// Every name in it. One that is no text comes with `\u{fffd}` in it, and so names no
    /// file of ours.
    pub(crate) fn names(&self) -> io::Result<Vec<String>> {
        let mut dir = Dir::openat(&self.handle, ".", OFlag::O_DIRECTORY, Mode::empty())?;
        let mut names = Vec::new();
        for entry in dir.iter() {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
        Ok(names)
    }

    /// Makes a file that only this user can read. Fails when the name is taken,
    /// by a link too.
    pub(crate) fn create(&self, name: &str) -> io::Result<File> {
        let flags = OFlag::from_iter([NO_LINK, OFlag::O_RDWR, OFlag::O_CREAT, OFlag::O_EXCL]);
        let mode = Mode::from_iter([Mode::S_IRUSR, Mode::S_IWUSR]);
        Ok(openat(&self.handle, name, flags, mode)?.into())
    }

    /// The regular file of this name. `None` for a link, a directory, a pipe, and
    /// what is not there or cannot be opened.
    pub(crate) fn read(&self, name: &str) -> Option<File> {
        // Opening a pipe without O_NONBLOCK waits for its writer.
        let flags = OFlag::from_iter([NO_LINK, OFlag::O_RDONLY, OFlag::O_NONBLOCK]);
        let opened = openat(&self.handle, name, flags, Mode::empty()).ok()?;
        let file = File::from(opened);
        file.metadata().ok()?.is_file().then_some(file)
    }

    pub(crate) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        Ok(renameat(&self.handle, from, &self.handle, to)?)
    }

    /// As `rename`, and fails when the new name is taken.
    pub(crate) fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        let flags = RenameFlags::RENAME_NOREPLACE;
        Ok(renameat2(&self.handle, from, &self.handle, to, flags)?)
    }

    /// Whether anything has this name, a link too.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.seen(name).is_ok()
    }

    /// Removes the file of this name when it is still the one that was `seen`, and
    /// nobody has written to it since.
    pub(crate) fn remove(&self, name: &str, seen: &Seen) -> io::Result<()> {
        if self.seen(name)? != *seen {
            return Err(io::Error::other(format!("{name} changed meanwhile")));
        }
        self.unlink(name)
    }

    /// Removes the file of this name when it is `file`, which somebody may still
    /// write to.
    pub(crate) fn remove_open(&self, name: &str, file: &File) -> io::Result<()> {
        if self.seen(name)?.id != Seen::of(file)?.id {
            return Err(io::Error::other(format!("{name} is another file now")));
        }
        self.unlink(name)
    }

    fn seen(&self, name: &str) -> io::Result<Seen> {
        Ok(fstatat(&self.handle, name, AtFlags::AT_SYMLINK_NOFOLLOW)?.into())
    }

    fn unlink(&self, name: &str) -> io::Result<()> {
        Ok(unlinkat(&self.handle, name, UnlinkatFlags::NoRemoveDir)?)
    }
}

/// A new file, which goes when the run ends before `keep`.
pub(crate) struct Unfinished<'a> {
    folder: &'a Folder,
    pub(crate) name: String,
    pub(crate) file: File,
    kept: bool,
}

impl<'a> Unfinished<'a> {
    pub(crate) fn create(folder: &'a Folder, name: String) -> io::Result<Self> {
        let file = folder.create(&name)?;
        Ok(Self {
            folder,
            name,
            file,
            kept: false,
        })
    }

    pub(crate) fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.kept {
            // The error that ended the run says more, and the next dump names it.
            self.folder.remove_open(&self.name, &self.file).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn folder() -> (tempfile::TempDir, Folder) {
        let parent = std::env::temp_dir().canonicalize().unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        (dir, folder)
    }

    #[test]
    fn a_name_that_is_taken_is_not_written_to() {
        let (dir, folder) = folder();
        let at = |name: &str| dir.path().join(name);
        std::fs::write(at("file"), "x").unwrap();
        std::os::unix::fs::symlink(at("file"), at("link")).unwrap();
        for name in ["file", "link"] {
            let error = folder.create(name).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(std::fs::read(at("file")).unwrap(), b"x");
    }

    #[test]
    fn a_new_name_that_is_taken_keeps_its_file() {
        let (dir, folder) = folder();
        let at = |name: &str| dir.path().join(name);
        std::fs::write(at("a"), "a").unwrap();
        std::fs::write(at("b"), "b").unwrap();
        let refused = folder.rename_new("a", "b").unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(at("b")).unwrap(), b"b");
        folder.rename_new("a", "c").unwrap();
        assert_eq!(
            ["a", "b", "c"].map(|name| folder.has(name)),
            [false, true, true]
        );
    }

    #[test]
    fn a_file_that_was_replaced_or_written_to_is_not_removed() {
        let (dir, folder) = folder();
        let path = dir.path().join("dump");
        std::fs::write(&path, "abc").unwrap();
        let file = folder.read("dump").unwrap();
        let seen = Seen::of(&file).unwrap();
        let error = |removed: io::Result<()>| removed.unwrap_err().to_string();

        std::fs::write(&path, "abcd").unwrap();
        assert_eq!(
            error(folder.remove("dump", &seen)),
            "dump changed meanwhile"
        );
        let seen = Seen::of(&file).unwrap();
        // The same size, time and content, in another file.
        std::fs::write(dir.path().join("other"), "abcd").unwrap();
        let other = File::options()
            .write(true)
            .open(dir.path().join("other"))
            .unwrap();
        other
            .set_modified(file.metadata().unwrap().modified().unwrap())
            .unwrap();
        folder.rename("other", "dump").unwrap();
        assert_eq!(
            error(folder.remove("dump", &seen)),
            "dump changed meanwhile"
        );
        assert_eq!(
            error(folder.remove_open("dump", &file)),
            "dump is another file now"
        );
        assert!(path.exists());

        folder.remove("dump", &Seen::of(&other).unwrap()).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn an_open_file_is_removed_while_it_is_written_to() {
        let (dir, folder) = folder();
        let mut file = folder.create("half").unwrap();
        file.write_all(b"x").unwrap();
        folder.remove_open("half", &file).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
