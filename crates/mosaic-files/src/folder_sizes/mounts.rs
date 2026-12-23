//! Kernel interfaces expose synthetic inode/block values, not file storage.
//! Classify the actual mounted filesystem rather than directory names: a
//! perfectly ordinary user's directory named "proc" still has a real size.
use std::{
    collections::HashSet,
    fs,
    io::{self, BufRead},
};

pub(super) fn read() -> io::Result<Vec<u8>> {
    fs::read("/proc/self/mountinfo")
}

#[cfg(test)]
pub(super) fn virtual_devices() -> HashSet<u64> {
    read()
        .map(|snapshot| parse(snapshot.as_slice()))
        .unwrap_or_default()
}

pub(super) fn parse(input: impl BufRead) -> HashSet<u64> {
    let mut ids = HashSet::new();
    for line in input.split(b'\n').map_while(Result::ok) {
        let mut fields = line.split(|b| *b == b' ');
        let Some(device) = fields.nth(2) else {
            continue;
        };
        let Some(mount) = fields.nth(1) else { continue };
        if !fields.any(|f| f == b"-") {
            continue;
        }
        let Some(kind) = fields.next() else { continue };
        let kernel = matches!(
            kind,
            b"proc"
                | b"sysfs"
                | b"devtmpfs"
                | b"devpts"
                | b"cgroup"
                | b"cgroup2"
                | b"securityfs"
                | b"debugfs"
                | b"tracefs"
                | b"configfs"
                | b"pstore"
                | b"bpf"
                | b"efivarfs"
                | b"mqueue"
                | b"hugetlbfs"
                | b"autofs"
                | b"fusectl"
                | b"binfmt_misc"
                | b"nsfs"
                | b"rpc_pipefs"
        ) || (mount == b"/dev" && matches!(kind, b"tmpfs" | b"ramfs"));
        if !kernel {
            continue;
        }
        let Some((a, b)) = std::str::from_utf8(device)
            .ok()
            .and_then(|d| d.split_once(':'))
        else {
            continue;
        };
        if let (Ok(a), Ok(b)) = (a.parse(), b.parse()) {
            ids.insert(rustix::fs::makedev(a, b));
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    #[test]
    fn actual_kernel_devices_only_not_real_tmpfs_or_named_directories() {
        let mounts = b"10 1 0:81 / /test/proc rw - proc proc rw\n11 1 0:82 / /dev rw - tmpfs dev rw\n12 1 0:83 / /dev/shm rw - tmpfs tmpfs rw\n13 1 8:1 / /home/users/proc rw - ext4 /dev/sda1 rw\n14 1 0:84 / /tmp rw - tmpfs tmpfs rw\n";
        assert_eq!(
            super::parse(mounts.as_slice()),
            [rustix::fs::makedev(0, 81), rustix::fs::makedev(0, 82)].into()
        );
    }
}
