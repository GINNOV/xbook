use crate::model::v1::{ContentHash, RunId};
use anyhow::{Context, Result, ensure};
use rustix::fs::{
    Access, AtFlags, Mode, OFlags, RenameFlags, accessat, mkdirat, openat, renameat_with, statat,
    unlinkat,
};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

pub(super) type Stamp = (u64, u64, ContentHash);

pub(super) enum WriteMode<'a> {
    Create,
    Replace,
    Compare(&'a Stamp),
}

pub(super) struct Directory {
    path: PathBuf,
    handle: File,
    pub parents: Vec<(u64, u64)>,
}

#[cfg(target_os = "macos")]
fn check_hydration(flags: u32) -> Result<()> {
    // Darwin sys/stat.h. Opening a dataless item can trigger a download.
    const SF_DATALESS: u32 = 0x40000000;
    ensure!(flags & SF_DATALESS == 0, "Not hydrated (SF_DATALESS)");
    Ok(())
}

fn open(parent: &File, name: &OsStr, directory: bool) -> Result<File> {
    let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    #[cfg(target_os = "macos")]
    check_hydration(stat.st_flags)?;
    let mut flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    if directory {
        flags |= OFlags::DIRECTORY;
    } else {
        ensure!(
            rustix::fs::FileType::from_raw_mode(stat.st_mode).is_file() && stat.st_nlink == 1,
            "Expected one regular file, without links"
        );
    }
    let file = File::from(openat(parent, name, flags, Mode::empty())?);
    let meta = file.metadata()?;
    ensure!(
        meta.dev() == stat.st_dev as u64 && meta.ino() == stat.st_ino && meta.mode() & 0o444 != 0,
        "Unreadable or replaced path"
    );
    Ok(file)
}

// An archive can span more directories than the process file limit.
// Retain identities, then reopen only the directories needed for a lookup.
pub struct DirectoryPin(PathBuf, Vec<(u64, u64)>);

impl DirectoryPin {
    pub fn reopen(&self) -> Result<Directory> {
        Directory::verified(&self.0, &self.1)
    }
}

impl Directory {
    pub fn open(path: &Path) -> Result<Self> {
        Self::walk(path, None)
    }

    pub fn verified(path: &Path, parents: &[(u64, u64)]) -> Result<Self> {
        Self::walk(path, Some(parents))
    }

    fn walk(path: &Path, expected: Option<&[(u64, u64)]>) -> Result<Self> {
        let walk = || -> Result<Self> {
            ensure!(path.is_absolute(), "Expected an absolute path");
            let mut handle = File::open("/")?;
            let mut parents = Vec::new();
            for component in path.components().skip(1) {
                let Component::Normal(name) = component else {
                    anyhow::bail!("Refusing traversal")
                };
                handle = open(&handle, name, true)?;
                let meta = handle.metadata()?;
                let identity = (meta.dev(), meta.ino());
                if let Some(chain) = expected {
                    ensure!(
                        chain.get(parents.len()) == Some(&identity),
                        "Parent identity changed"
                    );
                }
                parents.push(identity);
            }
            ensure!(
                expected.is_none_or(|chain| chain.len() == parents.len()),
                "Invalid parent chain"
            );
            Ok(Self {
                path: path.into(),
                handle,
                parents,
            })
        };
        walk().with_context(|| format!("Cannot access {}", path.display()))
    }

    pub fn recheck(&self) -> Result<()> {
        Self::verified(&self.path, &self.parents)?;
        Ok(())
    }

    pub fn writable(&self) -> Result<()> {
        ensure!(
            self.handle.metadata()?.mode() & 0o222 != 0
                && accessat(
                    &self.handle,
                    ".",
                    Access::WRITE_OK | Access::EXEC_OK,
                    AtFlags::empty()
                )
                .is_ok(),
            "Read-only directory {}",
            self.path.display()
        );
        Ok(())
    }

    pub fn pin(self) -> DirectoryPin {
        DirectoryPin(self.path, self.parents)
    }

