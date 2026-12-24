//! Compact disk-resident parent/name graph. All writes are actor transactions;
//! readers never need to enumerate a subtree to retrieve its last aggregate.
use super::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use rustix::fs::{Mode, OFlags, open};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, DirBuilder, File},
    io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const VERSION: i64 = 2;
const TEMP_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
const COMPACT_INDEX: &str = "CREATE INDEX entries_key ON entries(substr(key,1,16)) WHERE kind!=0";
const V1_INDEX: &str = "CREATE INDEX entries_key ON entries(key,kind);\nCREATE INDEX entries_scan ON entries(parent,generation)";
const MAX_NAME: usize = 255;
const MAX_PATH: usize = 4096;
const MAX_ALIASES: usize = 65_536;
const SCHEMA: &str = "
CREATE TABLE dirs(
 id INTEGER PRIMARY KEY, policy INTEGER NOT NULL, key BLOB NOT NULL, identity BLOB NOT NULL,
 parent INTEGER, name BLOB, anchor BLOB, attached INTEGER NOT NULL DEFAULT 1,
 own_l INTEGER NOT NULL, own_a INTEGER NOT NULL,
 ord_l INTEGER NOT NULL, ord_a INTEGER NOT NULL, log INTEGER NOT NULL, alloc INTEGER NOT NULL,
 dir_count INTEGER NOT NULL DEFAULT 1, open_count INTEGER NOT NULL DEFAULT 1,
 partial_count INTEGER NOT NULL DEFAULT 0, stale_count INTEGER NOT NULL DEFAULT 1,
 self_state INTEGER NOT NULL DEFAULT 0, self_fresh INTEGER NOT NULL DEFAULT 0,
 work INTEGER NOT NULL DEFAULT 1, reason INTEGER, scan_gen INTEGER NOT NULL DEFAULT 0,
 revision INTEGER NOT NULL DEFAULT 0, last_l INTEGER, last_a INTEGER,
 UNIQUE(policy,key));
CREATE INDEX dirs_pending ON dirs(attached,work,id);
CREATE INDEX dirs_parent ON dirs(parent);
CREATE TABLE health(clean INTEGER NOT NULL); INSERT INTO health VALUES(1);
CREATE TABLE roots(path BLOB NOT NULL, policy INTEGER NOT NULL, dir INTEGER NOT NULL, PRIMARY KEY(path,policy)) WITHOUT ROWID;
CREATE TABLE entries(parent INTEGER NOT NULL, name BLOB NOT NULL, key BLOB NOT NULL,
 kind INTEGER NOT NULL, logical INTEGER NOT NULL, allocated INTEGER NOT NULL,
 nlink INTEGER NOT NULL, ctime_sec INTEGER NOT NULL, ctime_ns INTEGER NOT NULL,
 linked INTEGER NOT NULL, child INTEGER, generation INTEGER NOT NULL,
 PRIMARY KEY(parent,name)) WITHOUT ROWID;
CREATE INDEX entries_key ON entries(substr(key,1,16)) WHERE kind!=0;
CREATE TABLE links(dir INTEGER NOT NULL,key BLOB NOT NULL, refs INTEGER NOT NULL,
 logical INTEGER NOT NULL,allocated INTEGER NOT NULL,PRIMARY KEY(dir,key)) WITHOUT ROWID;
PRAGMA user_version=2;";

fn db<T>(r: rusqlite::Result<T>) -> io::Result<T> {
    r.map_err(io::Error::other)
}
fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
fn num(v: u64) -> io::Result<i64> {
    i64::try_from(v).map_err(|_| invalid("size or count exceeds signed index range"))
}
fn unnum(v: i64) -> io::Result<u64> {
    u64::try_from(v).map_err(|_| invalid("negative index size"))
}
fn pair(l: i64, a: i64) -> io::Result<Totals> {
    Ok(Totals {
        logical: unnum(l)?,
        allocated: unnum(a)?,
    })
}
fn name_ok(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.contains(&0)
        && !name.contains(&b'/')
        && name != b"."
        && name != b".."
}
fn path_ok(path: &Path) -> bool {
    path.is_absolute()
        && path.as_os_str().as_bytes().len() <= MAX_PATH
        && !path.as_os_str().as_bytes().contains(&0)
        && !path.components().any(|c| matches!(c, Component::ParentDir))
}
fn policy_num(p: MountPolicy) -> i64 {
    match p {
        MountPolicy::SameMount => 0,
        MountPolicy::IncludeMounts => 1,
    }
}
fn policy_from(p: i64) -> io::Result<MountPolicy> {
    match p {
        0 => Ok(MountPolicy::SameMount),
        1 => Ok(MountPolicy::IncludeMounts),
        _ => Err(invalid("unknown policy")),
    }
}
fn kind_num(k: EntryKind) -> i64 {
    match k {
        EntryKind::Directory => 0,
        EntryKind::Regular => 1,
        EntryKind::Symlink => 2,
        EntryKind::Other => 3,
    }
}
fn reason_num(r: Reason) -> i64 {
    match r {
        Reason::Permission => 0,
        Reason::Virtual => 1,
        Reason::Unwatched => 2,
        Reason::Overflow => 3,
        Reason::Disconnected => 4,
        Reason::Changed => 5,
        Reason::Limit => 6,
        Reason::Other => 7,
    }
}
fn reason_from(r: i64) -> io::Result<Reason> {
    match r {
        0 => Ok(Reason::Permission),
        1 => Ok(Reason::Virtual),
        2 => Ok(Reason::Unwatched),
        3 => Ok(Reason::Overflow),
        4 => Ok(Reason::Disconnected),
        5 => Ok(Reason::Changed),
        6 => Ok(Reason::Limit),
        7 => Ok(Reason::Other),
        _ => Err(invalid("unknown reason")),
    }
}
fn identity_key(identity: Identity, policy: MountPolicy) -> Vec<u8> {
    let mut key = Vec::with_capacity(37);
    key.extend(identity.dev.to_le_bytes());
    key.extend(identity.ino.to_le_bytes());
    key.extend(
        (if policy == MountPolicy::SameMount {
            identity.mount_id
        } else {
            0
        })
        .to_le_bytes(),
    );
    if let Some((sec, ns)) = identity.birth {
        key.push(1);
        key.extend(sec.to_le_bytes());
        key.extend(ns.to_le_bytes())
    } else {
        key.push(0)
    }
    key
}
fn graph_key(identity: Identity, policy: MountPolicy) -> Vec<u8> {
    let mut key = identity_key(identity, policy);
    key.push(policy_num(policy) as u8);
    key
}
fn identity_bytes(identity: Identity) -> Vec<u8> {
    let mut b = identity_key(identity, MountPolicy::SameMount);
    b.extend(identity.ctime.0.to_le_bytes());
    b.extend(identity.ctime.1.to_le_bytes());
    b
}
fn decode_identity(bytes: &[u8]) -> io::Result<Identity> {
    let arr8 = |at: usize| {
        bytes
            .get(at..at + 8)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| invalid("bad identity"))
    };
    let arr4 = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| invalid("bad identity"))
    };
    let (birth, end) = match bytes.get(24) {
        Some(0) if bytes.len() == 37 => (None, 25),
        Some(1) if bytes.len() == 49 => (
            Some((i64::from_le_bytes(arr8(25)?), u32::from_le_bytes(arr4(33)?))),
            37,
        ),
        _ => return Err(invalid("bad identity")),
    };
    Ok(Identity {
        dev: u64::from_le_bytes(arr8(0)?),
        ino: u64::from_le_bytes(arr8(8)?),
        mount_id: u64::from_le_bytes(arr8(16)?),
        birth,
        ctime: (
            i64::from_le_bytes(arr8(end)?),
            u32::from_le_bytes(arr4(end + 8)?),
        ),
    })
}
fn validate_meta(meta: EntryMeta) -> io::Result<()> {
    num(meta.totals.logical)?;
    num(meta.totals.allocated)?;
    num(meta.nlink)?;
    if meta.identity.ctime.1 >= 1_000_000_000
        || meta.identity.birth.is_some_and(|(_, n)| n >= 1_000_000_000)
    {
        return Err(invalid("bad timestamp"));
    }
    Ok(())
}
fn checked(v: i64, delta: i128) -> io::Result<i64> {
    let n = i128::from(v) + delta;
    if n < 0 {
        return Err(invalid("negative aggregate"));
    }
    i64::try_from(n).map_err(|_| invalid("aggregate overflow"))
}

