//! Check user-visible extended attributes and Unix ownership before a staged
//! move is committed. Never synthesize capabilities, privileged labels or owners.
//! Values are compared in bounded buffers and never logged.
use super::*;
use rustix::fs::{XattrFlags, lgetxattr, lgetxattr_query, llistxattr, llistxattr_query, lsetxattr};
use std::collections::BTreeSet;

const LIMIT: usize = 65_536;
#[derive(Clone, Debug)]
enum Names {
    Unsupported,
    Supported(BTreeSet<Vec<u8>>),
}
impl Names {
    fn contains(&self, k: &[u8]) -> bool {
        matches!(self,Self::Supported(set) if set.contains(k))
    }
    fn iter(&self) -> impl Iterator<Item = &Vec<u8>> {
        let keys = match self {
            Self::Unsupported => None,
            Self::Supported(keys) => Some(keys),
        };
        keys.into_iter().flatten()
    }
}
fn names(path: &Path) -> Result<Names> {
    let n = match llistxattr_query(path) {
        Ok(n) => n,
        Err(rustix::io::Errno::NOTSUP) => return Ok(Names::Unsupported),
        Err(e) => return Err(io::Error::from(e).into()),
    };
    if n > LIMIT {
        return Err(io::Error::other(tr("Список атрибутов слишком велик")).into());
    }
    let mut bytes = vec![0u8; n.max(1)];
    let actual = llistxattr(path, bytes.as_mut_slice()).map_err(io::Error::from)?;
    if actual != n {
        return Err(TransferError::Changed(path.to_owned()));
    }
    Ok(Names::Supported(
        bytes[..actual]
            .split(|b| *b == 0)
            .filter(|k| !k.is_empty())
            .map(<[u8]>::to_vec)
            .collect(),
    ))
}
fn value(path: &Path, k: &[u8]) -> Result<Vec<u8>> {
    let key = OsStr::from_bytes(k);
    let n = lgetxattr_query(path, key).map_err(io::Error::from)?;
    if n > LIMIT {
        return Err(io::Error::other(tr("Значение атрибута слишком велико")).into());
    }
    let mut value = vec![0; n.max(1)];
    if lgetxattr(path, key, value.as_mut_slice()).map_err(io::Error::from)? != n {
        return Err(TransferError::Changed(path.to_owned()));
    }
    value.truncate(n);
    Ok(value)
}
fn portable(k: &[u8]) -> bool {
    k.starts_with(b"user.") || matches!(k, b"system.posix_acl_access" | b"system.posix_acl_default")
}
fn standard_identity(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.uid() == b.uid() && a.gid() == b.gid() && (a.mode() & 0o7777) == (b.mode() & 0o7777)
}
fn accept(kind: Kind, private_metadata: bool, path: &Path) -> Result<bool> {
    if kind == Kind::Move || private_metadata {
        return Err(TransferError::Metadata(path.to_owned()));
    }
    Ok(true) // copied data; show that supplementary metadata differs
}
fn missing(original: &Names, target: &Names, kind: Kind, path: &Path) -> Result<bool> {
    let mut warning = false;
    for key in original
        .iter()
        .filter(|k| !target.contains(k))
        .chain(target.iter().filter(|k| !original.contains(k)))
    {
        warning |= accept(kind, !key.starts_with(b"user."), path)?;
    }
    Ok(warning)
}
pub(super) fn check(src: &Path, dst: &Path, kind: Kind, apply: bool) -> Result<bool> {
    let original = names(src)?;
    let mut target = names(dst)?;
    if apply {
        for key in original.iter().filter(|k| portable(k)) {
            let bytes = value(src, key)?;
            if target.contains(key) && value(dst, key)? == bytes {
                continue;
            }
            if matches!(target, Names::Unsupported) {
                continue;
            }
            if let Err(e) = lsetxattr(dst, OsStr::from_bytes(key), &bytes, XattrFlags::empty()) {
                // Refusal/unsupported is rechecked below. Real I/O failures never
                // become a successful copy merely because attributes are optional.
                if !matches!(
                    e,
                    rustix::io::Errno::NOTSUP
                        | rustix::io::Errno::ACCESS
                        | rustix::io::Errno::PERM
                        | rustix::io::Errno::INVAL
                ) {
                    return Err(io::Error::from(e).into());
                }
            }
        }
        target = names(dst)?;
    }
    let mut warning = missing(&original, &target, kind, src)?;
    for key in original.iter().filter(|k| target.contains(k)) {
        if value(src, key)? != value(dst, key)? {
            warning |= accept(kind, !key.starts_with(b"user."), src)?;
        }
    }
    let a = fs::symlink_metadata(src)?;
    let b = fs::symlink_metadata(dst)?;
    if !standard_identity(&a, &b) {
        let acl = original
            .iter()
            .chain(target.iter())
            .any(|k| k.starts_with(b"system.posix_acl"));
        warning |= accept(kind, acl, src)?;
    }
    Ok(warning)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_xattrs_are_not_a_successful_empty_value() {
        let path = Path::new("fixture");
        let empty = Names::Supported(BTreeSet::new());
        assert!(!missing(&empty, &Names::Unsupported, Kind::Move, path).unwrap());
        for key in [&b"user.fixture"[..], &b"system.posix_acl_access"[..]] {
            let original = Names::Supported([key.to_vec()].into_iter().collect());
            assert!(matches!(
                missing(&original, &Names::Unsupported, Kind::Move, path),
                Err(TransferError::Metadata(_))
            ));
            if key.starts_with(b"user.") {
                assert!(missing(&original, &Names::Unsupported, Kind::Copy, path).unwrap());
            } else {
                assert!(missing(&original, &Names::Unsupported, Kind::Copy, path).is_err());
            }
        }
    }
}