    pub fn entries(&self) -> Result<Vec<(String, bool)>> {
        self.recheck()?;
        let mut entries = Vec::new();
        for entry in rustix::fs::Dir::read_from(&self.handle)? {
            let entry = entry?;
            let name = entry.file_name().to_str()?;
            if matches!(name, "." | "..") {
                continue;
            }
            let stat = statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let kind = rustix::fs::FileType::from_raw_mode(stat.st_mode);
            ensure!(kind.is_file() || kind.is_dir(), "Unsafe managed entry");
            entries.push((name.to_owned(), kind.is_dir()));
        }
        Ok(entries)
    }

    pub fn existing(&self, name: &str) -> Result<Self> {
        self.recheck()?;
        let child = Self::open(&self.path.join(name))?;
        ensure!(child.parents.starts_with(&self.parents), "Parent changed");
        Ok(child)
    }

    pub fn create_child(&self, name: &str) -> Result<Self> {
        self.recheck()?;
        mkdirat(&self.handle, name, Mode::RWXU)?;
        self.existing(name)
    }

    pub fn child(&self, name: &str) -> Result<Self> {
        self.recheck()?;
        match mkdirat(&self.handle, name, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => (),
            Err(e) => return Err(e.into()),
        }
        self.existing(name)
    }

