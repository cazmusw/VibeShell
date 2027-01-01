//! Local Files drag payload. Hit testing must never visit the filesystem.
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

#[cfg(test)]
#[path = "local_move_tests.rs"]
mod tests;

pub(crate) struct MoveSelection {
    pub(crate) sources: Vec<PathBuf>,
    selected: HashSet<PathBuf>,
    parents: HashSet<PathBuf>,
}

fn clean(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|c| c == Component::ParentDir)
}

impl MoveSelection {
    pub(crate) fn new(mut sources: Vec<PathBuf>) -> Option<Self> {
        if sources.is_empty() || sources.iter().any(|p| !clean(p) || p.file_name().is_none()) {
            return None;
        }
        let mut selected = HashSet::new();
        sources.retain(|p| selected.insert(p.clone()));
        let parents = sources
            .iter()
            .filter_map(|p| p.parent().map(Path::to_owned))
            .collect();
        Some(Self {
            sources,
            selected,
            parents,
        })
    }

    pub(crate) fn allows(&self, destination: &Path) -> bool {
        clean(destination)
            && !self.parents.contains(destination)
            && !destination.ancestors().any(|p| self.selected.contains(p))
    }

    /// Check the entire selection off the GTK thread before admitting any move.
    /// Canonicalize parents only, preserving the identity of a symlink source.
    /// The transfer engine remains responsible for checking races during I/O.
    pub(crate) fn check_destination(&self, destination: &Path) -> io::Result<PathBuf> {
        let rejected = || io::Error::other("invalid folder drop");
        if !self.allows(destination) {
            return Err(rejected());
        }
        let target = destination.canonicalize()?;
        if !fs::metadata(&target)?.is_dir() {
            return Err(rejected());
        }
        let mut parents = HashMap::new();
        for src in &self.sources {
            let parent = src.parent().ok_or_else(rejected)?;
            let parent = match parents.entry(parent) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(parent.canonicalize()?),
            };
            let ty = fs::symlink_metadata(src)?.file_type();
            if *parent == target
                || !(ty.is_file() || ty.is_dir() || ty.is_symlink())
                || ty.is_dir()
                    && target.starts_with(parent.join(src.file_name().ok_or_else(rejected)?))
            {
                return Err(rejected());
            }
        }
        Ok(target)
    }
}