/// Only sparse linked-inode references scale with path depth; ordinary file
/// mutations accumulate one delta per ancestor, then update each row once.
#[derive(Clone, Copy, Default)]
struct Delta {
    ol: i128,
    oa: i128,
    l: i128,
    a: i128,
    dirs: i128,
    open: i128,
    partial: i128,
    stale: i128,
}
impl Delta {
    fn add(&mut self, other: Self) {
        self.ol += other.ol;
        self.oa += other.oa;
        self.l += other.l;
        self.a += other.a;
        self.dirs += other.dirs;
        self.open += other.open;
        self.partial += other.partial;
        self.stale += other.stale;
    }
    fn sign(self, sign: i128) -> Self {
        Self {
            ol: self.ol * sign,
            oa: self.oa * sign,
            l: self.l * sign,
            a: self.a * sign,
            dirs: self.dirs * sign,
            open: self.open * sign,
            partial: self.partial * sign,
            stale: self.stale * sign,
        }
    }
    fn ordinary(l: i64, a: i64, sign: i128) -> Self {
        let l = i128::from(l) * sign;
        let a = i128::from(a) * sign;
        Self {
            ol: l,
            oa: a,
            l,
            a,
            ..Self::default()
        }
    }
    fn linked(l: i64, a: i64, sign: i128) -> Self {
        Self {
            l: i128::from(l) * sign,
            a: i128::from(a) * sign,
            ..Self::default()
        }
    }
}
#[derive(Default)]
struct Changes {
    delta: HashMap<DirId, Delta>,
    touched: HashSet<DirId>,
    chains: HashMap<DirId, Vec<DirId>>,
    context: HashMap<DirId, (MountPolicy, u64)>,
    seen_tracks: HashMap<(DirId, i64), bool>,
}
impl Changes {
    fn mark(&mut self, id: DirId, d: Delta) {
        self.delta.entry(id).or_default().add(d);
        self.touched.insert(id);
    }
    fn ancestry(&mut self, c: &Connection, id: DirId) -> io::Result<Vec<DirId>> {
        if let Some(chain) = self.chains.get(&id) {
            return Ok(chain.clone());
        }
        let chain = ancestors(c, id)?;
        self.chains.insert(id, chain.clone());
        Ok(chain)
    }
    fn parent_context(&mut self, c: &Connection, id: DirId) -> io::Result<(MountPolicy, u64)> {
        if let Some(value) = self.context.get(&id) {
            return Ok(*value);
        }
        let value = (policy(c, id)?, identity(c, id)?.mount_id);
        self.context.insert(id, value);
        Ok(value)
    }
    fn topology_changed(&mut self) {
        self.chains.clear();
    }
    fn chain(&mut self, c: &Connection, id: DirId, d: Delta) -> io::Result<()> {
        for id in self.ancestry(c, id)? {
            self.mark(id, d);
        }
        Ok(())
    }
    fn flush(&mut self, c: &Connection) -> io::Result<()> {
        let mut read=db(c.prepare_cached("SELECT ord_l,ord_a,log,alloc,dir_count,open_count,partial_count,stale_count FROM dirs WHERE id=?"))?;
        let mut write=db(c.prepare_cached("UPDATE dirs SET ord_l=?,ord_a=?,log=?,alloc=?,dir_count=?,open_count=?,partial_count=?,stale_count=? WHERE id=?"))?;
        for (id, d) in self.delta.drain() {
            let old: [i64; 8] = db(read.query_row([id.0], |r| {
                Ok([
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ])
            }))?;
            let new = [
                checked(old[0], d.ol)?,
                checked(old[1], d.oa)?,
                checked(old[2], d.l)?,
                checked(old[3], d.a)?,
                checked(old[4], d.dirs)?,
                checked(old[5], d.open)?,
                checked(old[6], d.partial)?,
                checked(old[7], d.stale)?,
            ];
            if new[4] < 1 || new[5] > new[4] || new[6] > new[5] || new[7] > new[4] {
                return Err(invalid("inconsistent subtree counts"));
            }
            db(write.execute(params![
                new[0], new[1], new[2], new[3], new[4], new[5], new[6], new[7], id.0
            ]))?;
        }
        Ok(())
    }
    fn publish(mut self, c: &Connection) -> io::Result<()> {
        self.flush(c)?;
        let mut update = db(c.prepare_cached(
            "UPDATE dirs SET revision=revision+1,
            last_l=CASE WHEN open_count=0 AND partial_count=0 THEN log ELSE last_l END,
            last_a=CASE WHEN open_count=0 AND partial_count=0 THEN alloc ELSE last_a END
            WHERE id=? AND revision<9223372036854775807",
        ))?;
        for id in self.touched {
            if db(update.execute([id.0]))? != 1 {
                return Err(invalid("revision overflow"));
            }
        }
        Ok(())
    }
}
fn parent(c: &Connection, id: DirId) -> io::Result<Option<DirId>> {
    db(
        c.query_row("SELECT parent FROM dirs WHERE id=?", [id.0], |r| {
            r.get::<_, Option<i64>>(0)
        }),
    )
    .map(|x| x.map(DirId))
}
fn ancestors(c: &Connection, id: DirId) -> io::Result<Vec<DirId>> {
    // One recursive indexed join per ancestor chain, never scans entries.
    let mut st=db(c.prepare_cached("WITH RECURSIVE a(id,depth) AS (SELECT ?1,0 UNION ALL SELECT d.parent,a.depth+1 FROM dirs d JOIN a ON d.id=a.id WHERE d.parent IS NOT NULL AND a.depth<4096) SELECT id,depth FROM a"))?;
    let rows = db(st.query_map([id.0], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))))?;
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let (n, depth) = db(row)?;
        if depth == 4096 || !seen.insert(DirId(n)) {
            return Err(invalid("directory ancestry cycle or depth"));
        }
        ids.push(DirId(n));
    }
    Ok(ids)
}
fn policy(c: &Connection, id: DirId) -> io::Result<MountPolicy> {
    policy_from(db(c.query_row(
        "SELECT policy FROM dirs WHERE id=?",
        [id.0],
        |r| r.get(0),
    ))?)
}
fn identity(c: &Connection, id: DirId) -> io::Result<Identity> {
    let b: Vec<u8> = db(c.query_row("SELECT identity FROM dirs WHERE id=?", [id.0], |r| r.get(0)))?;
    decode_identity(&b)
}
fn path_of(c: &Connection, id: DirId) -> io::Result<Option<PathBuf>> {
    let mut id = id;
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(id) || seen.len() > 4096 {
            return Err(invalid("directory path cycle"));
        }
        let (p, name, anchor): (Option<i64>, Option<Vec<u8>>, Option<Vec<u8>>) = db(c.query_row(
            "SELECT parent,name,anchor FROM dirs WHERE id=?",
            [id.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ))?;
        if let Some(p) = p {
            let name = name.ok_or_else(|| invalid("missing directory name"))?;
            if !name_ok(&name) {
                return Err(invalid("bad directory name"));
            }
            parts.push(name);
            id = DirId(p);
        } else {
            let Some(anchor) = anchor else {
                return Ok(None);
            };
            let mut path = PathBuf::from(std::ffi::OsString::from_vec(anchor));
            for name in parts.into_iter().rev() {
                path.push(OsStr::from_bytes(&name))
            }
            if !path_ok(&path) {
                return Ok(None);
            }
            return Ok(Some(path));
        }
    }
}
fn state(
    c: &Connection,
    id: DirId,
    st: i64,
    fresh: bool,
    work: i64,
    reason: Option<Reason>,
    changes: &mut Changes,
) -> io::Result<()> {
    let (old, oldfresh): (i64, bool) = db(c.query_row(
        "SELECT self_state,self_fresh FROM dirs WHERE id=?",
        [id.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ))?;
    db(c.execute(
        "UPDATE dirs SET self_state=?,self_fresh=?,work=?,reason=? WHERE id=?",
        params![st, fresh, work, reason.map(reason_num), id.0],
    ))?;
    let d = Delta {
        open: i128::from(st != 1) - i128::from(old != 1),
        partial: i128::from(st == 2) - i128::from(old == 2),
        stale: i128::from(!fresh) - i128::from(!oldfresh),
        ..Delta::default()
    };
    changes.chain(c, id, d)
}
fn stale(c: &Connection, id: DirId, reason: Reason, changes: &mut Changes) -> io::Result<()> {
    let (current, work): (i64, i64) = db(c.query_row(
        "SELECT self_state,work FROM dirs WHERE id=?",
        [id.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ))?;
    state(
        c,
        id,
        if current == 2 { 2 } else { 0 },
        false,
        if work == 2 { 2 } else { 1 },
        Some(reason),
        changes,
    )
}
fn obsolete_scan() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "stale or absent scan generation")
}
fn scan_track(c: &Connection, id: DirId, g: i64) -> io::Result<bool> {
    db(c.query_row("SELECT a.track FROM temp.active_scan a JOIN dirs d ON d.id=a.parent WHERE a.parent=? AND a.generation=? AND d.scan_gen=a.generation AND d.work=2 AND d.attached=1",params![id.0,g],|r|r.get(0)).optional())?.ok_or_else(obsolete_scan)
}
fn clear_seen(c: &Connection, id: DirId) -> io::Result<()> {
    db(c.execute("DELETE FROM temp.seen WHERE parent=?", [id.0]))?;
    db(c.execute("DELETE FROM temp.active_scan WHERE parent=?", [id.0]))?;
    Ok(())
}
fn observe_name(
    c: &Connection,
    id: DirId,
    g: i64,
    name: &[u8],
    changes: &mut Changes,
) -> io::Result<()> {
    let track = if let Some(value) = changes.seen_tracks.get(&(id, g)) {
        *value
    } else {
        let work: i64 = db(c.query_row("SELECT work FROM dirs WHERE id=?", [id.0], |r| r.get(0)))?;
        let track = if work == 2 {
            scan_track(c, id, g)?
        } else {
            false
        };
        changes.seen_tracks.insert((id, g), track);
        track
    };
    if track {
        let mut stmt =
            db(c.prepare_cached("INSERT OR IGNORE INTO temp.seen(parent,name) VALUES(?,?)"))?;
        db(stmt.execute(params![id.0, name]))?;
    }
    Ok(())
}
fn set_subtree_attached(c: &Connection, id: DirId, attached: bool) -> io::Result<()> {
    // Unpaired removal/rebinding invalidates precisely the subtree and its
    // connection-local scan witnesses. A paired move uses transfer_child.
    db(c.execute("WITH RECURSIVE tree(id) AS (SELECT ?1 UNION ALL SELECT d.id FROM dirs d JOIN tree t ON d.parent=t.id) DELETE FROM temp.seen WHERE parent IN (SELECT id FROM tree)",[id.0]))?;
    db(c.execute("WITH RECURSIVE tree(id) AS (SELECT ?1 UNION ALL SELECT d.id FROM dirs d JOIN tree t ON d.parent=t.id) DELETE FROM temp.active_scan WHERE parent IN (SELECT id FROM tree)",[id.0]))?;
    db(c.execute("WITH RECURSIVE tree(id) AS (SELECT ?1 UNION ALL SELECT d.id FROM dirs d JOIN tree t ON d.parent=t.id) UPDATE dirs SET attached=?2,self_state=0,self_fresh=0,open_count=dir_count,partial_count=0,stale_count=dir_count,work=?2,reason=?3,revision=revision+1 WHERE id IN (SELECT id FROM tree)",params![id.0,attached,reason_num(Reason::Changed)]))?;
    Ok(())
}
fn get_or_create(
    c: &Connection,
    meta: EntryMeta,
    policy: MountPolicy,
    anchor: Option<&[u8]>,
    changes: &mut Changes,
) -> io::Result<DirId> {
    validate_meta(meta)?;
    if meta.kind != EntryKind::Directory {
        return Err(invalid("directory expected"));
    }
    let key = graph_key(meta.identity, policy);
    let existing: Option<i64> = db(c
        .query_row(
            "SELECT id FROM dirs WHERE policy=? AND key=?",
            params![policy_num(policy), &key],
            |r| r.get(0),
        )
        .optional())?;
    let l = num(meta.totals.logical)?;
    let a = num(meta.totals.allocated)?;
    if let Some(id) = existing.map(DirId) {
        let old = identity(c, id)?;
        let (old_l, old_a, attached): (i64, i64, bool) = db(c.query_row(
            "SELECT own_l,own_a,attached FROM dirs WHERE id=?",
            [id.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ))?;
        if !attached {
            changes.flush(c)?;
            set_subtree_attached(c, id, true)?;
        }
        if old != meta.identity || (old_l, old_a) != (l, a) {
            db(c.execute(
                "UPDATE dirs SET identity=?,own_l=?,own_a=? WHERE id=?",
                params![identity_bytes(meta.identity), l, a, id.0],
            ))?;
        }
        if (old_l, old_a) != (l, a) {
            changes.chain(c, id, Delta::ordinary(l, a, 1))?;
            changes.chain(c, id, Delta::ordinary(old_l, old_a, -1))?;
        }
        // If a non-birth-time filesystem may have reused an inode between observations,
        // cached values are provisional until this directory is reconciled.
        if old.ctime != meta.identity.ctime {
            stale(c, id, Reason::Changed, changes)?;
        }
        if let Some(anchor) = anchor
            && parent(c, id)?.is_none()
        {
            db(c.execute("UPDATE dirs SET anchor=? WHERE id=?", params![anchor, id.0]))?;
        }
        Ok(id)
    } else {
        db(c.execute("INSERT INTO dirs(policy,key,identity,anchor,own_l,own_a,ord_l,ord_a,log,alloc) VALUES(?,?,?,?,?,?,?,?,?,?)",params![policy_num(policy),key,identity_bytes(meta.identity),anchor,l,a,l,a,l,a]))?;
        let id = DirId(c.last_insert_rowid());
        changes.touched.insert(id);
        Ok(id)
    }
}
#[derive(Clone)]
struct Entry {
    key: Vec<u8>,
    kind: i64,
    l: i64,
    a: i64,
    nlink: i64,
    ctime: (i64, i64),
    linked: bool,
    child: Option<DirId>,
    generation: i64,
}
fn entry_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        key: r.get(0)?,
        kind: r.get(1)?,
        l: r.get(2)?,
        a: r.get(3)?,
        nlink: r.get(4)?,
        ctime: (r.get(5)?, r.get(6)?),
        linked: r.get(7)?,
        child: r.get::<_, Option<i64>>(8)?.map(DirId),
        generation: r.get(9)?,
    })
}
fn get_entry(c: &Connection, parent: DirId, name: &[u8]) -> io::Result<Option<Entry>> {
    let mut stmt=db(c.prepare_cached("SELECT key,kind,logical,allocated,nlink,ctime_sec,ctime_ns,linked,child,generation FROM entries WHERE parent=? AND name=?"))?;
    db(stmt
        .query_row(params![parent.0, name], entry_row)
        .optional())
}
fn put(c: &Connection, parent: DirId, name: &[u8], e: &Entry) -> io::Result<()> {
    let mut stmt=db(c.prepare_cached("INSERT INTO entries VALUES(?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(parent,name) DO UPDATE SET key=excluded.key,kind=excluded.kind,logical=excluded.logical,allocated=excluded.allocated,nlink=excluded.nlink,ctime_sec=excluded.ctime_sec,ctime_ns=excluded.ctime_ns,linked=excluded.linked,child=excluded.child,generation=excluded.generation"))?;
    db(stmt.execute(params![
        parent.0,
        name,
        &e.key,
        e.kind,
        e.l,
        e.a,
        e.nlink,
        e.ctime.0,
        e.ctime.1,
        e.linked,
        e.child.map(|x| x.0),
        e.generation
    ]))?;
    Ok(())
}
fn update_link(
    c: &Connection,
    id: DirId,
    key: &[u8],
    refs: i64,
    l: i64,
    a: i64,
    changes: &mut Changes,
) -> io::Result<()> {
    let existing: Option<(i64, i64, i64)> = db(c
        .query_row(
            "SELECT refs,logical,allocated FROM links WHERE dir=? AND key=?",
            params![id.0, key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional())?;
    let (prev, pl, pa) = existing.unwrap_or((0, l, a));
    let next = prev
        .checked_add(refs)
        .ok_or_else(|| invalid("hard link refcount overflow"))?;
    if next < 0 {
        return Err(invalid("negative hard link refcount"));
    }
    if refs > 0 && prev > 0 && (l, a) != (pl, pa) {
        return Err(invalid("inconsistent linked inode measurement"));
    }
    if prev == 0 && next > 0 {
        changes.mark(id, Delta::linked(l, a, 1));
    }
    if prev > 0 && next == 0 {
        changes.mark(id, Delta::linked(pl, pa, -1));
    }
    if next == 0 {
        db(c.execute(
            "DELETE FROM links WHERE dir=? AND key=?",
            params![id.0, key],
        ))?;
    } else {
        db(c.execute("INSERT INTO links VALUES(?,?,?,?,?) ON CONFLICT(dir,key) DO UPDATE SET refs=excluded.refs",params![id.0,key,next,pl,pa]))?;
    }
    Ok(())
}
fn contribute(
    c: &Connection,
    parent: DirId,
    e: &Entry,
    sign: i64,
    changes: &mut Changes,
) -> io::Result<()> {
    if e.kind == 0 {
        return Err(invalid("directory contribution requires subtree"));
    }
    if e.linked {
        for id in changes.ancestry(c, parent)? {
            update_link(c, id, &e.key, sign, e.l, e.a, changes)?;
        }
    } else {
        changes.chain(c, parent, Delta::ordinary(e.l, e.a, i128::from(sign)))?;
    }
    Ok(())
}
fn transfer_child(
    c: &Connection,
    parent: DirId,
    child: DirId,
    sign: i64,
    changes: &mut Changes,
) -> io::Result<()> {
    changes.flush(c)?;
    let d = db(c.query_row(
        "SELECT ord_l,ord_a,dir_count,open_count,partial_count,stale_count FROM dirs WHERE id=?",
        [child.0],
        |r| {
            let l = r.get::<_, i64>(0)?;
            let a = r.get::<_, i64>(1)?;
            Ok(Delta {
                ol: i128::from(l),
                oa: i128::from(a),
                l: i128::from(l),
                a: i128::from(a),
                dirs: i128::from(r.get::<_, i64>(2)?),
                open: i128::from(r.get::<_, i64>(3)?),
                partial: i128::from(r.get::<_, i64>(4)?),
                stale: i128::from(r.get::<_, i64>(5)?),
            })
        },
    ))?;
    let chain = changes.ancestry(c, parent)?;
    if chain.contains(&child) {
        return Err(invalid("directory cycle"));
    }
    for id in &chain {
        changes.mark(*id, d.sign(i128::from(sign)));
    }
    // Stream linked entries rather than loading an entire directory graph.
    let mut stmt =
        db(c.prepare_cached("SELECT key,refs,logical,allocated FROM links WHERE dir=?"))?;
    let mut rows = db(stmt.query([child.0]))?;
    while let Some(row) = db(rows.next())? {
        let key: Vec<u8> = db(row.get(0))?;
        let refs: i64 = db(row.get(1))?;
        let l: i64 = db(row.get(2))?;
        let a: i64 = db(row.get(3))?;
        for ancestor in &chain {
            update_link(
                c,
                *ancestor,
                &key,
                refs.checked_mul(sign)
                    .ok_or_else(|| invalid("link refcount overflow"))?,
                l,
                a,
                changes,
            )?;
        }
    }
    Ok(())
}
fn detach(
    c: &Connection,
    parent: DirId,
    name: &[u8],
    old: &Entry,
    changes: &mut Changes,
) -> io::Result<()> {
    if let Some(child) = old.child {
        transfer_child(c, parent, child, -1, changes)?;
        db(c.execute(
            "UPDATE dirs SET parent=NULL,name=NULL,anchor=NULL WHERE id=?",
            [child.0],
        ))?;
        changes.topology_changed();
        changes.flush(c)?;
        set_subtree_attached(c, child, false)?;
    } else if old.kind != 0 {
        contribute(c, parent, old, -1, changes)?;
    }
    db(c.execute(
        "DELETE FROM entries WHERE parent=? AND name=?",
        params![parent.0, name],
    ))?;
    Ok(())
}
fn attach(
    c: &Connection,
    parent: DirId,
    name: &[u8],
    child: DirId,
    changes: &mut Changes,
) -> io::Result<()> {
    if let Some(old_parent) = self::parent(c, child)? {
        let old_name: Vec<u8> =
            db(c.query_row("SELECT name FROM dirs WHERE id=?", [child.0], |r| r.get(0)))?;
        if old_parent == parent && old_name == name {
            return Ok(());
        }
        // An observed alias in a second place is not a proven rename. Do not
        // steal another parent's subtree or double count it.
        return Err(invalid(
            "directory alias requires paired move or mount reconciliation",
        ));
    }
    transfer_child(c, parent, child, 1, changes)?;
    db(c.execute(
        "UPDATE dirs SET parent=?,name=?,anchor=NULL WHERE id=?",
        params![parent.0, name, child.0],
    ))?;
    changes.topology_changed();
    Ok(())
}
fn alias_entries(c: &Connection, key: &[u8]) -> io::Result<Vec<(DirId, Vec<u8>, Entry)>> {
    // The short prefix narrows B-tree storage, never identity equality.
    // Historical same-dev/ino collisions may require additional exact-key
    // checks; MAX_ALIASES still bounds the returned exact aliases.
    let prefix = key.get(..16).ok_or_else(|| invalid("bad graph key"))?;
    let mut stmt=db(c.prepare_cached("SELECT parent,name,key,kind,logical,allocated,nlink,ctime_sec,ctime_ns,linked,child,generation FROM entries WHERE substr(key,1,16)=? AND key=? AND kind!=0 LIMIT 65537"))?;
    let rows = db(stmt.query_map(params![prefix, key], |r| {
        Ok((
            DirId(r.get(0)?),
            r.get(1)?,
            Entry {
                key: r.get(2)?,
                kind: r.get(3)?,
                l: r.get(4)?,
                a: r.get(5)?,
                nlink: r.get(6)?,
                ctime: (r.get(7)?, r.get(8)?),
                linked: r.get(9)?,
                child: r.get::<_, Option<i64>>(10)?.map(DirId),
                generation: r.get(11)?,
            },
        ))
    }))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(db(r)?);
        if out.len() > MAX_ALIASES {
            return Err(invalid("too many indexed aliases"));
        }
    }
    Ok(out)
}
fn apply(
    c: &Connection,
    parent: DirId,
    name: &[u8],
    meta: Option<EntryMeta>,
    generation: i64,
    changes: &mut Changes,
) -> io::Result<Option<DirId>> {
    if !name_ok(name) {
        return Err(invalid("invalid entry name"));
    }
    let old = get_entry(c, parent, name)?;
    let Some(meta) = meta else {
        if let Some(old) = old {
            detach(c, parent, name, &old, changes)?;
        }
        return Ok(None);
    };
    validate_meta(meta)?;
    let (policy, parent_mount) = changes.parent_context(c, parent)?;
    if meta.identity.mount_id != parent_mount && policy == MountPolicy::SameMount {
        if let Some(old) = old {
            detach(c, parent, name, &old, changes)?;
        }
        return Ok(None);
    }
    let key = graph_key(meta.identity, policy);
    let kind = kind_num(meta.kind);
    let l = num(meta.totals.logical)?;
    let a = num(meta.totals.allocated)?;
    let nlink = num(meta.nlink)?;
    let ctime = (meta.identity.ctime.0, i64::from(meta.identity.ctime.1));
    // Only successful direct in-policy observations mark a name. The same
    // transaction rolls this witness back if any metadata/alias change fails.
    observe_name(c, parent, generation, name, changes)?;
    if kind == 0 {
        let child = get_or_create(c, meta, policy, None, changes)?;
        if let Some(old) = old.as_ref()
            && old.child != Some(child)
        {
            detach(c, parent, name, old, changes)?;
        }
        attach(c, parent, name, child, changes)?;
        if old.as_ref().is_some_and(|e| {
            e.child == Some(child)
                && e.key == key
                && e.kind == kind
                && e.l == l
                && e.a == a
                && e.nlink == nlink
                && e.ctime == ctime
        }) {
            return Ok(Some(child));
        }
        put(
            c,
            parent,
            name,
            &Entry {
                key,
                kind,
                l,
                a,
                nlink,
                ctime,
                linked: false,
                child: Some(child),
                generation,
            },
        )?;
        return Ok(Some(child));
    }
    if let Some(old) = old.as_ref()
        && old.key == key
        && old.kind == kind
        && old.l == l
        && old.a == a
        && old.nlink == nlink
        && old.ctime == ctime
    {
        // Seen names live in the bounded TEMP graph; unchanged metadata
        // must not rewrite persistent rows or their identity index.
        return Ok(None);
    }
    // A linked object's metadata can change through any name. Replace all
    // indexed alias contributions atomically, retaining separate directory edges.
    if let Some(old) = old.as_ref() {
        detach(c, parent, name, old, changes)?;
    }
    let aliases = alias_entries(c, &key)?;
    let linked = nlink > 1 || !aliases.is_empty();
    if !aliases.is_empty() {
        for (p, _, e) in &aliases {
            contribute(c, *p, e, -1, changes)?;
            if nlink <= 1 {
                stale(c, *p, Reason::Changed, changes)?;
            }
        }
        for (p, n, mut e) in aliases {
            e.linked = true;
            e.l = l;
            e.a = a;
            e.nlink = nlink;
            e.ctime = ctime;
            put(c, p, &n, &e)?;
            contribute(c, p, &e, 1, changes)?;
        }
    }
    let e = Entry {
        key,
        kind,
        l,
        a,
        nlink,
        ctime,
        linked,
        child: None,
        generation,
    };
    put(c, parent, name, &e)?;
    contribute(c, parent, &e, 1, changes)?;
    Ok(None)
}

pub(super) struct LiveObservation<'a> {
    pub id: DirId,
    pub name: &'a [u8],
    pub parent: Option<EntryMeta>,
    pub entry: Option<EntryMeta>,
}
#[derive(Default)]
pub(super) struct LiveResult {
    pub dest_child: Option<DirId>,
    pub source_child: Option<DirId>,
    pub source_recheck: bool,
}
fn direct_apply(
    c: &Connection,
    id: DirId,
    name: &[u8],
    meta: Option<EntryMeta>,
    changes: &mut Changes,
) -> io::Result<Option<DirId>> {
    let generation: i64 =
        db(c.query_row("SELECT scan_gen FROM dirs WHERE id=?", [id.0], |r| r.get(0)))?;
    apply(c, id, name, meta, generation, changes)
}
fn move_source(
    c: &Connection,
    src: DirId,
    src_name: &[u8],
    dst: DirId,
    dst_name: &[u8],
    meta: EntryMeta,
) -> io::Result<Option<Entry>> {
    if !name_ok(src_name) || !name_ok(dst_name) {
        return Err(invalid("invalid move names"));
    }
    validate_meta(meta)?;
    let Some(from) = get_entry(c, src, src_name)? else {
        return Ok(None);
    };
    let p = policy(c, dst)?;
    if from.key != graph_key(meta.identity, p)
        || p != policy(c, src)?
        || from.kind != kind_num(meta.kind)
    {
        return Ok(None);
    }
    Ok(Some(from))
}
// After exact preflight, failures are real errors, not opportunities for a
// non-atomic fallback: all already-performed changes roll back together.
fn move_from(
    c: &Connection,
    (src, src_name): (DirId, &[u8]),
    (dst, dst_name): (DirId, &[u8]),
    meta: EntryMeta,
    from: Entry,
    changes: &mut Changes,
) -> io::Result<Option<DirId>> {
    if let Some(old) = get_entry(c, dst, dst_name)? {
        detach(c, dst, dst_name, &old, changes)?;
    }
    let child = from.child;
    if let Some(id) = child {
        db(c.execute(
            "UPDATE dirs SET identity=? WHERE id=?",
            params![identity_bytes(meta.identity), id.0],
        ))?;
        transfer_child(c, src, id, -1, changes)?;
        db(c.execute(
            "UPDATE dirs SET parent=NULL,name=NULL,anchor=NULL WHERE id=?",
            [id.0],
        ))?;
        changes.topology_changed();
        db(c.execute(
            "DELETE FROM entries WHERE parent=? AND name=?",
            params![src.0, src_name],
        ))?;
    } else {
        detach(c, src, src_name, &from, changes)?;
    }
    let out = direct_apply(c, dst, dst_name, Some(meta), changes)?;
    if out != child {
        return Err(invalid("moved directory identity changed"));
    }
    Ok(out)
}
fn refresh_meta(
    c: &Connection,
    id: DirId,
    meta: EntryMeta,
    changes: &mut Changes,
) -> io::Result<()> {
    validate_meta(meta)?;
    if meta.kind != EntryKind::Directory {
        return Err(invalid("directory expected"));
    }
    let p = policy(c, id)?;
    let old_identity = identity(c, id)?;
    if graph_key(old_identity, p) != graph_key(meta.identity, p) {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "directory identity changed",
        ));
    }
    let (old_l, old_a): (i64, i64) = db(c.query_row(
        "SELECT own_l,own_a FROM dirs WHERE id=?",
        [id.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ))?;
    let l = num(meta.totals.logical)?;
    let a = num(meta.totals.allocated)?;
    db(c.execute(
        "UPDATE dirs SET identity=?,own_l=?,own_a=? WHERE id=?",
        params![identity_bytes(meta.identity), l, a, id.0],
    ))?;
    if (old_l, old_a) != (l, a) {
        changes.chain(c, id, Delta::ordinary(old_l, old_a, -1))?;
        changes.chain(c, id, Delta::ordinary(l, a, 1))?;
    }
    Ok(())
}

