//! Validate decoder events and enforce actual output budgets before writing each chunk.
use super::*;
impl Staging {
    fn reserve_node(&mut self) -> io::Result<()> {
        self.nodes += 1;
        if self.nodes > self.limits.max_entries {
            return Err(invalid("archive filesystem object quota exhausted"));
        }
        Ok(())
    }
    fn do_begin(&mut self, mut meta: EntryMeta) -> io::Result<()> {
        self.clock()?;
        if self.pending.is_some() {
            return Err(invalid("unexpected next archive header"));
        }
        let mut path = validate_name(&meta.path, self.limits.max_depth)?.to_path_buf();
        self.entries += 1;
        if self.entries > self.limits.max_entries {
            return Err(invalid("archive entry count exceeds budget"));
        }
        if meta.size.is_some_and(|n| {
            !meta.directory
                && (n > self.limits.max_file_bytes || n > self.limits.max_bytes - self.bytes)
        }) {
            return Err(invalid("declared entry exceeds extraction budget"));
        }
        if self.flatten && meta.directory {
            self.pending = Some(Pending {
                file: None,
                meta,
                bytes: 0,
            });
            return Ok(());
        }
        if self.flatten {
            path = PathBuf::from(path.file_name().unwrap());
        }
        self.name_budget = self
            .name_budget
            .saturating_add(meta.path.len() as u64 * 3 + 384);
        if self.name_budget > ((self.limits.memory_mib as u64) << 20) / 3 {
            return Err(invalid("archive index exceeds memory budget"));
        }
        if self.paths.contains_key(&path) {
            return Err(clash(&path));
        }
        // A missing header for an intermediate directory is permitted. A file there is not.
        if self.entries % 64 == 1 {
            self.space()?;
        }
        if !meta.directory && meta.size.is_some_and(|s| s > self.free_budget) {
            self.space()?;
            if meta.size.is_some_and(|s| s > self.free_budget) {
                return Err(io::Error::new(
                    io::ErrorKind::StorageFull,
                    "insufficient space for archive member",
                ));
            }
        }
        let dirs = if meta.directory {
            path.as_path()
        } else {
            path.parent().unwrap()
        };
        let mut parent = self.staged.dup()?;
        for component in dirs {
            parent = match parent.sub(component) {
                Ok(open) => open,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    self.reserve_node()?;
                    parent.new_dir(component)?;
                    parent.sub(component)?
                }
                Err(e) => return Err(e),
            };
        }
        let file = if meta.directory {
            None
        } else {
            self.reserve_node()?;
            Some(parent.new_file(path.file_name().unwrap())?)
        };
        // Keep the original member name for conflict review, even in flat mode.
        self.paths.insert(path.clone(), meta.clone());
        meta.path = path.to_str().unwrap().to_string();
        self.pending = Some(Pending {
            file,
            meta,
            bytes: 0,
        });
        Ok(())
    }
    pub fn begin(&mut self, meta: EntryMeta) -> io::Result<()> {
        let r = self.do_begin(meta);
        self.failed |= r.is_err();
        r
    }
    fn do_write(&mut self, data: &[u8]) -> io::Result<()> {
        self.clock()?;
        let n = data.len() as u64;
        if self.bytes - self.disk_mark >= 4 << 20 || n > self.free_budget {
            self.space()?;
        }
        if n > self.free_budget {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "insufficient free disk space",
            ));
        }
        let p = self
            .pending
            .as_mut()
            .ok_or_else(|| invalid("archive data without header"))?;
        if p.meta.directory
            || n > self.limits.max_bytes - self.bytes
            || n > self.limits.max_file_bytes - p.bytes
            || p.meta.size.is_some_and(|s| n > s.saturating_sub(p.bytes))
        {
            return Err(invalid(
                "actual decompressed data exceeds declared size or resource budget",
            ));
        }
        p.file
            .as_mut()
            .ok_or_else(|| invalid("missing output stream"))?
            .write_all(data)?;
        self.free_budget -= n;
        self.bytes += n;
        p.bytes += n;
        Ok(())
    }
    pub fn write_chunk(&mut self, data: &[u8]) -> io::Result<()> {
        let r = self.do_write(data);
        self.failed |= r.is_err();
        r
    }
    pub fn end(&mut self) -> io::Result<()> {
        let r = (|| {
            self.clock()?;
            let p = self
                .pending
                .take()
                .ok_or_else(|| invalid("unexpected archive entry end"))?;
            if !p.meta.directory && p.meta.size.is_some_and(|s| s != p.bytes) {
                return Err(invalid("decoded length mismatch"));
            }
            if let Some(f) = p.file {
                apply_metadata(&f, &p.meta, self.preserve_times, self.preserve_permissions)?;
                f.sync_data()?;
            }
            Ok(())
        })();
        self.failed |= r.is_err();
        r
    }
}
