//! D158–159. Only the pools shared across calls scale. S2 advertises
//! assemblies (64 MiB) in hello. Keep those, all other wire limits,
//! per-connection work/windows, deadlines and page units fixed. D76 pays
//! once for one decode. Frontier maps and frame scratch serve one job,
//! delivery history is on disk, and folder, edit and document limits are
//! independent of admission. The two MAIN trees are outside these budgets.
#[cfg(any(target_os = "linux", test))]
mod linux;

use super::{Config, MissingLimits, PageUnits, VersionLimits};
use deve_ledger::store::Allowance as Pool;
use deve_protocol::limits::HostLimits;
use std::{ffi::OsStr, sync::Arc};
use tokio::sync::Notify;

/// Retention shared by the writers. Each registry has its own short lock.
pub(super) struct Budgets {
    pub versions: Arc<std::sync::Mutex<super::Versions>>,
    pub missing: Arc<super::missing::Judgments>,
    pub views: Arc<Pool>,
    pub replicas: Arc<Pool>,
    pub pressure: Arc<Notify>,
    /// Rung after a commit, after a change of the rights and by a peer that
    /// has everything.
    pub moved: Arc<Notify>,
}

impl Budgets {
    pub fn new(config: &Config) -> std::io::Result<Arc<Self>> {
        let versions =
            super::Versions::new(config.reads.versions).map_err(std::io::Error::other)?;
        let pressure = Arc::new(Notify::new());
        let pool = |limit| {
            let signal = pressure.clone();
            Pool::new(limit, move || signal.notify_one())
        };
        Ok(Arc::new(Self {
            versions: Arc::new(std::sync::Mutex::new(versions)),
            missing: Default::default(),
            views: pool(config.view_budget),
            replicas: pool(config.replica_budget),
            pressure,
            moved: Default::default(),
        }))
    }
}

const MIN: u64 = 128_000_000;
const BASE: u64 = 512_000_000;
const MIB: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Allowance {
    pub bytes: u64,
    pub source: &'static str,
    pub below_min: bool,
}

fn automatic(limit: Option<u64>, machine: Option<u64>) -> Allowance {
    let machine = machine.filter(|&n| n > 0);
    // A limit that the machine cannot fill limits nothing.
    let limit = limit.filter(|&n| machine.is_none_or(|all| n < all));
    let (bytes, source) = if let Some(n) = limit {
        (n.min(4_000_000_000), "cgroup")
    } else if let Some(n) = machine {
        // A machine smaller than 512 MB has no more than it has (D159).
        ((n / 8).clamp(BASE, 1_000_000_000).min(n), "machine")
    } else {
        (BASE, "fallback")
    };
    Allowance {
        bytes: bytes.max(MIN),
        source,
        below_min: bytes < MIN,
    }
}

fn explicit(input: &OsStr, source: &'static str) -> Result<Allowance, &'static str> {
    let invalid = "give memory as a whole number of bytes, MB, GB, MiB or GiB";
    let text = input.to_str().ok_or(invalid)?;
    let split = text.bytes().take_while(u8::is_ascii_digit).count();
    let multiplier = match &text[split..] {
        "" | "B" => 1,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "MiB" => MIB,
        "GiB" => 1024 * MIB,
        _ => return Err(invalid),
    };
    let bytes = text[..split]
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(multiplier))
        .ok_or(invalid)?;
    if bytes < MIN {
        return Err("memory must be at least 128 MB (128000000 bytes)");
    }
    Ok(Allowance {
        bytes,
        source,
        below_min: false,
    })
}

#[cfg(target_os = "macos")]
fn machine_bytes() -> Option<u64> {
    let mut bytes = 0u64;
    let mut len = size_of::<u64>();
    // SAFETY: the output points at len writable bytes. No new value is supplied.
    #[allow(unsafe_code)]
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && len == size_of::<u64>()).then_some(bytes)
}

fn detect() -> Allowance {
    #[cfg(target_os = "linux")]
    let (limit, machine) = linux::detect();
    #[cfg(target_os = "macos")]
    let (limit, machine) = (None, machine_bytes());
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let (limit, machine) = (None, None);
    automatic(limit, machine)
}

impl Config {
    pub(super) fn instances(&self) -> usize {
        instances(self.memory.map_or(BASE, |m| m.bytes))
    }
}