    pub fn contains(&self, name: &str) -> Result<bool> {
        match statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Ok(true),
            Err(Errno::NOENT) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub fn reader(&self, name: impl AsRef<OsStr>) -> Result<File> {
        let name = name.as_ref();
        open(&self.handle, name, false)
            .with_context(|| format!("Cannot read {}", self.path.join(name).display()))
    }

    pub fn editable(&self, name: &str) -> Result<File> {
        self.writable()?;
        let file = self.reader(name)?;
        ensure!(
            file.metadata()?.mode() & 0o222 != 0,
            "Read-only preferences"
        );
        Ok(file)
    }

    // All operations use the checked directory descriptor. Never resolve a
    // path again to write or clean up after a concurrent directory swap.
    pub fn write(&self, name: &str, value: &impl serde::Serialize, replace: bool) -> Result<()> {
        let mut data = serde_json::to_vec_pretty(value)?;
        data.push(b'\n');
        let mode = if replace {
            WriteMode::Replace
        } else {
            WriteMode::Create
        };
        self.install(name, &data, RunId::new()?, mode, || Ok(true))
            .map(drop)
    }

    pub fn create(&self, name: &str, data: &[u8]) -> Result<()> {
        self.install(name, data, RunId::new()?, WriteMode::Create, || Ok(true))
            .map(drop)
    }

    pub fn lock(&self) -> Result<()> {
        lock(&self.handle)
    }

    pub fn stamped(&self, name: &str) -> Result<(Stamp, Vec<u8>)> {
        let mut file = self.reader(name)?;
        let meta = file.metadata()?;
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        Ok(((meta.dev(), meta.ino(), ContentHash::of(&data)), data))
    }

    // Only retire a sibling named in our private intent. A mismatched
    // displaced file could be a concurrent edit and must stay recoverable.
    pub fn recover_stage(
        &self,
        stage: RunId,
        before: Option<&Stamp>,
        after: &ContentHash,
    ) -> Result<()> {
        self.recheck()?;
        let temp = format!(".{}.tmp", String::from(stage));
        if self.contains(&temp)? {
            let (stamp, _) = self.stamped(&temp)?;
            ensure!(
                &stamp.2 == after || Some(&stamp) == before,
                "Unexpected interrupted sibling retained"
            );
            unlinkat(&self.handle, &temp, AtFlags::empty())?;
            self.handle.sync_all()?;
        }
        Ok(())
    }

    pub fn install(
        &self,
        name: &str,
        data: &[u8],
        stage: RunId,
        mode: WriteMode,
        ready: impl FnOnce() -> Result<bool>,
    ) -> Result<bool> {
        self.writable()?;
        self.recheck()?;
        let temp = format!(".{}.tmp", String::from(stage));
        let dir = &self.handle;
        let mut file = File::from(openat(
            dir,
            &temp,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        let inode = file.metadata()?.ino();
        let mut displaced = false;
        let result = (|| -> Result<bool> {
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            if !ready()? {
                return Ok(false);
            }
            let (staged, actual) = self.stamped(&temp)?;
            ensure!(
                staged.1 == inode && actual == data,
                "Staging verification failed"
            );
            if !matches!(mode, WriteMode::Create) {
                self.editable(name)?;
            }
            self.recheck()?;
            match mode {
                WriteMode::Create => renameat_with(dir, &temp, dir, name, RenameFlags::NOREPLACE)?,
                WriteMode::Replace => renameat_with(dir, &temp, dir, name, RenameFlags::empty())?,
                WriteMode::Compare(expected) => {
                    // A non-cooperating editor may still save between the final
                    // scan and rename. Exchange keeps the actual displaced file.
                    renameat_with(dir, &temp, dir, name, RenameFlags::EXCHANGE)?;
                    displaced = true;
                    if self.stamped(&temp)?.0 != *expected {
                        ensure!(
                            self.stamped(name)?.0 == staged,
                            "Concurrent edits retained at both names"
                        );
                        renameat_with(dir, &temp, dir, name, RenameFlags::EXCHANGE)?;
                        displaced = false;
                        return Ok(false);
                    }
                    unlinkat(dir, &temp, AtFlags::empty())?;
                }
            }
            Ok(true)
        })();
        if !displaced
            && !matches!(result, Ok(true))
            && statat(dir, &temp, AtFlags::SYMLINK_NOFOLLOW)?.st_ino == inode
        {
            unlinkat(dir, &temp, AtFlags::empty())?;
        }
        let installed = result?;
        dir.sync_all()?;
        self.recheck()?;
        Ok(installed)
    }
}

pub(super) fn lock(file: &File) -> Result<()> {
    for delay in [20, 40, 80, 160, 0] {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if delay != 0 => {
                std::thread::sleep(std::time::Duration::from_millis(delay))
            }
            Err(e) => return Err(e).context("Cannot acquire delivery lock"),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    #[cfg(target_os = "macos")]
    fn dataless_placeholders_are_rejected_before_open() {
        assert!(check_hydration(0x40000001).is_err());
        assert!(check_hydration(1).is_ok());
    }

    #[test]
    fn exchange_restores_a_save_even_after_the_last_comparison() -> Result<()> {
        let base = std::env::temp_dir()
            .canonicalize()?
            .join(String::from(RunId::new()?));
        fs::create_dir(&base)?;
        let dir = Directory::open(&base)?;
        dir.create("note", b"old")?;
        let (expected, _) = dir.stamped("note")?;
        let installed = dir.install(
            "note",
            b"next",
            RunId::new()?,
            WriteMode::Compare(&expected),
            || {
                fs::write(base.join("note"), b"last instant edit")?;
                Ok(true)
            },
        )?;
        assert!(!installed);
        assert_eq!(fs::read(base.join("note"))?, b"last instant edit");
        assert_eq!(dir.entries()?.len(), 1);
        fs::remove_dir_all(base)?;
        Ok(())
    }

    #[test]
    fn parent_swap_during_write_cannot_redirect_publish_or_cleanup() -> Result<()> {
        struct Swap(PathBuf);
        impl serde::Serialize for Swap {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let target = self.0.join("Configuration");
                fs::rename(&target, self.0.join("original")).unwrap();
                std::os::unix::fs::symlink(self.0.join("outside"), target).unwrap();
                serializer.serialize_str("new")
            }
        }

        let base = std::env::temp_dir()
            .canonicalize()?
            .join(String::from(RunId::new()?));
        fs::create_dir(&base)?;
        let config = Directory::open(&base)?.child("Configuration")?;
        fs::create_dir(base.join("outside"))?;
        for dir in ["Configuration", "outside"] {
            fs::write(base.join(dir).join("prefs"), "keep")?;
        }
        assert!(config.write("prefs", &Swap(base.clone()), true).is_err());
        for dir in ["original", "outside"] {
            assert_eq!(fs::read_to_string(base.join(dir).join("prefs"))?, "keep");
            assert_eq!(fs::read_dir(base.join(dir))?.count(), 1);
        }
        fs::remove_dir_all(base)?;
        Ok(())
    }
}
