//! Consult each visible ancestor, including the hierarchy's mount point.
//! A missing or unlimited child does not erase a finite parent.
use std::path::{Component, Path, PathBuf};

#[cfg(target_os = "linux")]
pub(super) fn detect() -> (Option<u64>, Option<u64>) {
    let read = |path: &Path| std::fs::read_to_string(path).ok();
    let limit = read(Path::new("/proc/self/cgroup")).and_then(|groups| {
        let mounts = read(Path::new("/proc/self/mountinfo")).unwrap_or_default();
        cgroup(&groups, &mounts, read)
    });
    let machine = read(Path::new("/proc/meminfo")).and_then(|text| mem_total(&text));
    (limit, machine)
}

fn mem_total(text: &str) -> Option<u64> {
    let mut words = text
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .split_whitespace();
    let kb = words.next()?.parse::<u64>().ok()?;
    (words.next()? == "kB" && words.next().is_none())
        .then_some(kb)?
        .checked_mul(1024)
}

fn memory(controllers: &str) -> bool {
    controllers.split(',').any(|c| c == "memory")
}

fn absolute(s: &str) -> Option<&Path> {
    let path = Path::new(s);
    (path.is_absolute() && !path.components().any(|c| c == Component::ParentDir)).then_some(path)
}

fn mounted(line: &str, v2: bool, group: &Path) -> Option<(PathBuf, PathBuf)> {
    let (fields, fs) = line.split_once(" - ")?;
    let mut fs = fs.split_whitespace();
    match fs.next()? {
        "cgroup2" if v2 => (),
        "cgroup" if !v2 && memory(fs.nth(1)?) => (),
        _ => return None,
    }
    let mut fields = fields.split_whitespace();
    let decode = |s: &str| {
        s.replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\")
    };
    let root = decode(fields.nth(3)?);
    let mount = decode(fields.next()?);
    let dir = group.strip_prefix(absolute(&root)?).ok()?;
    Some((absolute(&mount)?.to_owned(), dir.to_owned()))
}

fn cgroup(groups: &str, mounts: &str, read: impl Fn(&Path) -> Option<String>) -> Option<u64> {
    let mut least = None;
    for line in groups.lines() {
        let mut fields = line.splitn(3, ':');
        let (Some(id), Some(controllers), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let v2 = id == "0" && controllers.is_empty();
        if !v2 && (!memory(controllers) || id.parse::<u32>().is_err()) {
            continue;
        }
        let Some(group) = absolute(path) else {
            continue;
        };
        let (base, file) = if v2 {
            ("/sys/fs/cgroup", "memory.max")
        } else {
            ("/sys/fs/cgroup/memory", "memory.limit_in_bytes")
        };
        let mut paths = mounts
            .lines()
            .filter_map(|l| mounted(l, v2, group))
            .peekable();
        let fallback = paths.peek().is_none().then(|| {
            (
                PathBuf::from(base),
                group.strip_prefix("/").unwrap().to_owned(),
            )
        });
        for (mount, relative) in paths.chain(fallback) {
            for parent in relative.ancestors() {
                let Some(raw) = read(&mount.join(parent).join(file)) else {
                    continue;
                };
                // v2 "max" and malformed numbers have no usable bound.
                let Ok(n) = raw.trim().parse::<u64>() else {
                    continue;
                };
                // v1 reports a page-aligned LONG_MAX when unlimited.
                if !v2 && n >= (1 << 60) {
                    continue;
                }
                least = Some(n.min(least.unwrap_or(n)));
            }
        }
    }
    least
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tightest_visible_parent() {
        let read = |path: &Path| {
            Some(
                match path.to_str()? {
                    "/sys/fs/cgroup/a/b/c/memory.max" => "2048000000\n",
                    "/sys/fs/cgroup/a/b/memory.max" => "max",
                    "/sys/fs/cgroup/a/memory.max" => "512000000",
                    "/sys/fs/cgroup/memory.max" => "800000000",
                    _ => return None,
                }
                .to_owned(),
            )
        };
        assert_eq!(cgroup("0::/a/b/c", "", read), Some(512_000_000));
        assert_eq!(cgroup("0::/missing", "", read), Some(800_000_000));
    }

    #[test]
    fn v1_mount_root_and_unlimited() {
        let groups = "2:cpu:/a\n4:cpu,memory:/a/sub\n0::/";
        let mounts = "31 23 0:28 /a /cg rw - cgroup none rw,cpu,memory";
        let read = |p: &Path| {
            Some(
                match p.to_str()? {
                    "/cg/sub/memory.limit_in_bytes" => "9223372036854771712",
                    "/cg/memory.limit_in_bytes" => "120000000",
                    _ => "max",
                }
                .to_owned(),
            )
        };
        assert_eq!(cgroup(groups, mounts, read), Some(120_000_000));
        assert_eq!(
            cgroup("4:memory:/", "", |_| Some("9223372036854771712".into())),
            None
        );
    }

    #[test]
    fn missing_unreadable_and_malformed() {
        assert_eq!(cgroup("0::/a", "", |_| None), None);
        assert_eq!(
            cgroup("garbage\n0::/../bad\n1:cpu:/", "", |_| panic!()),
            None
        );
        for value in ["max", "-1", "abc", "18446744073709551616"] {
            assert_eq!(cgroup("0::/", "", |_| Some(value.into())), None);
        }
        assert_eq!(
            mem_total("MemTotal: 8124192 kB\nMemFree: 1 kB"),
            Some(8124192 * 1024)
        );
        assert_eq!(mem_total("MemTotal: 123 bytes"), None);
        assert_eq!(mem_total("MemTotal: 18446744073709551615 kB"), None);
    }
}
