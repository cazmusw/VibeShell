#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stat {
    pub pid: i32,
    pub name: String,
    pub state: u8,
    pub parent_pid: i32,
    pub session_pid: i32,
    pub ticks: u64,
    pub threads: u32,
    pub nice: i32,
    pub start_time: u64,
}

pub fn parse_pid(value: &[u8]) -> Option<i32> {
    if !value.iter().all(u8::is_ascii_digit) {
        return None;
    }

    let pid = str::from_utf8(value).ok()?.parse().ok()?;
    (pid > 0).then_some(pid)
}

pub fn parse_stat(record: &[u8]) -> Option<Stat> {
    let open = record.iter().position(|byte| *byte == b'(')?;
    let close = record.iter().rposition(|byte| *byte == b')')?;
    let pid = parse_pid(record[..open].strip_suffix(b" ")?)?;
    let name = String::from_utf8_lossy(record.get(open + 1..close)?).into_owned();
    let suffix = record.get(close + 1..)?.strip_prefix(b" ")?;
    let mut fields = str::from_utf8(suffix).ok()?.split_ascii_whitespace();
    let [state] = fields.next()?.as_bytes() else {
        return None;
    };
    let parent_pid = fields.next()?.parse().ok()?;
    let session_pid = fields.nth(1)?.parse().ok()?;
    // /proc/PID/stat: utime/stime (14–15), nice (19), threads (20), start (22).
    let user = fields.nth(7)?.parse::<u64>().ok()?;
    let ticks = user.checked_add(fields.next()?.parse().ok()?)?;
    let nice = fields.nth(3)?.parse().ok()?;
    let threads = fields.next()?.parse().ok()?;
    let start_time = fields.nth(1)?.parse().ok()?;

    Some(Stat {
        pid,
        name,
        state: *state,
        parent_pid,
        session_pid,
        ticks,
        threads,
        nice,
        start_time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_comm_with_closing_parentheses_whitespace_and_invalid_utf8() {
        let stat = parse_stat(
            b"42 (worker ) with\nspace\xff)) S 7 42 23 0 -1 0 1 2 3 4 5 6 7 8 20 0 1 0 98765 0\n",
        )
        .expect("valid stat record");

        assert_eq!(stat.pid, 42);
        assert_eq!(stat.name, "worker ) with\nspace\u{fffd})");
        assert_eq!(stat.state, b'S');
        assert_eq!(stat.parent_pid, 7);
        assert_eq!(stat.session_pid, 23);
        assert_eq!((stat.ticks, stat.nice, stat.threads), (11, 0, 1));
        assert_eq!(stat.start_time, 98765);
    }

    #[test]
    fn accepts_only_positive_decimal_pids() {
        assert_eq!(parse_pid(b"42"), Some(42));
        for invalid in [b"0".as_slice(), b"-1", b"+42", b"42 ", b"2147483648", b""] {
            assert_eq!(parse_pid(invalid), None);
        }
    }

    #[test]
    fn rejects_stat_without_a_start_time() {
        assert_eq!(parse_stat(b"42 (worker) S 7 42 23\n"), None);
    }
}