impl Config {
    /// Peers at rest. A silent one keeps about 32 KiB, one that has begun to
    /// speak a message more.
    pub(super) fn parked(&self) -> usize {
        let bytes = self.memory.map_or(BASE, |m| m.bytes);
        (128 * bytes.clamp(MIN, 8 * BASE) / BASE) as usize
    }
}

fn instances(bytes: u64) -> usize {
    ((bytes.clamp(MIN, 8 * BASE) + MIN) / (2 * MIN)) as usize
}

/// Only the process that actually starts a host consults the environment.
pub(crate) fn configure(config: &mut Config, flag: Option<&OsStr>) -> Result<(), &'static str> {
    let allowance = if let Some(value) = flag {
        explicit(value, "--memory")?
    } else if config.spawned
        && let Some(value) = std::env::var_os("DEVE_MEMORY")
    {
        explicit(&value, "DEVE_MEMORY")?
    } else {
        detect()
    };
    let s = sizes(allowance.bytes);
    config.memory = Some(allowance);
    config.view_budget = s.view;
    config.replica_budget = s.replica;
    config.cache_bytes = s.redb;
    config.limits = s.limits;
    config.missing = s.missing;
    config.reads.versions = s.versions;
    Ok(())
}

struct Sizes {
    view: u64,
    replica: u64,
    redb: usize,
    limits: HostLimits,
    missing: MissingLimits,
    versions: VersionLimits,
}

