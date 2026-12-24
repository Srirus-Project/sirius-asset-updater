//! CPU usage of this process and its descendants, measured at most once per interval for everybody.
use crate::pause::{check, pause};
use sirius_asset_core::Error;
use std::{
    sync::{atomic::AtomicBool, Mutex, OnceLock, TryLockError},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Sampler {
    last: Option<Instant>,
    percent: f64,
    #[cfg(target_os = "linux")]
    previous: std::collections::BTreeMap<u32, (u64, u64)>,
}
/// Usage in percent of one core, at most `interval_ms` old.
pub(crate) fn sample(
    interval_ms: u64,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<f64, Error> {
    static STATE: OnceLock<Mutex<Sampler>> = OnceLock::new();
    sample_from(
        STATE.get_or_init(Default::default),
        interval_ms,
        cancel,
        deadline,
    )
}
fn sample_from(
    state: &Mutex<Sampler>,
    interval_ms: u64,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<f64, Error> {
    loop {
        check(cancel, deadline)?;
        match state.try_lock() {
            Ok(mut state) => {
                if state
                    .last
                    .is_some_and(|last| last.elapsed() < Duration::from_millis(interval_ms))
                {
                    return Ok(state.percent);
                }
                let value = state.refresh(cancel, deadline)?;
                state.percent = value;
                state.last = Some(Instant::now());
                return Ok(value);
            }
            Err(TryLockError::WouldBlock) => pause(cancel, deadline, Duration::from_millis(20))?,
            Err(TryLockError::Poisoned(_)) => return Err(Error::Verification),
        }
    }
}
impl Sampler {
    #[cfg(target_os = "linux")]
    fn refresh(&mut self, cancel: &AtomicBool, deadline: Instant) -> Result<f64, Error> {
        use std::io::Read;
        let mut rows = Vec::new();
        for (index, entry) in std::fs::read_dir("/proc")
            .map_err(|_| Error::Io)?
            .enumerate()
        {
            if index > 100_000 {
                return Err(Error::Size);
            }
            check(cancel, deadline)?;
            let entry = entry.map_err(|_| Error::Io)?;
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(file) = std::fs::File::open(entry.path().join("stat")) else {
                continue;
            };
            let mut stat = String::new();
            if file.take(16_385).read_to_string(&mut stat).is_err() || stat.len() > 16_384 {
                continue;
            }
            if let Some((ppid, start, ticks)) = parse_stat(&stat) {
                rows.push((pid, ppid, start, ticks));
            }
        }
        let tree = tree_ticks(std::process::id(), &rows)?;
        // SAFETY: sysconf has no pointer arguments; an unavailable clock rate fails explicitly.
        let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if ticks_per_second <= 0 {
            return Err(Error::Io);
        }
        let usage = self
            .last
            .map(|last| {
                delta_ticks(&self.previous, &tree) as f64
                    / ticks_per_second as f64
                    / last.elapsed().as_secs_f64().max(0.001)
                    * 100.0
            })
            .unwrap_or(0.0);
        self.previous = tree;
        Ok(usage)
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    fn refresh(&mut self, cancel: &AtomicBool, deadline: Instant) -> Result<f64, Error> {
        use std::io::{Read, Seek};
        use std::process::{Command, Stdio};
        let mut output = tempfile::tempfile().map_err(|_| Error::Io)?;
        let mut child = Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,pcpu="])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(output.try_clone().map_err(|_| Error::Io)?)
            .spawn()
            .map_err(|_| Error::Io)?;
        let sample_deadline = deadline.min(Instant::now() + Duration::from_secs(2));
        let result = (|| loop {
            check(cancel, sample_deadline)?;
            if output.metadata().map_err(|_| Error::Io)?.len() > 4 * 1024 * 1024 {
                return Err(Error::Size);
            }
            if let Some(status) = child.try_wait().map_err(|_| Error::Io)? {
                if !status.success() {
                    return Err(Error::Io);
                }
                output.rewind().map_err(|_| Error::Io)?;
                let mut bytes = String::new();
                (&mut output)
                    .take(4 * 1024 * 1024 + 1)
                    .read_to_string(&mut bytes)
                    .map_err(|_| Error::Io)?;
                if bytes.len() > 4 * 1024 * 1024 {
                    return Err(Error::Size);
                }
                return ps_percent(std::process::id(), child.id(), &bytes);
            }
            pause(cancel, sample_deadline, Duration::from_millis(20))?;
        })();
        // Always reap, including cancellation/timeout/read failure.
        if result.is_err() {
            let _ = child.kill();
        }
        let _ = child.wait();
        result
    }
    #[cfg(not(unix))]
    fn refresh(&mut self, _: &AtomicBool, _: Instant) -> Result<f64, Error> {
        Err(Error::Config)
    }
}
#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &str) -> Option<(u32, u64, u64)> {
    let fields: Vec<_> = stat.rsplit_once(") ")?.1.split_whitespace().collect();
    Some((
        fields.get(1)?.parse().ok()?,
        fields.get(19)?.parse().ok()?,
        fields
            .get(11)?
            .parse::<u64>()
            .ok()?
            .checked_add(fields.get(12)?.parse().ok()?)?,
    ))
}
#[cfg(any(target_os = "linux", test))]
fn tree_ticks(
    root: u32,
    rows: &[(u32, u32, u64, u64)],
) -> Result<std::collections::BTreeMap<u32, (u64, u64)>, Error> {
    let mut children = std::collections::BTreeMap::<u32, Vec<u32>>::new();
    let mut values = std::collections::BTreeMap::new();
    for &(pid, ppid, start, ticks) in rows {
        children.entry(ppid).or_default().push(pid);
        if values.insert(pid, (start, ticks)).is_some() {
            return Err(Error::Verification);
        }
    }
    if !values.contains_key(&root) {
        return Err(Error::Io);
    }
    let mut result = std::collections::BTreeMap::new();
    let mut pending = vec![root];
    while let Some(pid) = pending.pop() {
        if result.contains_key(&pid) {
            continue;
        }
        result.insert(pid, values[&pid]);
        if let Some(children) = children.get(&pid) {
            pending.extend(children);
        }
    }
    Ok(result)
}
#[cfg(any(target_os = "linux", test))]
fn delta_ticks(
    previous: &std::collections::BTreeMap<u32, (u64, u64)>,
    current: &std::collections::BTreeMap<u32, (u64, u64)>,
) -> u64 {
    current.iter().fold(0u64, |total, (pid, &(start, ticks))| {
        let delta = match previous.get(pid) {
            Some(&(old_start, old_ticks)) if old_start == start => ticks.saturating_sub(old_ticks),
            _ => ticks,
        };
        total.saturating_add(delta)
    })
}
#[cfg(any(all(unix, not(target_os = "linux")), test))]
fn ps_percent(root: u32, sampler: u32, text: &str) -> Result<f64, Error> {
    let mut rows = std::collections::BTreeMap::new();
    let mut children = std::collections::BTreeMap::<u32, Vec<u32>>::new();
    for line in text.lines() {
        let parts: Vec<_> = line.split_whitespace().collect();
        if parts.len() != 3 {
            return Err(Error::Verification);
        }
        let pid = parts[0].parse::<u32>().map_err(|_| Error::Verification)?;
        let ppid = parts[1].parse::<u32>().map_err(|_| Error::Verification)?;
        let usage = parts[2].parse::<f64>().map_err(|_| Error::Verification)?;
        if !usage.is_finite() || usage < 0.0 || rows.insert(pid, usage).is_some() {
            return Err(Error::Verification);
        }
        children.entry(ppid).or_default().push(pid);
    }
    if !rows.contains_key(&root) {
        return Err(Error::Io);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut pending = vec![root];
    let mut total = 0.0;
    while let Some(pid) = pending.pop() {
        if pid == sampler || !seen.insert(pid) {
            continue;
        }
        total += rows[&pid];
        if let Some(children) = children.get(&pid) {
            pending.extend(children);
        }
    }
    Ok(total)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    #[test]
    fn process_tree_sampling_ignores_unrelated_work_and_handles_exited_or_reused_pids() {
        let old = tree_ticks(
            10,
            &[
                (10, 1, 1, 100),
                (11, 10, 2, 500),
                (12, 10, 3, 20),
                (90, 1, 1, 99999),
            ],
        )
        .unwrap();
        let new = tree_ticks(
            10,
            &[
                (10, 1, 1, 130),
                (12, 10, 3, 25),
                (13, 12, 4, 7),
                (11, 10, 5, 4),
            ],
        )
        .unwrap();
        assert_eq!(delta_ticks(&old, &new), 46);
        assert_eq!(
            ps_percent(
                10,
                13,
                "10 1 20.0\n11 10 130.5\n12 11 40\n13 10 200\n90 1 9000\n"
            )
            .unwrap(),
            190.5
        );
        assert!(ps_percent(10, 13, "10 1 NaN").is_err());
        assert!(tree_ticks(99, &[(10, 1, 1, 0)]).is_err());
        let mut fields = vec!["0"; 20];
        fields[0] = "S";
        fields[1] = "1";
        fields[11] = "4";
        fields[12] = "7";
        fields[19] = "99";
        assert_eq!(
            parse_stat(&format!("10 (name with ) spaces) {}", fields.join(" "))),
            Some((1, 99, 11))
        );
        assert!(parse_stat("broken").is_none());
    }
    #[cfg(unix)]
    #[test]
    fn host_sampler_reads_real_process_tree_without_a_shell() {
        let mut sampler = Sampler::default();
        let usage = sampler
            .refresh(
                &AtomicBool::new(false),
                Instant::now() + Duration::from_secs(5),
            )
            .unwrap();
        assert!(usage.is_finite() && usage >= 0.0);
    }
    #[test]
    fn waiting_for_the_sample_of_another_thread_ends_with_the_deadline_or_cancellation() {
        let state = Mutex::new(Sampler::default());
        let cancel = AtomicBool::new(false);
        let held = state.lock().unwrap();
        let started = Instant::now();
        let result = sample_from(&state, 50, &cancel, started + Duration::from_millis(50));
        assert!(
            matches!(result, Err(Error::Export(message)) if message == "CPU throttle timed out")
        );
        std::thread::scope(|scope| {
            let waiter =
                scope.spawn(|| sample_from(&state, 50, &cancel, started + Duration::from_secs(60)));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!waiter.is_finished());
            cancel.store(true, Ordering::Relaxed);
            assert!(matches!(waiter.join().unwrap(), Err(Error::Cancelled)));
        });
        assert!(started.elapsed() < Duration::from_secs(10));
        drop(held);
        // The next caller gets the last value while it is recent, whatever the usage is by then.
        cancel.store(false, Ordering::Relaxed);
        *state.lock().unwrap() = Sampler {
            last: Some(Instant::now()),
            percent: 42.0,
            ..Sampler::default()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(
            sample_from(&state, 60_000, &cancel, deadline).unwrap(),
            42.0
        );
    }
}