/// One private database owner. The service serializes operations; the lock
/// also prevents two sessions from using independent writers on one cache.
pub struct Store {
    conn: Connection,
    _lock: File,
}
impl Drop for Store {
    fn drop(&mut self) {
        let _ = self.conn.execute("UPDATE health SET clean=1", []);
    }
}
fn private_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("index needs parent directory"))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let m = fs::symlink_metadata(parent)?;
    if !m.is_dir() || m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "index directory must be private and owned",
        ));
    }
    Ok(())
}
fn private_file(path: &Path, create: bool) -> io::Result<File> {
    let mut flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    if create {
        flags |= OFlags::CREATE;
    }
    let file = File::from(open(path, flags, Mode::RUSR | Mode::WUSR)?);
    let m = file.metadata()?;
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe index file",
        ));
    }
    Ok(file)
}
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}
fn check_sidecars(path: &Path) -> io::Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let p = sibling(path, suffix);
        match fs::symlink_metadata(&p) {
            Ok(_) => {
                private_file(&p, false)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
fn known_v1_schema(c: &Connection) -> io::Result<bool> {
    let expected = SCHEMA.replace(COMPACT_INDEX, V1_INDEX);
    let normalize = |sql: &str| sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut expected: Vec<_> = expected
        .split(';')
        .map(str::trim)
        .filter(|s| s.starts_with("CREATE "))
        .map(normalize)
        .collect();
    let mut stmt = db(c.prepare(
        "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'",
    ))?;
    let rows = db(stmt.query_map([], |r| r.get::<_, String>(0)))?;
    let mut actual = Vec::new();
    for row in rows {
        actual.push(normalize(&db(row)?));
    }
    expected.sort();
    actual.sort();
    Ok(expected == actual)
}
fn migrate_v1(c: &mut Connection, index_sql: &str) -> io::Result<()> {
    // An error at any DDL point rolls back the valid v1 shape. Wrap it so
    // the caller does not misclassify migration failure as corrupt content.
    let result = (|| -> rusqlite::Result<()> {
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch("DROP INDEX entries_scan; DROP INDEX entries_key;")?;
        tx.execute_batch(index_sql)?;
        tx.pragma_update(None, "user_version", VERSION)?;
        tx.commit()
    })();
    result.map_err(|e| io::Error::other(format!("index v1 migration failed: {e}")))
}
fn open_db(path: &Path, limits: Limits) -> io::Result<Connection> {
    let mut conn = db(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    ))?;
    db(conn.busy_timeout(Duration::from_millis(100)))?;
    conn.set_prepared_statement_cache_capacity(48);
    let version: i64 = db(conn.query_row("PRAGMA user_version", [], |r| r.get(0)))?;
    if version != 0 && version != 1 && version != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "index schema version",
        ));
    }
    if version == 1 && !known_v1_schema(&conn)? {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unknown v1 index schema",
        ));
    }
    let page_size: i64 = db(conn.query_row("PRAGMA page_size", [], |r| r.get(0)))?;
    let max_pages = num(limits.max_db_bytes)?
        .checked_div(page_size)
        .ok_or_else(|| invalid("bad page size"))?;
    if max_pages < 32 {
        return Err(invalid("index disk bound too small"));
    }
    let actual: i64 = db(
        conn.query_row(&format!("PRAGMA max_page_count={max_pages}"), [], |r| {
            r.get(0)
        }),
    )?;
    if actual > max_pages {
        return Err(io::Error::other("existing index exceeds disk budget"));
    }
    db(conn.pragma_update(None, "cache_size", -i64::from(limits.cache_kib)))?;
    db(conn.pragma_update(None, "temp_store", "FILE"))?;
    if version == 0 {
        let tables: i64 = db(conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        ))?;
        if tables != 0 {
            return Err(invalid("unknown unversioned index"));
        }
        db(conn.execute_batch("BEGIN IMMEDIATE"))?;
        db(conn.execute_batch(SCHEMA))?;
        db(conn.execute_batch("COMMIT"))?;
    }
    let clean: bool = db(conn.query_row("SELECT clean FROM health", [], |r| r.get(0)))?;
    if !clean || version == 1 {
        let check: String = db(conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)))?;
        if check != "ok" {
            return Err(invalid("index integrity check failed"));
        }
    }
    db(conn.pragma_update(None, "journal_mode", "WAL"))?;
    db(conn.pragma_update(None, "synchronous", "NORMAL"))?;
    // Group more dirty pages before checkpointing (typically 16 MiB WAL).
    db(conn.pragma_update(None, "wal_autocheckpoint", 4096))?;
    db(conn.pragma_update(None, "journal_size_limit", 8 * 1024 * 1024))?;
    if version == 1 {
        migrate_v1(&mut conn, COMPACT_INDEX)?;
    }
    db(conn.execute_batch("CREATE TEMP TABLE active_scan(parent INTEGER PRIMARY KEY,generation INTEGER NOT NULL,track INTEGER NOT NULL); CREATE TEMP TABLE seen(parent INTEGER NOT NULL,name BLOB NOT NULL,PRIMARY KEY(parent,name)) WITHOUT ROWID; PRAGMA temp.cache_size=-2048;"))?;
    let temp_page: i64 = db(conn.query_row("PRAGMA temp.page_size", [], |r| r.get(0)))?;
    let temp_max = num(limits.max_db_bytes.min(TEMP_LIMIT_BYTES))?
        .checked_div(temp_page)
        .ok_or_else(|| invalid("bad temp page size"))?;
    let temp_actual: i64 = db(conn.query_row(
        &format!("PRAGMA temp.max_page_count={temp_max}"),
        [],
        |r| r.get(0),
    ))?;
    if temp_actual > temp_max {
        return Err(io::Error::other("temporary seen table exceeds disk budget"));
    }
    db(conn.execute("UPDATE health SET clean=0", []))?;
    Ok(conn)
}
impl Store {
    pub fn open(path: &Path, limits: Limits) -> io::Result<Self> {
        if limits.cache_kib < 64 || limits.cache_kib > 128 * 1024 {
            return Err(invalid("index cache bound"));
        }
        private_parent(path)?;
        let lock_path = sibling(path, ".lock");
        let lock = private_file(&lock_path, true)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "index already has an owner",
                ));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
        private_file(path, true)?;
        check_sidecars(path)?;
        let conn = match open_db(path, limits) {
            Ok(c) => c,
            Err(error) => {
                // Corrupt/unsupported content is preserved under a unique name. No
                // destructive repair of user data; this is only our private index.
                let corrupt=error.get_ref().and_then(|e|e.downcast_ref::<rusqlite::Error>()).is_some_and(|e|matches!(e,rusqlite::Error::SqliteFailure(code,_) if matches!(code.code,rusqlite::ErrorCode::NotADatabase|rusqlite::ErrorCode::DatabaseCorrupt))) || error.kind()==io::ErrorKind::InvalidData&&matches!(error.to_string().as_str(),"unknown unversioned index"|"index integrity check failed");
                if !corrupt {
                    return Err(error);
                }
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let backup = sibling(path, &format!(".invalid-{stamp}"));
                for ext in ["-wal", "-shm", "-journal"] {
                    let source = sibling(path, ext);
                    if source.exists() {
                        fs::rename(source, sibling(&backup, ext))?;
                    }
                }
                fs::rename(path, &backup)?;
                private_file(path, true)?;
                open_db(path, limits)?
            }
        };
        let mut store = Self { conn, _lock: lock };
        store.mark_all_stale(Reason::Changed)?;
        Ok(store)
    }
    pub fn resolve(
        &mut self,
        path: &Path,
        meta: EntryMeta,
        policy: MountPolicy,
    ) -> io::Result<DirId> {
        if !path_ok(path) {
            return Err(invalid("invalid absolute query path"));
        }
        let old = self.lookup_cached(path, policy)?.map(|(id, _)| id);
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        let raw = path.as_os_str().as_bytes();
        let id = get_or_create(&tx, meta, policy, Some(raw), &mut changes)?;
        let location = path_of(&tx, id)?;
        if location.as_deref() != Some(path) {
            return Err(invalid("ambiguous directory alias"));
        }
        if let Some(old) = old
            && old != id
        {
            if let Some(parent_id) = parent(&tx, old)? {
                let old_name: Vec<u8> =
                    db(tx.query_row("SELECT name FROM dirs WHERE id=?", [old.0], |r| r.get(0)))?;
                if path_of(&tx, old)?.as_deref() == Some(path) {
                    let generation: i64 = db(tx.query_row(
                        "SELECT scan_gen FROM dirs WHERE id=?",
                        [parent_id.0],
                        |r| r.get(0),
                    ))?;
                    let observed = apply(
                        &tx,
                        parent_id,
                        &old_name,
                        Some(meta),
                        generation,
                        &mut changes,
                    )?;
                    if observed != Some(id) {
                        return Err(invalid("rebound child identity or mount changed"));
                    }
                    stale(&tx, parent_id, Reason::Changed, &mut changes)?;
                }
            } else {
                db(tx.execute("UPDATE dirs SET anchor=NULL WHERE id=?", [old.0]))?;
                changes.flush(&tx)?;
                set_subtree_attached(&tx, old, false)?;
            }
        }
        // A secure nested root resolve also directly observes its unchanged
        // parent edge. Do not lose that name if the parent is being scanned.
        if old == Some(id)
            && let Some(parent_id) = parent(&tx, id)?
        {
            let name: Vec<u8> =
                db(tx.query_row("SELECT name FROM dirs WHERE id=?", [id.0], |r| r.get(0)))?;
            if !get_entry(&tx, parent_id, &name)?.is_some_and(|e| e.child == Some(id)) {
                return Err(invalid("resolved child has no matching parent edge"));
            }
            let generation: i64 = db(tx.query_row(
                "SELECT scan_gen FROM dirs WHERE id=?",
                [parent_id.0],
                |r| r.get(0),
            ))?;
            observe_name(&tx, parent_id, generation, &name, &mut changes)?;
        }
        db(tx.execute("INSERT INTO roots VALUES(?,?,?) ON CONFLICT(path,policy) DO UPDATE SET dir=excluded.dir",params![raw,policy_num(policy),id.0]))?;
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(id)
    }
    pub fn lookup(&self, id: DirId) -> io::Result<Snapshot> {
        type SnapshotRow = (
            i64,
            i64,
            Option<i64>,
            Option<i64>,
            i64,
            i64,
            i64,
            i64,
            i64,
            Option<i64>,
            i64,
        );
        let (_l,_a,ll,la,open,partial,stale,self_state,work,reason,revision):SnapshotRow=db(self.conn.query_row("SELECT log,alloc,last_l,last_a,open_count,partial_count,stale_count,self_state,work,reason,revision FROM dirs WHERE id=?",[id.0],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?,r.get(10)?))))?;
        let completeness = if open == 0 {
            Completeness::Complete
        } else if self_state == 0 && partial == 0 {
            Completeness::Unknown
        } else {
            Completeness::Partial
        };
        let freshness = if stale == 0 && open == 0 {
            Freshness::Verified
        } else {
            Freshness::Stale
        };
        let last = match (ll, la) {
            (Some(l), Some(a)) => Some(pair(l, a)?),
            (None, None) => None,
            _ => return Err(invalid("incomplete committed total")),
        };
        Ok(Snapshot {
            last,
            // The working graph can include names retained after a failed
            // scan. It is not a certified lower bound, so do not expose it
            // as a numeric partial result.
            partial: None,
            freshness,
            completeness,
            work: match work {
                0 if open == 0 => WorkState::Idle,
                0 if partial > 0 => WorkState::Idle,
                0 | 1 => WorkState::Queued,
                2 => WorkState::Scanning,
                _ => return Err(invalid("invalid work state")),
            },
            reason: match reason {
                Some(r) => Some(reason_from(r)?),
                None if freshness == Freshness::Stale => Some(Reason::Changed),
                None => None,
            },
            generation: unnum(revision)?,
        })
    }
    pub fn lookup_cached(
        &self,
        path: &Path,
        policy: MountPolicy,
    ) -> io::Result<Option<(DirId, Snapshot)>> {
        if !path_ok(path) {
            return Err(invalid("invalid query path"));
        }
        for prefix in path.ancestors() {
            let raw = prefix.as_os_str().as_bytes();
            let root: Option<i64> = db(self
                .conn
                .query_row(
                    "SELECT dir FROM roots WHERE path=? AND policy=?",
                    params![raw, policy_num(policy)],
                    |r| r.get(0),
                )
                .optional())?;
            let Some(root) = root else { continue };
            let mut id = DirId(root);
            if path_of(&self.conn, id)?.as_deref() != Some(prefix) {
                continue;
            }
            let mut found = true;
            for part in path
                .strip_prefix(prefix)
                .map_err(io::Error::other)?
                .components()
            {
                let name = part.as_os_str().as_bytes();
                let entry = get_entry(&self.conn, id, name)?;
                if let Some(child) = entry.and_then(|e| e.child) {
                    id = child
                } else {
                    found = false;
                    break;
                }
            }
            if found {
                return Ok(Some((id, self.lookup(id)?)));
            }
        }
        Ok(None)
    }
    pub fn begin_directory(&mut self, id: DirId) -> io::Result<Generation> {
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        let old: i64 = db(tx
            .query_row(
                "SELECT scan_gen FROM dirs WHERE id=? AND attached=1",
                [id.0],
                |r| r.get(0),
            )
            .optional())?
        .ok_or_else(obsolete_scan)?;
        clear_seen(&tx, id)?;
        let generation = old
            .checked_add(1)
            .ok_or_else(|| invalid("scan generation overflow"))?;
        db(tx.execute(
            "UPDATE dirs SET scan_gen=? WHERE id=?",
            params![generation, id.0],
        ))?;
        let track: bool = db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM entries WHERE parent=?)",
            [id.0],
            |r| r.get(0),
        ))?;
        db(tx.execute(
            "INSERT INTO temp.active_scan(parent,generation,track) VALUES(?,?,?)",
            params![id.0, generation, track],
        ))?;
        state(&tx, id, 0, false, 2, None, &mut changes)?;
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(Generation(unnum(generation)?))
    }
    pub fn observe_batch(
        &mut self,
        id: DirId,
        generation: Generation,
        entries: &[ScanEntry],
    ) -> io::Result<Vec<(Vec<u8>, DirId)>> {
        if entries.len() > SCAN_BATCH_LIMIT {
            return Err(invalid("scan batch too large"));
        }
        let tx = db(self.conn.transaction())?;
        let g = num(generation.0)?;
        let track = scan_track(&tx, id, g)?;
        let mut changes = Changes::default();
        changes.seen_tracks.insert((id, g), track);
        let mut children = Vec::new();
        for e in entries {
            if let Some(child) = apply(&tx, id, &e.name, Some(e.meta), g, &mut changes)? {
                children.push((e.name.clone(), child));
            }
        }
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(children)
    }
    pub fn finish_directory(
        &mut self,
        id: DirId,
        generation: Generation,
        complete: bool,
        reason: Option<Reason>,
    ) -> io::Result<()> {
        let tx = db(self.conn.transaction())?;
        let g = num(generation.0)?;
        let track = scan_track(&tx, id, g)?;
        let mut changes = Changes::default();
        // Loss/permission failure cannot prove absent names. Retain the old
        // graph as stale and avoid installing a mixed total as last-good.
        if complete && track {
            let mut last = Vec::<u8>::new();
            loop {
                let names = {
                    let mut stmt = db(tx.prepare_cached(
                        "SELECT e.name FROM entries e WHERE e.parent=? AND e.name>? AND NOT EXISTS(SELECT 1 FROM temp.seen s WHERE s.parent=e.parent AND s.name=e.name) ORDER BY e.name LIMIT 512",
                    ))?;
                    let rows =
                        db(stmt.query_map(params![id.0, &last], |r| r.get::<_, Vec<u8>>(0)))?;
                    let mut names = Vec::new();
                    for n in rows {
                        names.push(db(n)?)
                    }
                    names
                };
                if names.is_empty() {
                    break;
                }
                last = names.last().expect("nonempty names").clone();
                for name in names {
                    if let Some(old) = get_entry(&tx, id, &name)? {
                        detach(&tx, id, &name, &old, &mut changes)?;
                    }
                }
            }
        }
        clear_seen(&tx, id)?;
        state(
            &tx,
            id,
            if complete { 1 } else { 2 },
            complete && reason.is_none(),
            0,
            if complete {
                reason
            } else {
                reason.or(Some(Reason::Other))
            },
            &mut changes,
        )?;
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(())
    }
    /// Fail closed on an obsolete/missing scan witness. Never certify or
    /// prune here; a newer generation or detached graph is left untouched.
    pub fn abandon_directory(
        &mut self,
        id: DirId,
        generation: Generation,
        reason: Reason,
    ) -> io::Result<()> {
        let tx = db(self.conn.transaction())?;
        let active: bool = db(tx.query_row(
            "SELECT scan_gen=? AND work=2 AND attached=1 FROM dirs WHERE id=?",
            params![num(generation.0)?, id.0],
            |r| r.get(0),
        ))?;
        if active {
            clear_seen(&tx, id)?;
            let mut changes = Changes::default();
            state(&tx, id, 2, false, 0, Some(reason), &mut changes)?;
            changes.publish(&tx)?;
        }
        db(tx.commit())
    }
    /// FULL invalidates the affected direct observations without retrying the
    /// event or publishing a mixed total. Explicit verification can repair.
    pub fn defer_live_limit(&mut self, parents: &[(DirId, Option<Generation>)]) -> io::Result<()> {
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        for &(id, expected) in parents {
            let (attached, current): (bool, i64) = db(tx.query_row(
                "SELECT attached,scan_gen FROM dirs WHERE id=?",
                [id.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ))?;
            let expected = expected.map(|g| num(g.0)).transpose()?;
            if !attached || expected.is_some_and(|g| g != current) {
                continue;
            }
            clear_seen(&tx, id)?;
            state(&tx, id, 2, false, 0, Some(Reason::Limit), &mut changes)?;
        }
        changes.publish(&tx)?;
        db(tx.commit())
    }
    /// One live observation (or complete paired rename) commits metadata,
    /// relation changes and recreated-source observations together. A FULL
    /// anywhere rolls back all last-good updates and graph edits.
    pub(super) fn apply_live_edit(
        &mut self,
        dest: LiveObservation<'_>,
        source: Option<LiveObservation<'_>>,
    ) -> io::Result<LiveResult> {
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        if let Some(meta) = dest.parent {
            refresh_meta(&tx, dest.id, meta, &mut changes)?;
        }
        let mut result = LiveResult::default();
        if let Some(src) = source {
            let same = src.id == dest.id && src.name == dest.name;
            if let Some(meta) = dest.entry {
                if same {
                    result.dest_child =
                        direct_apply(&tx, dest.id, dest.name, Some(meta), &mut changes)?;
                } else if let Some(from) =
                    move_source(&tx, src.id, src.name, dest.id, dest.name, meta)?
                {
                    result.dest_child = move_from(
                        &tx,
                        (src.id, src.name),
                        (dest.id, dest.name),
                        meta,
                        from,
                        &mut changes,
                    )?;
                } else {
                    result.source_recheck = true;
                }
            } else {
                result.source_recheck = true;
            }
            if result.source_recheck {
                direct_apply(&tx, src.id, src.name, None, &mut changes)?;
                result.dest_child =
                    direct_apply(&tx, dest.id, dest.name, dest.entry, &mut changes)?;
                stale(&tx, src.id, Reason::Changed, &mut changes)?;
            }
            if let Some(meta) = src.parent {
                refresh_meta(&tx, src.id, meta, &mut changes)?;
                if let Some(meta) = src.entry {
                    result.source_child =
                        direct_apply(&tx, src.id, src.name, Some(meta), &mut changes)?;
                }
            }
        } else {
            result.dest_child = direct_apply(&tx, dest.id, dest.name, dest.entry, &mut changes)?;
        }
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(result)
    }
    pub fn apply_entry(
        &mut self,
        parent: DirId,
        name: &[u8],
        meta: Option<EntryMeta>,
    ) -> io::Result<Option<DirId>> {
        let tx = db(self.conn.transaction())?;
        let generation: i64 = db(tx.query_row(
            "SELECT scan_gen FROM dirs WHERE id=?",
            [parent.0],
            |r| r.get(0),
        ))?;
        let mut changes = Changes::default();
        let out = apply(&tx, parent, name, meta, generation, &mut changes)?;
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(out)
    }
    pub fn move_entry(
        &mut self,
        src: DirId,
        src_name: &[u8],
        dst: DirId,
        dst_name: &[u8],
        meta: EntryMeta,
    ) -> io::Result<Option<DirId>> {
        if src == dst && src_name == dst_name {
            return self.apply_entry(src, src_name, Some(meta));
        }
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        let from = move_source(&tx, src, src_name, dst, dst_name, meta)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "move identity or policy mismatch",
            )
        })?;
        let out = move_from(
            &tx,
            (src, src_name),
            (dst, dst_name),
            meta,
            from,
            &mut changes,
        )?;
        changes.publish(&tx)?;
        db(tx.commit())?;
        Ok(out)
    }
    /// Update pinned directory metadata (not its child list). Scanner must
    /// reconcile watched names separately before certifying a generation.
    pub fn refresh_directory_meta(&mut self, id: DirId, meta: EntryMeta) -> io::Result<()> {
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        refresh_meta(&tx, id, meta, &mut changes)?;
        changes.publish(&tx)?;
        db(tx.commit())
    }
    pub fn mark_stale(&mut self, id: DirId, reason: Reason) -> io::Result<()> {
        let tx = db(self.conn.transaction())?;
        let mut changes = Changes::default();
        stale(&tx, id, reason, &mut changes)?;
        changes.publish(&tx)?;
        db(tx.commit())
    }
    pub fn mark_all_stale(&mut self, reason: Reason) -> io::Result<()> {
        let tx = db(self.conn.transaction())?;
        db(tx.execute_batch("DELETE FROM temp.seen; DELETE FROM temp.active_scan;"))?;
        db(tx.execute("UPDATE dirs SET self_fresh=0,self_state=0,stale_count=dir_count,open_count=dir_count,partial_count=0,work=1,reason=?,revision=revision+1 WHERE attached=1 AND revision<9223372036854775807",[reason_num(reason)]))?;
        db(tx.commit())
    }
    /// Only the directory's own queued scan, not its aggregate descendant
    /// status. A complete parent must not be re-enumerated for a queued child.
    pub fn directory_pending(&self, id: DirId) -> io::Result<bool> {
        db(self.conn.query_row(
            "SELECT attached=1 AND work=1 FROM dirs WHERE id=?",
            [id.0],
            |r| r.get(0),
        ))
    }
    pub fn pending(&self, limit: usize) -> io::Result<Vec<DirId>> {
        let n = i64::try_from(limit.min(4096)).map_err(io::Error::other)?;
        let mut stmt=db(self.conn.prepare_cached("SELECT id FROM dirs WHERE attached=1 AND work=1 AND (parent IS NOT NULL OR anchor IS NOT NULL) ORDER BY id LIMIT ?"))?;
        let rows = db(stmt.query_map([n], |r| r.get::<_, i64>(0)))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(DirId(db(row)?));
        }
        Ok(ids)
    }
    pub fn path(&self, id: DirId) -> io::Result<Option<PathBuf>> {
        path_of(&self.conn, id)
    }
    pub fn policy(&self, id: DirId) -> io::Result<MountPolicy> {
        policy(&self.conn, id)
    }
    pub fn identity(&self, id: DirId) -> io::Result<Identity> {
        identity(&self.conn, id)
    }
    pub fn parent(&self, id: DirId) -> io::Result<Option<DirId>> {
        parent(&self.conn, id)
    }
    pub fn ancestors(&self, id: DirId) -> io::Result<Vec<DirId>> {
        ancestors(&self.conn, id)
    }
    pub fn checkpoint(&mut self) -> io::Result<()> {
        db(self.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)"))
    }
}

