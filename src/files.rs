use crate::{
    install::Plan,
    net,
    pack::{Pack, Part},
    steam,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub crc: u32,
    #[serde(default)]
    pub sha256: String,
}

impl Stamp {
    pub fn bytes(b: &[u8]) -> Self {
        Self {
            size: b.len() as u64,
            crc: crc32fast::hash(b),
            sha256: format!("{:x}", Sha256::digest(b)),
        }
    }
    pub fn part(p: &Part) -> Self {
        Self {
            size: p.size,
            crc: p.crc,
            sha256: p.sha256.to_ascii_lowercase(),
        }
    }
    pub fn matches(&self, other: &Self) -> bool {
        self.size == other.size
            && self.crc == other.crc
            && (self.sha256.is_empty() || self.sha256 == other.sha256)
    }
}

pub fn regular(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(m) => {
            ensure!(
                m.is_file(),
                "Refusing to change a link or special file at {}",
                path.display()
            );
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub fn directory(path: &Path) -> Result<()> {
    if path.try_exists()? {
        let m = path.symlink_metadata()?;
        ensure!(
            m.is_dir() && !m.file_type().is_symlink(),
            "Refusing linked directory {}",
            path.display()
        );
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                m.file_attributes() & 0x400 == 0,
                "Refusing directory junction {}",
                path.display()
            );
        }
    } else if path.symlink_metadata().is_ok() {
        anyhow::bail!("Dangling link at {}", path.display());
    }
    Ok(())
}

pub fn stamp(path: &Path) -> Result<Option<Stamp>> {
    if !regular(path)? {
        return Ok(None);
    }
    let mut file = File::open(path)?;
    let mut sha = Sha256::new();
    let mut crc = crc32fast::Hasher::new();
    let mut buf = [0; 65536];
    let mut size = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        sha.update(&buf[..n]);
        crc.update(&buf[..n]);
    }
    Ok(Some(Stamp {
        size,
        crc: crc.finalize(),
        sha256: format!("{:x}", sha.finalize()),
    }))
}

pub enum Source {
    Data(Vec<u8>),
    Archive { src: String, part: usize },
    Copy(PathBuf, Stamp),
    Delete,
}

pub struct Change {
    pub path: PathBuf,
    pub before: Option<Stamp>,
    pub source: Source,
}

impl Change {
    pub fn data(path: &Path, before: Option<Stamp>, data: Vec<u8>) -> Self {
        Self {
            path: path.into(),
            before,
            source: Source::Data(data),
        }
    }
    pub fn delete(path: PathBuf, before: Stamp) -> Self {
        Self {
            path,
            before: Some(before),
            source: Source::Delete,
        }
    }
}

struct Prepared {
    path: PathBuf,
    before: Option<Stamp>,
    after: Option<Stamp>,
    file: Option<NamedTempFile>,
    old: Option<NamedTempFile>,
}

