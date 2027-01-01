//! Preflight the complete merge. NOREPLACE and EXCHANGE are descriptor-relative on one filesystem.
//! A destination directory is never overwritten. On an error replay the journal in reverse.
use super::*;
use std::ffi::OsStr;
#[derive(Clone)]
enum Action {
    New,
    Exchange(Child),
    MoveAside(Child, PathBuf),
}
struct Plan {
    src: PathBuf,
    dst: PathBuf,
    action: Action,
}
enum Undo {
    Dir(PathBuf, Child),
    File(Plan, Child),
}
fn split(path: &Path) -> (&Path, &OsStr) {
    (path.parent().unwrap(), path.file_name().unwrap())
}
fn info(root: &Dir, path: &Path) -> io::Result<Option<Child>> {
    let (parent, leaf) = split(path);
    match root.descend(parent, false) {
        Ok(d) => d.child(leaf),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn rename_choice(root: &Dir, path: &Path, taken: &BTreeSet<PathBuf>) -> io::Result<PathBuf> {
    let (parent, _) = split(path);
    let stem = path.file_stem().and_then(OsStr::to_str).unwrap();
    let ext = path.extension().and_then(OsStr::to_str);
    for n in 2..10002 {
        let s = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        validate_name(&s, 1)?;
        let p = parent.join(s);
        if !taken.contains(&p) && info(root, &p)?.is_none() {
            return Ok(p);
        }
    }
    Err(invalid("too many destination name conflicts"))
}
fn ensure(now: Option<Child>, expected: Child) -> io::Result<()> {
    if now.is_some_and(|c| c.id == expected.id && c.directory == expected.directory) {
        Ok(())
    } else {
        Err(io::Error::other(
            "destination changed concurrently; refusing to overwrite",
        ))
    }
}
impl Staging {
    pub(super) fn publish_into(
        &mut self,
        root: &Dir,
        cancel: &AtomicBool,
        resolve: &mut dyn FnMut(&ConflictInfo<'_>) -> io::Result<Conflict>,
    ) -> io::Result<(usize, usize)> {
        let mut dirs = BTreeSet::new();
        let same_parent = root.0.metadata()?.ino() == self.parent.0.metadata()?.ino();
        let private = self.storage.path().file_name().unwrap();
        let mut dirs_memory = 0usize;
        for (p, m) in &self.paths {
            self.clock()?;
            check_cancel(cancel)?;
            if same_parent && p.iter().next() == Some(private) {
                return Err(invalid("internal staging directory collision"));
            }
            if self.update == UpdateMode::Fresh {
                continue; // Fresh existing files never requires a directory creation.
            }
            let mut path = if m.directory {
                Some(p.as_path())
            } else {
                p.parent()
            };
            while let Some(d) = path.filter(|d| !d.as_os_str().is_empty()) {
                if !dirs.insert(d.to_path_buf()) {
                    break;
                }
                dirs_memory = dirs_memory.saturating_add(d.as_os_str().len() + 128);
                if (dirs.len() as u64) > self.limits.max_entries
                    || dirs_memory as u64 > ((self.limits.memory_mib as u64) << 20) / 4
                {
                    return Err(invalid(
                        "implied archive directories exceed resource budget",
                    ));
                }
                path = d.parent()
            }
        }
        let mut new_dirs = Vec::new();
        for p in dirs {
            self.clock()?;
            check_cancel(cancel)?;
            match info(root, &p)? {
                None => new_dirs.push(p),
                Some(i) if i.directory => (),
                Some(_) => return Err(clash(&p)),
            }
        }
        let mut reserved: BTreeSet<PathBuf> = self.paths.keys().cloned().collect();
        let mut plans = Vec::new();
        for (p, m) in self.paths.iter().filter(|(_, m)| !m.directory) {
            self.clock()?;
            check_cancel(cancel)?;
            let mut dst = p.to_owned();
            let action = match info(root, p)? {
                None if self.update == UpdateMode::Fresh => continue,
                None => Action::New,
                Some(c) if c.directory => return Err(clash(p)),
                Some(c)
                    if self.update != UpdateMode::Replace
                        && m.modified.is_none_or(|v| v <= c.mtime) =>
                {
                    continue;
                }
                Some(c) => match if self.conflict == Conflict::Ask {
                    let incoming =
                        info(&self.staged, p)?.ok_or_else(|| invalid("staged file disappeared"))?;
                    resolve(&ConflictInfo {
                        member: Path::new(&m.path),
                        relative: p,
                        incoming_size: incoming.size,
                        incoming_modified: m.modified,
                        existing_size: c.size,
                        existing_modified: c.mtime,
                    })?
                } else {
                    self.conflict
                } {
                    Conflict::Ask => return Err(clash(p)),
                    Conflict::Skip => continue,
                    Conflict::RenameIncoming => {
                        dst = rename_choice(root, p, &reserved)?;
                        reserved.insert(dst.clone());
                        Action::New
                    }
                    Conflict::Newer if m.modified.is_none_or(|v| v <= c.mtime) => continue,
                    _ if self.sources.contains(&c.id) => {
                        return Err(invalid("the source archive cannot be replaced or renamed"));
                    }
                    Conflict::Replace | Conflict::Newer => Action::Exchange(c),
                    Conflict::RenameExisting => {
                        let b = rename_choice(root, p, &reserved)?;
                        reserved.insert(b.clone());
                        Action::MoveAside(c, b)
                    }
                },
            };
            plans.push(Plan {
                src: p.clone(),
                dst,
                action,
            });
        }
        let written = plans.len();
        let renamed = plans
            .iter()
            .filter(|p| p.src != p.dst || matches!(p.action, Action::MoveAside(..)))
            .count();
        let mut journal = Vec::new();
        let result = (|| -> io::Result<()> {
            for p in new_dirs {
                self.clock()?;
                check_cancel(cancel)?;
                let (d, l) = split(&p);
                let parent = root.descend(d, false)?;
                parent.new_dir(l)?;
                let id = parent
                    .child(l)?
                    .ok_or_else(|| invalid("created directory disappeared"))?;
                journal.push(Undo::Dir(p, id));
            }
            for plan in plans {
                self.clock()?;
                check_cancel(cancel)?;
                let (sdir, sname) = split(&plan.src);
                let origin = self.staged.descend(sdir, false)?;
                let id = origin
                    .child(sname)?
                    .ok_or_else(|| invalid("staged file disappeared"))?;
                let (ddir, dname) = split(&plan.dst);
                let parent = root.descend(ddir, false)?;
                if let Action::Exchange(old) | Action::MoveAside(old, _) = &plan.action {
                    // The reviewed file can change in place without changing its inode.
                    if parent.child(dname)? != Some(*old) {
                        return Err(io::Error::other(
                            "destination changed after preflight; review again",
                        ));
                    }
                }
                let swap = !matches!(plan.action, Action::New);
                origin.put(sname, &parent, dname, swap)?;
                // Record immediately, before any subsequent fallible operation.
                journal.push(Undo::File(plan, id));
                let Some(Undo::File(plan, _)) = journal.last() else {
                    unreachable!()
                };
                match &plan.action {
                    Action::New => (),
                    Action::Exchange(old) => {
                        ensure(origin.child(plan.src.file_name().unwrap())?, *old)?
                    }
                    Action::MoveAside(old, b) => {
                        let sn = plan.src.file_name().unwrap();
                        ensure(origin.child(sn)?, *old)?;
                        origin.put(sn, &parent, b.file_name().unwrap(), false)?;
                    }
                }
            }
            // Only apply directory metadata to newly-created directories, never existing user folders.
            for u in journal.iter().rev() {
                if let Undo::Dir(p, id) = u
                    && let Some(m) = self.paths.get(p)
                {
                    ensure(info(root, p)?, *id)?;
                    apply_metadata(
                        &root.descend(p, false)?.0,
                        m,
                        self.preserve_times,
                        self.preserve_permissions,
                    )?;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            let mut failed = false;
            for step in journal.into_iter().rev() {
                failed |= self.revert(root, step).is_err();
            }
            if failed {
                self.storage.disable_cleanup(true);
                let path = self
                    .directory
                    .join(self.storage.path().file_name().unwrap());
                return Err(io::Error::other(format!(
                    "destination changed during rollback; private recovery data retained at {}",
                    path.display()
                )));
            }
            return Err(e);
        }
        Ok((written, renamed))
    }
    fn revert(&self, root: &Dir, undo: Undo) -> io::Result<()> {
        match undo {
            Undo::Dir(p, id) => {
                let (d, l) = split(&p);
                let parent = root.descend(d, false)?;
                ensure(parent.child(l)?, id)?;
                parent.drop_dir(l)
            }
            Undo::File(plan, id) => {
                let (sd, sn) = split(&plan.src);
                let origin = self.staged.descend(sd, false)?;
                let (dd, dn) = split(&plan.dst);
                let parent = root.descend(dd, false)?;
                ensure(parent.child(dn)?, id)?;
                match plan.action {
                    Action::New => parent.put(dn, &origin, sn, false),
                    Action::Exchange(_) => origin.put(sn, &parent, dn, true),
                    Action::MoveAside(old, b) => {
                        if origin.child(sn)?.is_none() {
                            let backup = b.file_name().unwrap();
                            ensure(parent.child(backup)?, old)?;
                            parent.put(backup, &origin, sn, false)?;
                        }
                        origin.put(sn, &parent, dn, true)
                    }
                }
            }
        }
    }
}
