//! The Daemon's file descriptors (#203): how many are open, its limit, and naming it when they run out. A Daemon that
//! leaked sockets on reconnects ran into macOS's default limit of 256 after days of network trouble; with no fd left,
//! even the address lookup fails ("nodename nor servname provided"), so the Catalogue never logged in again.

/// The most the Daemon raises its own soft limit to: far more than it needs (a few dozen), and below macOS's
/// `OPEN_MAX` (10240), past which `setrlimit` refuses.
pub const RAISE_TO: u64 = 8192;

/// How many file descriptors this process has open. `/dev/fd` lists them on both OSes (on Linux it's
/// `/proc/self/fd`); the directory's own descriptor, open while it's read, isn't counted.
pub fn open() -> Option<usize> {
    std::fs::read_dir("/dev/fd").ok().map(|d| d.count().saturating_sub(1))
}

/// The soft and hard `RLIMIT_NOFILE` (`RLIM_INFINITY` is `u64::MAX`; `rlim_t` is `u64` on both OSes).
pub fn limits() -> Option<(u64, u64)> {
    let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit only fills the struct it's given
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) } == 0).then_some((l.rlim_cur, l.rlim_max))
}

/// The soft limit to raise `soft` to, with this hard limit: up to [`RAISE_TO`], never above `hard`, never lower than
/// it is.
pub fn raised(soft: u64, hard: u64) -> u64 {
    soft.max(hard.min(RAISE_TO))
}

/// At Daemon start: the soft limit up to the hard one, at most [`RAISE_TO`] (macOS starts at 256, Linux at 1024), so
/// a slow leak or a busy moment doesn't take the network away. Logged before and after.
pub fn raise_limit() {
    let Some((soft, hard)) = limits() else {
        tracing::debug!("open files: the limit can't be read");
        return;
    };
    let tries = raises(soft, hard);
    if tries.is_empty() {
        tracing::debug!("open files: limit {soft} (hard {})", shown(hard));
        return;
    }
    for want in tries {
        let l = libc::rlimit { rlim_cur: want, rlim_max: hard };
        // SAFETY: setrlimit only reads the struct it's given; the soft limit stays within the hard one
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &l) } == 0 {
            tracing::debug!("open files: limit raised from {soft} to {} (hard {})", limits().map_or(want, |l| l.0), shown(hard));
            return;
        }
        tracing::warn!("open files: couldn't raise the limit from {soft} to {want}: {}", std::io::Error::last_os_error());
    }
}

/// The soft limits to try in turn: [`raised`], then half of it in case that's refused (a hard limit the kernel
/// caps lower than it says); none above the hard limit or at or below `soft`.
pub fn raises(soft: u64, hard: u64) -> Vec<u64> {
    let want = raised(soft, hard);
    [want, want / 2].into_iter().filter(|&w| w > soft).collect()
}

fn shown(limit: u64) -> String {
    if limit == libc::RLIM_INFINITY { "unlimited".into() } else { limit.to_string() }
}

/// Open and soft limit now, for the health view.
pub fn in_use() -> Option<(u64, u64)> {
    Some((open()? as u64, limits()?.0))
}

/// Does this failure come from running out of file descriptors? Either the error says so (EMFILE, ENFILE: "too many
/// open files"), or the process is at its limit: then even an address lookup fails, with an error that names
/// something else (macOS: "nodename nor servname provided").
pub fn ran_out(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut next = Some(e);
    while let Some(e) = next {
        if says_ran_out(&e.to_string()) || e.downcast_ref::<std::io::Error>().and_then(|e| e.raw_os_error()).is_some_and(|c| c == libc::EMFILE || c == libc::ENFILE) {
            return true;
        }
        next = e.source();
    }
    in_use().is_some_and(|(open, limit)| at_limit(open, limit))
}

fn says_ran_out(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("too many open files") || t.contains("os error 24") || t.contains("os error 23")
}

/// Within a few of the limit: the next socket or lookup may fail.
pub fn at_limit(open: u64, limit: u64) -> bool {
    open + 8 >= limit
}

/// Logs a failure that came from running out of file descriptors as such, at warn: `what` failed, how many are open
/// of how many. Says whether it did.
pub fn warn_if_ran_out(what: &str, e: &(dyn std::error::Error + 'static)) -> bool {
    if !ran_out(e) {
        return false;
    }
    match in_use() {
        Some((open, limit)) => tracing::warn!("{what}: too many open files ({open} open, limit {limit}): {e}"),
        None => tracing::warn!("{what}: too many open files: {e}"),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_soft_limit_goes_up_to_the_hard_one_within_the_cap() {
        // macOS: 256 soft, unlimited hard
        assert_eq!(raised(256, u64::MAX), RAISE_TO);
        // Linux: 1024 soft, 524288 hard
        assert_eq!(raised(1024, 524_288), RAISE_TO);
        // a low hard limit is as far as it goes
        assert_eq!(raised(256, 1024), 1024);
        // a soft limit already higher stays
        assert_eq!(raised(65_536, 524_288), 65_536);
        // refused, it's tried once more at half
        assert_eq!(raises(256, u64::MAX), [RAISE_TO, RAISE_TO / 2]);
        assert_eq!(raises(256, 1024), [1024, 512]);
        // half would be no raise: not tried
        assert_eq!(raises(1024, 1500), [1500]);
        assert!(raises(65_536, 524_288).is_empty());
    }

    #[test]
    fn running_out_is_named() {
        let emfile = std::io::Error::from_raw_os_error(libc::EMFILE);
        assert!(ran_out(&emfile));
        let wrapped = anyhow::Error::new(emfile).context("couldn't reach Spotify");
        assert!(ran_out(wrapped.as_ref()));
        assert!(ran_out(&librespot_core::Error::unavailable(std::io::Error::from_raw_os_error(libc::EMFILE))));
        // another failure, with fds to spare, isn't
        assert!(!ran_out(&std::io::Error::from(std::io::ErrorKind::ConnectionRefused)));
    }

    #[test]
    fn this_process_counts_its_fds_and_its_limit() {
        use std::os::fd::AsRawFd;
        // (other tests open and close fds meanwhile: checked by what's listed, not by a difference in the count)
        let f = std::fs::File::open("/dev/null").unwrap();
        let fd = f.as_raw_fd().to_string();
        let listed = std::fs::read_dir("/dev/fd").unwrap().any(|e| e.unwrap().file_name().to_str() == Some(fd.as_str()));
        assert!(listed, "fd {fd} isn't listed");
        assert!(open().unwrap() >= 4, "stdin, stdout, stderr and {fd}");
        drop(f);
        let (soft, hard) = limits().unwrap();
        assert!(soft > 0 && soft <= hard);
        assert!(at_limit(250, 256) && !at_limit(100, 256));
    }
}
