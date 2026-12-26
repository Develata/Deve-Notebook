//! Stream one vector at a time, including the largest family. The generator
//! imports the signed models as-is. A truncated stream must fail the test.
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

pub(crate) fn vectors(name: &str, mut check: impl FnMut(&str)) -> usize {
    let mut child = Command::new("python3")
        .args(["-I", "-B", "tests/oracle/folder.py", name])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut count = 0;
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            check(&line.unwrap());
            count += 1;
        }
        count
    }));
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().unwrap();
    let count = result.unwrap_or_else(|e| std::panic::resume_unwind(e));
    assert!(status.success(), "{name}: {status}");
    count
}