fn sizes(bytes: u64) -> Sizes {
    // Clamp before multiplying. Even 178 * (8 * BASE) fits in u64.
    let a = bytes.clamp(MIN, 8 * BASE);
    let scale = |units: u64| units * a / BASE;
    let mib = |units| scale(units) * MIB;
    let mut limits = HostLimits::default();
    // Two clients can work together (the linear minimum already gives three).
    limits.connections = scale(limits.connections.into()).max(2) as u32;
    limits.connection_bytes =
        limits.host_bytes() + u64::from(limits.connections) * limits.reservation_bytes();
    // One full anchor page pins its base and one version per row.
    // A single uploaded frontier can fill an entire request.
    let entries = (scale(VersionLimits::default().entries as u64) as usize)
        .max(1 + PageUnits::default().anchors);
    let request = u64::from(limits.wire.request_bytes);
    let versions = VersionLimits::with_ids(
        entries,
        mib(VersionLimits::DEFAULT_IDS as u64 / MIB).max(request) as usize,
    );
    // One waiting judgment with a request's worth of IDs plus its slot,
    // rounded up to a whole MiB. Even at MIN there are four entries.
    let defaults = MissingLimits::default();
    let missing = MissingLimits {
        entries: scale(defaults.entries as u64) as usize,
        bytes: mib(defaults.bytes as u64 / MIB).max(request + MIB) as usize,
    };
    Sizes {
        // Evictable between jobs. The quarter-scale minimum already leaves
        // at least a request in each pool (18, 24 and 16 MiB).
        view: mib(super::VIEW_BYTES / MIB),
        replica: mib(super::REPLICA_BYTES / MIB),
        redb: mib(super::Options::default().cache_bytes as u64 / MIB) as usize / instances(a),
        limits,
        missing,
        versions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(bytes: u64) -> [u64; 8] {
        let s = sizes(bytes);
        let l = &s.limits;
        assert_eq!(
            l.connection_bytes,
            l.host_bytes() + u64::from(l.connections) * l.reservation_bytes()
        );
        assert_eq!(l.wire, HostLimits::default().wire);
        [
            s.view / MIB,
            s.replica / MIB,
            ((s.redb * instances(bytes)) as u64).div_ceil(MIB),
            l.connections.into(),
            s.versions.entries as u64,
            s.versions.bytes as u64,
            s.missing.entries as u64,
            s.missing.bytes as u64 / MIB,
        ]
    }

    #[test]
    fn baseline_and_linear_growth() {
        let s = sizes(BASE);
        let default = Config::new("".into(), deve_model::RepoId([0; 32]), "".into());
        assert_eq!(s.view, default.view_budget);
        assert_eq!(s.replica, default.replica_budget);
        assert_eq!(s.redb, default.cache_bytes);
        assert_eq!(s.redb, 32 << 20);
        assert_eq!(default.instances(), 2);
        assert_eq!(s.limits.connections, default.limits.connections);
        assert_eq!(s.limits.connection_bytes, default.limits.connection_bytes);
        assert_eq!(s.versions.entries, default.reads.versions.entries);
        assert_eq!(s.versions.bytes, default.reads.versions.bytes);
        assert_eq!(s.missing.entries, default.missing.entries);
        assert_eq!(s.missing.bytes, default.missing.bytes);
        let versions = VersionLimits::with_ids(347, 62 << 20);
        assert_eq!(
            values(1_000_000_000),
            [140, 187, 125, 23, 347, versions.bytes as u64, 31, 46]
        );
    }

    #[test]
    fn store_limit_and_redb_division() {
        for k in 1..=16 {
            let lower = (2 * k - 1) * MIN;
            for n in [lower, lower + MIN, lower + 2 * MIN - 1] {
                assert_eq!(instances(n), k as usize);
                let total = 64 * n.clamp(MIN, 8 * BASE) / BASE * MIB;
                let used = sizes(n).redb as u64 * k;
                assert!(used <= total && total - used < k);
            }
        }
        assert_eq!(instances(u64::MAX), 16);
        assert_eq!(instances(1_000_000_000), 4);
    }

    #[test]
    fn peers_at_rest_grow_with_the_allowance() {
        let mut config = Config::device("".into());
        assert_eq!(config.parked(), 128);
        for (bytes, parked) in [(0, 32), (MIN, 32), (2 * BASE, 256), (u64::MAX, 1024)] {
            config.memory = Some(Allowance {
                bytes,
                source: "test",
                below_min: false,
            });
            assert_eq!(config.parked(), parked);
        }
    }

    #[test]
    fn full_operation_floors() {
        let versions = VersionLimits::with_ids(65, 16 << 20);
        assert_eq!(values(0), [18, 24, 16, 3, 65, versions.bytes as u64, 4, 17]);
        assert_eq!(values(MIN), values(0));
    }

    #[test]
    fn ceiling_and_monotonicity() {
        let versions = VersionLimits::with_ids(1424, 256 << 20);
        assert_eq!(
            values(u64::MAX),
            [576, 768, 512, 96, 1424, versions.bytes as u64, 128, 192]
        );
        // Exhaust both sides of every possible step of each floor division.
        // Outside the clamp the function is constant, including at u64::MAX.
        let mut points = vec![0, MIN, 8 * BASE, u64::MAX];
        for units in [72, 96, 64, 12, 178, 32, 16, 24] {
            for i in 1..=8 * units {
                let step = (i * BASE).div_ceil(units);
                points.extend([step - 1, step]);
            }
        }
        points.sort_unstable();
        let mut last = values(0);
        for n in points {
            let now = values(n);
            assert!(last.into_iter().zip(now).all(|(a, b)| a <= b), "{n}");
            last = now;
        }
    }

    #[test]
    fn explicit_minimum_and_units() {
        let parse = |s: &str| explicit(OsStr::new(s), "--memory").map(|a| a.bytes);
        for bad in [
            "",
            "12GBGB",
            "128mb",
            "0",
            "127999999",
            "-1",
            "18446744073709551615GB",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for (s, n) in [
            ("128MB", MIN),
            ("128000000", MIN),
            ("512MiB", 512 * MIB),
            ("1GB", 1_000_000_000),
            ("8GiB", 8192 * MIB),
        ] {
            assert_eq!(parse(s), Ok(n));
        }
    }

    #[test]
    fn automatic_bounds_and_fallback() {
        assert_eq!(automatic(None, None).source, "fallback");
        assert_eq!(automatic(None, None).bytes, BASE);
        assert_eq!(automatic(None, Some(BASE)).bytes, BASE);
        assert_eq!(automatic(None, Some(6_000_000_000)).bytes, 750_000_000);
        assert_eq!(automatic(None, Some(u64::MAX)).bytes, 1_000_000_000);
        assert_eq!(automatic(Some(BASE), Some(u64::MAX)).bytes, BASE);
        assert_eq!(automatic(Some(u64::MAX), None).bytes, 4_000_000_000);
        assert_eq!(automatic(Some(1), None).bytes, MIN);
        let small = automatic(None, Some(300_000_000));
        assert_eq!((small.bytes, small.source), (300_000_000, "machine"));
        let tiny = automatic(None, Some(100_000_000));
        assert_eq!((tiny.bytes, tiny.below_min), (MIN, true));
        let vast = automatic(Some(8 * BASE), Some(2_000_000_000));
        assert_eq!((vast.bytes, vast.source), (BASE, "machine"));
        assert!(automatic(Some(MIN - 1), None).below_min);
        assert!(!automatic(Some(MIN), None).below_min);
    }
}