#[cfg(test)]
impl Store {
    /// Fill the actual TEMP B-tree to a tiny page limit. Verify the precise
    /// next name would fail before the actor receives the real stat result.
    pub(super) fn test_saturate_seen(&mut self, id: DirId, target: &[u8]) {
        let pages: i64 = self
            .conn
            .query_row("PRAGMA temp.page_count", [], |r| r.get(0))
            .unwrap();
        self.conn
            .query_row(
                &format!("PRAGMA temp.max_page_count={}", pages + 1),
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
        for n in 0..1024 {
            match self
                .conn
                .execute("INSERT INTO temp.seen VALUES(?,?)", params![id.0, target])
            {
                Ok(_) => {
                    self.conn
                        .execute(
                            "DELETE FROM temp.seen WHERE parent=? AND name=?",
                            params![id.0, target],
                        )
                        .unwrap();
                }
                Err(rusqlite::Error::SqliteFailure(code, _))
                    if code.code == rusqlite::ErrorCode::DiskFull =>
                {
                    return;
                }
                Err(e) => panic!("unexpected TEMP trial error: {e}"),
            }
            let name = format!("zz{:04}{}", n, "z".repeat(230)).into_bytes();
            match self
                .conn
                .execute("INSERT INTO temp.seen VALUES(?,?)", params![id.0, name])
            {
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(code, _))
                    if code.code == rusqlite::ErrorCode::DiskFull => {}
                Err(e) => panic!("unexpected TEMP filler error: {e}"),
            }
        }
        panic!("failed to reproduce actual SQLITE_FULL for target");
    }
    pub(super) fn test_restore_temp_limit(&mut self) {
        self.conn
            .query_row("PRAGMA temp.max_page_count=16384", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
    }
    pub(super) fn test_has_entry(&self, id: DirId, name: &[u8]) -> bool {
        get_entry(&self.conn, id, name).unwrap().is_some()
    }
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;

    #[test]
    fn wal_checkpoint_groups_pages_without_relaxing_durability_or_cache_budget() {
        let t = tempfile::tempdir().unwrap();
        let limits = Limits::default();
        let conn = open_db(&t.path().join("test.db"), limits).unwrap();
        let integer = |name| {
            conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(integer("wal_autocheckpoint"), 4096);
        assert_eq!(integer("synchronous"), 1); // NORMAL, never OFF
        assert_eq!(integer("cache_size"), -i64::from(limits.cache_kib));
        assert_eq!(integer("journal_size_limit"), 8 * 1024 * 1024);
        assert!(integer("max_page_count") * integer("page_size") <= limits.max_db_bytes as i64);
    }
}

#[cfg(test)]
mod compact_scan_tests {
    use super::*;

    fn meta(ino: u64, directory: bool, logical: u64) -> EntryMeta {
        EntryMeta {
            identity: Identity {
                dev: 1,
                ino,
                mount_id: 1,
                birth: Some((1, 0)),
                ctime: (1, 0),
            },
            kind: if directory {
                EntryKind::Directory
            } else {
                EntryKind::Regular
            },
            totals: Totals {
                logical,
                allocated: 512,
            },
            nlink: 1,
            mode: 0o700,
        }
    }
    fn entry(name: &[u8], meta: EntryMeta) -> ScanEntry {
        ScanEntry {
            name: name.to_vec(),
            meta,
        }
    }
    fn setup() -> (tempfile::TempDir, Store, DirId) {
        let t = tempfile::tempdir().unwrap();
        let mut s = Store::open(&t.path().join("private/index.db"), Limits::default()).unwrap();
        let id = s
            .resolve(
                Path::new("/fixture"),
                meta(1, true, 0),
                MountPolicy::SameMount,
            )
            .unwrap();
        (t, s, id)
    }
    fn scan(s: &mut Store, id: DirId, e: &[ScanEntry]) {
        let g = s.begin_directory(id).unwrap();
        s.observe_batch(id, g, e).unwrap();
        s.finish_directory(id, g, true, None).unwrap();
    }
    fn version(c: &Connection) -> i64 {
        c.query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    }
    fn make_v1(path: &Path) {
        let c = Connection::open(path).unwrap();
        c.execute_batch("DROP INDEX IF EXISTS entries_key; DROP INDEX IF EXISTS entries_scan; CREATE INDEX entries_key ON entries(key,kind); CREATE INDEX entries_scan ON entries(parent,generation); PRAGMA user_version=1;").unwrap();
    }
    #[test]
    fn v1_migration_retains_rows_last_good_and_requires_revalidation() {
        let (t, mut s, id) = setup();
        scan(&mut s, id, &[entry(b"old", meta(2, false, 17))]);
        let before = get_entry(&s.conn, id, b"old").unwrap().unwrap();
        let last = s.lookup(id).unwrap().last;
        let path = t.path().join("private/index.db");
        drop(s);
        make_v1(&path);
        let c = Connection::open(&path).unwrap();
        c.execute("UPDATE health SET clean=0", []).unwrap();
        drop(c);
        let mut s = Store::open(&path, Limits::default()).unwrap();
        assert_eq!(version(&s.conn), 2);
        let after = get_entry(&s.conn, id, b"old").unwrap().unwrap();
        assert_eq!(
            (after.key, after.generation, after.l),
            (before.key, before.generation, before.l)
        );
        let snap = s.lookup(id).unwrap();
        assert_eq!(snap.last, last);
        assert_eq!(snap.freshness, Freshness::Stale);
        scan(&mut s, id, &[entry(b"old", meta(2, false, 17))]);
        assert_eq!(s.lookup(id).unwrap().last, last);
        assert_eq!(s.lookup(id).unwrap().freshness, Freshness::Verified);
    }
    #[test]
    fn unknown_v1_shape_and_future_version_are_not_quarantined() {
        let (t, s, _) = setup();
        let path = t.path().join("private/index.db");
        drop(s);
        make_v1(&path);
        let c = Connection::open(&path).unwrap();
        c.execute_batch(
            "DROP INDEX entries_scan; CREATE INDEX entries_scan ON entries(generation,parent);",
        )
        .unwrap();
        drop(c);
        assert!(Store::open(&path, Limits::default()).is_err());
        let c = Connection::open(&path).unwrap();
        assert_eq!(version(&c), 1);
        c.execute_batch("PRAGMA user_version=99;").unwrap();
        drop(c);
        assert!(Store::open(&path, Limits::default()).is_err());
        let c = Connection::open(&path).unwrap();
        assert_eq!(version(&c), 99);
        drop(c);
        assert!(!fs::read_dir(path.parent().unwrap()).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".invalid-")
        }));
    }
    #[test]
    fn compact_index_keeps_exact_identity_and_nlink_one_aliases() {
        let (_t, mut s, id) = setup();
        let a = meta(9, false, 10);
        let mut b = a;
        b.identity.birth = Some((2, 0));
        scan(&mut s, id, &[entry(b"a", a), entry(b"different-birth", b)]);
        let mut link = a;
        link.nlink = 2;
        s.apply_entry(id, b"a-link", Some(link)).unwrap();
        let key = graph_key(a.identity, MountPolicy::SameMount);
        let aliases = alias_entries(&s.conn, &key).unwrap();
        assert_eq!(aliases.len(), 2);
        assert!(aliases.iter().all(|(_, _, e)| e.key == key));
        let sql: String = s
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name='entries_key'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sql.contains("substr(key,1,16)"));
        assert_eq!(s.lookup(id).unwrap().last.unwrap().logical, 20);
    }
    #[test]
    fn unchanged_revalidation_uses_transient_seen_and_retains_live_create_move() {
        let (_t, mut s, id) = setup();
        scan(
            &mut s,
            id,
            &[
                entry(b"same", meta(2, false, 5)),
                entry(b"gone", meta(3, false, 7)),
                entry(b"mover", meta(4, false, 9)),
            ],
        );
        let old = get_entry(&s.conn, id, b"same").unwrap().unwrap().generation;
        let g = s.begin_directory(id).unwrap();
        s.observe_batch(id, g, &[entry(b"same", meta(2, false, 5))])
            .unwrap();
        assert_eq!(
            get_entry(&s.conn, id, b"same").unwrap().unwrap().generation,
            old
        );
        s.move_entry(id, b"mover", id, b"moved", meta(4, false, 9))
            .unwrap();
        s.apply_entry(id, b"event", Some(meta(5, false, 11)))
            .unwrap();
        s.apply_entry(id, b"event", None).unwrap();
        s.apply_entry(id, b"event", Some(meta(6, false, 13)))
            .unwrap();
        s.finish_directory(id, g, true, None).unwrap();
        assert_eq!(s.lookup(id).unwrap().last.unwrap().logical, 27);
        assert!(get_entry(&s.conn, id, b"gone").unwrap().is_none());
    }
    #[test]
    fn missing_marker_cannot_prune_or_verify_and_overflow_clears_previous_marker() {
        let (_t, mut s, id) = setup();
        scan(&mut s, id, &[entry(b"old", meta(2, false, 9))]);
        let last = s.lookup(id).unwrap().last;
        let g = s.begin_directory(id).unwrap();
        s.conn
            .execute("DELETE FROM temp.active_scan WHERE parent=?", [id.0])
            .unwrap();
        assert!(s.finish_directory(id, g, true, None).is_err());
        assert_eq!(s.lookup(id).unwrap().last, last);
        assert!(get_entry(&s.conn, id, b"old").unwrap().is_some());
        assert_ne!(s.lookup(id).unwrap().freshness, Freshness::Verified);
        s.mark_all_stale(Reason::Overflow).unwrap();
        let next = s.begin_directory(id).unwrap();
        assert!(s.observe_batch(id, g, &[]).is_err());
        s.observe_batch(id, next, &[entry(b"old", meta(2, false, 9))])
            .unwrap();
        s.finish_directory(id, next, true, None).unwrap();
        assert_eq!(s.lookup(id).unwrap().freshness, Freshness::Verified);
    }
    #[test]
    fn temp_full_rolls_back_observation_preserves_last_good_then_repairs() {
        let (_t, mut s, id) = setup();
        scan(&mut s, id, &[entry(b"old", meta(2, false, 9))]);
        let last = s.lookup(id).unwrap().last;
        let g = s.begin_directory(id).unwrap();
        let pages: i64 = s
            .conn
            .query_row("PRAGMA temp.page_count", [], |r| r.get(0))
            .unwrap();
        s.conn
            .query_row(
                &format!("PRAGMA temp.max_page_count={}", pages + 1),
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
        let e: Vec<_> = (0..512)
            .map(|i| {
                entry(
                    format!("{i:04}-{}", "x".repeat(220)).as_bytes(),
                    meta(100 + i, false, 1),
                )
            })
            .collect();
        assert!(s.observe_batch(id, g, &e).is_err());
        assert_eq!(s.lookup(id).unwrap().last, last);
        assert_eq!(
            s.conn
                .query_row("SELECT count(*) FROM entries", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        s.finish_directory(id, g, false, Some(Reason::Limit))
            .unwrap();
        assert_eq!(s.lookup(id).unwrap().last, last);
        assert_ne!(s.lookup(id).unwrap().freshness, Freshness::Verified);
        s.conn
            .query_row("PRAGMA temp.max_page_count=16384", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        scan(&mut s, id, &[entry(b"old", meta(2, false, 9))]);
        assert_eq!(s.lookup(id).unwrap().freshness, Freshness::Verified);
    }
    #[test]
    fn migration_ddl_failure_rolls_back_v1_without_losing_rows() {
        let (t, mut s, id) = setup();
        scan(&mut s, id, &[entry(b"old", meta(2, false, 17))]);
        let last = s.lookup(id).unwrap().last;
        let path = t.path().join("private/index.db");
        drop(s);
        make_v1(&path);
        let mut c = Connection::open(&path).unwrap();
        assert!(known_v1_schema(&c).unwrap());
        let error = migrate_v1(
            &mut c,
            "CREATE INDEX entries_key ON entries(nonexistent_column)",
        )
        .unwrap_err();
        assert!(error.to_string().contains("index v1 migration failed"));
        assert_eq!(version(&c), 1);
        assert!(known_v1_schema(&c).unwrap());
        assert_eq!(get_entry(&c, id, b"old").unwrap().unwrap().l, 17);
        drop(c);
        let s = Store::open(&path, Limits::default()).unwrap();
        assert_eq!(version(&s.conn), 2);
        assert_eq!(s.lookup(id).unwrap().last, last);
        assert_eq!(s.lookup(id).unwrap().freshness, Freshness::Stale);
        assert!(!fs::read_dir(path.parent().unwrap()).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".invalid-")
        }));
    }
    #[test]
    fn alias_side_effect_does_not_mark_unseen_name_in_active_scan() {
        let (_t, mut s, id) = setup();
        let mut a = meta(9, false, 10);
        a.nlink = 2;
        scan(&mut s, id, &[entry(b"a", a), entry(b"unseen-alias", a)]);
        let g = s.begin_directory(id).unwrap();
        a.totals.logical = 14;
        a.identity.ctime = (2, 0);
        s.observe_batch(id, g, &[entry(b"a", a)]).unwrap();
        assert_eq!(
            get_entry(&s.conn, id, b"unseen-alias").unwrap().unwrap().l,
            14
        );
        s.finish_directory(id, g, true, None).unwrap();
        assert!(get_entry(&s.conn, id, b"unseen-alias").unwrap().is_none());
        assert_eq!(s.lookup(id).unwrap().last.unwrap().logical, 14);
    }
    #[test]
    fn first_empty_scan_needs_no_seen_rows_and_retains_live_create() {
        let (_t, mut s, id) = setup();
        let g = s.begin_directory(id).unwrap();
        assert!(!scan_track(&s.conn, id, num(g.0).unwrap()).unwrap());
        s.apply_entry(id, b"created", Some(meta(6, false, 11)))
            .unwrap();
        assert_eq!(
            s.conn
                .query_row("SELECT count(*) FROM temp.seen", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        s.finish_directory(id, g, true, None).unwrap();
        assert_eq!(s.lookup(id).unwrap().last.unwrap().logical, 11);
        assert_eq!(
            s.conn
                .query_row("SELECT count(*) FROM temp.active_scan", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn detached_subtree_clears_seen_witnesses_and_rebind_repairs() {
        let (_t, mut s, id) = setup();
        let cmeta = meta(3, true, 0);
        let g = s.begin_directory(id).unwrap();
        let child = s.observe_batch(id, g, &[entry(b"child", cmeta)]).unwrap()[0].1;
        s.finish_directory(id, g, true, None).unwrap();
        scan(&mut s, child, &[entry(b"file", meta(4, false, 9))]);
        let g = s.begin_directory(child).unwrap();
        s.observe_batch(child, g, &[entry(b"file", meta(4, false, 9))])
            .unwrap();
        assert!(scan_track(&s.conn, child, num(g.0).unwrap()).unwrap());
        s.apply_entry(id, b"child", None).unwrap();
        assert!(scan_track(&s.conn, child, num(g.0).unwrap()).is_err());
        assert_eq!(
            s.conn
                .query_row(
                    "SELECT count(*) FROM temp.seen WHERE parent=?",
                    [child.0],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert!(s.finish_directory(child, g, true, None).is_err());
        assert_eq!(
            s.apply_entry(id, b"child", Some(cmeta)).unwrap(),
            Some(child)
        );
        assert_ne!(s.lookup(child).unwrap().freshness, Freshness::Verified);
        scan(&mut s, child, &[entry(b"file", meta(4, false, 9))]);
        assert_eq!(s.lookup(child).unwrap().last.unwrap().logical, 9);
    }
    #[test]
    fn direct_nested_resolve_during_parent_scan_marks_existing_child() {
        let (_t, mut s, id) = setup();
        let cmeta = meta(3, true, 0);
        let g = s.begin_directory(id).unwrap();
        let child = s.observe_batch(id, g, &[entry(b"child", cmeta)]).unwrap()[0].1;
        s.finish_directory(id, g, true, None).unwrap();
        scan(&mut s, child, &[entry(b"file", meta(4, false, 9))]);
        let g = s.begin_directory(id).unwrap();
        assert_eq!(
            s.resolve(Path::new("/fixture/child"), cmeta, MountPolicy::SameMount)
                .unwrap(),
            child
        );
        s.finish_directory(id, g, true, None).unwrap();
        assert_eq!(s.lookup(id).unwrap().last.unwrap().logical, 9);
        assert_eq!(
            s.path(child).unwrap().as_deref(),
            Some(Path::new("/fixture/child"))
        );
    }
    #[test]
    fn invalid_paired_live_observation_rolls_back_parent_refresh_and_source() {
        let (_t, mut s, id) = setup();
        let other = s
            .resolve(
                Path::new("/other"),
                meta(8, true, 0),
                MountPolicy::SameMount,
            )
            .unwrap();
        scan(&mut s, id, &[entry(b"old", meta(2, false, 9))]);
        scan(&mut s, other, &[entry(b"keep", meta(4, false, 3))]);
        let old = s.lookup(id).unwrap().last;
        let last = s.lookup(other).unwrap().last;
        let mut bad = meta(2, false, 9);
        bad.totals.logical = u64::MAX;
        let mut parent = meta(8, true, 0);
        parent.totals.allocated = 8192;
        assert!(
            s.apply_live_edit(
                LiveObservation {
                    id: other,
                    name: b"new",
                    parent: Some(parent),
                    entry: Some(bad)
                },
                Some(LiveObservation {
                    id,
                    name: b"old",
                    parent: Some(meta(1, true, 0)),
                    entry: None
                })
            )
            .is_err()
        );
        assert_eq!(s.lookup(id).unwrap().last, old);
        assert_eq!(s.lookup(other).unwrap().last, last);
        assert!(get_entry(&s.conn, id, b"old").unwrap().is_some());
        assert!(get_entry(&s.conn, other, b"new").unwrap().is_none());
    }
    #[test]
    fn scan_batch_accepts_2048_and_rejects_2049_atomically() {
        let (_t, mut s, id) = setup();
        let g = s.begin_directory(id).unwrap();
        let rows: Vec<_> = (0..2049)
            .map(|i| entry(format!("row-{i}").as_bytes(), meta(100 + i, false, 1)))
            .collect();
        assert!(s.observe_batch(id, g, &rows).is_err());
        assert_eq!(
            s.conn
                .query_row("SELECT count(*) FROM entries", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        s.observe_batch(id, g, &rows[..2048]).unwrap();
        assert_eq!(
            s.conn
                .query_row("SELECT count(*) FROM entries", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2048
        );
        s.finish_directory(id, g, true, None).unwrap();
        assert_eq!(s.lookup(id).unwrap().last.unwrap().logical, 2048);
        assert_eq!(s.lookup(id).unwrap().freshness, Freshness::Verified);
    }
}