pub fn execute(
    cit: &Path,
    pack: Option<&Pack>,
    plan: &Plan,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let changes = &plan.changes;
    if changes.is_empty() {
        return Ok(());
    }
    steam::check_closed(cit)?;

    let lock_dir = steam::home();
    fs::create_dir_all(&lock_dir)?;
    let lock_path = lock_dir.join("install.lock");
    regular(&lock_path)?;
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.try_lock()
        .context("Another CompLock install is in progress")?;
    plan.validate_state(cit)?;
    let mut targets = std::collections::BTreeSet::new();
    for c in changes {
        ensure!(
            targets.insert(&c.path),
            "Duplicate change for {}",
            c.path.display()
        );
    }
    let client = net::client()?;
    let mut prepared = vec![];
    let mut completed = 0;
    for change in changes {
        let path = &change.path;
        let parent = path.parent().context("Missing parent")?;
        directory(parent)?;
        let stage = if parent.exists() {
            parent
        } else {
            parent.parent().context("Missing game folder")?
        };
        let mut temp = if matches!(change.source, Source::Delete) {
            None
        } else {
            Some(NamedTempFile::new_in(stage)?)
        };
        let after = if let Some(ref mut t) = temp {
            let written = match &change.source {
                Source::Archive { src, part } => {
                    let part = pack
                        .context("Missing pack for download")?
                        .files
                        .get(src)
                        .and_then(|pak| pak.parts.get(*part))
                        .context("Unknown archive part")?;
                    net::download(&client, part, t.as_file_mut(), |n| progress(completed + n))?;
                    completed += part.csize;
                    Stamp::part(part)
                }
                Source::Data(data) => {
                    t.write_all(data)?;
                    Stamp::bytes(data)
                }
                Source::Copy(src, expected) => {
                    io::copy(&mut File::open(src)?, t)?;
                    ensure!(
                        stamp(t.path())?.as_ref() == Some(expected),
                        "{} changed while copying",
                        src.display()
                    );
                    expected.clone()
                }
                Source::Delete => unreachable!(),
            };
            t.as_file().sync_all()?;
            Some(written)
        } else {
            None
        };
        prepared.push(Prepared {
            path: path.clone(),
            before: change.before.clone(),
            after,
            file: temp,
            old: None,
        });
    }
    plan.validate(cit)?;
    steam::check_closed(cit)?;
    commit(&mut prepared)
}

fn rollback(done: &mut Prepared) -> Result<()> {
    let unchanged = stamp(&done.path).is_ok_and(|now| now == done.after);
    if !unchanged {
        if let Some(backup) = done.old.take() {
            let (_, saved) = backup.keep()?;
            anyhow::bail!(
                "Kept a later edit to {}. Original saved at {}",
                done.path.display(),
                saved.display()
            );
        }
        anyhow::bail!("Kept a later change to {}", done.path.display());
    }
    if let Some(backup) = done.old.take() {
        let result = if done.after.is_none() {
            backup.persist_noclobber(&done.path)
        } else {
            backup.persist(&done.path)
        };
        if let Err(e) = result {
            let (_, saved) = e.file.keep()?;
            anyhow::bail!("Restore {} from {}", done.path.display(), saved.display());
        }
    } else {
        fs::remove_file(&done.path)?;
    }
    Ok(())
}

fn commit(prepared: &mut [Prepared]) -> Result<()> {
    for i in 0..prepared.len() {
        let p = &mut prepared[i];
        let result: Result<()> = (|| {
            let dir = p.path.parent().context("Missing target directory")?;
            fs::create_dir_all(dir)?;
            if let Some(before) = &p.before {
                ensure!(regular(&p.path)?, "The original file disappeared");
                let mut backup = NamedTempFile::new_in(dir)?;
                let mut original = File::open(&p.path)?;
                io::copy(&mut original, &mut backup)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = original.metadata()?.permissions().mode() & 0o777;
                    let permissions = fs::Permissions::from_mode(mode);
                    backup.as_file().set_permissions(permissions.clone())?;
                    if let Some(next) = &p.file {
                        next.as_file().set_permissions(permissions)?;
                    }
                }
                drop(original);
                backup.as_file().sync_all()?;
                ensure!(
                    stamp(backup.path())?.as_ref() == Some(before),
                    "The file was modified during installation"
                );
                p.old = Some(backup);
                if let Some(f) = p.file.take() {
                    f.persist(&p.path)?;
                } else {
                    fs::remove_file(&p.path)?;
                }
            } else {
                p.file
                    .take()
                    .context("Cannot delete an unobserved file")?
                    .persist_noclobber(&p.path)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            let mut failures = vec![];
            for done in prepared[..i].iter_mut().rev() {
                if let Err(error) = rollback(done) {
                    failures.push(error.to_string());
                }
            }
            let status = if failures.is_empty() {
                "Changes rolled back".into()
            } else {
                failures.join(", ")
            };
            return Err(error.context(format!(
                "Could not write {}. {status}",
                prepared[i].path.display()
            )));
        }
    }
    Ok(())
}
