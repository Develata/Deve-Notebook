//! What another process that holds the file still writes to.

use crate::sys::{self, errno_name};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// The other process: opens the file, says so, and writes when told to.
pub fn holder(path: &Path, how: &str) -> io::Result<()> {
    let mut lines = io::stdin().lock().lines();
    let say = |text: &str| {
        println!("{text}");
        io::stdout().flush()
    };
    match how {
        "read" => {
            let mut file = File::open(path)?;
            say("open")?;
            lines.next();
            let mut text = String::new();
            file.read_to_string(&mut text)?;
            say(&text)?;
        }
        "truncate" | "append" | "keep" => {
            let mut options = OpenOptions::new();
            match how {
                "truncate" => options.write(true).truncate(true),
                "append" => options.append(true),
                _ => options.write(true),
            };
            let mut file = options.open(path)?;
            say("open")?;
            lines.next();
            file.write_all(b"LATE")?;
            say("wrote")?;
        }
        "map" => {
            let file = OpenOptions::new().read(true).write(true).open(path)?;
            let mut mapping = sys::Mapping::new(&file, 3)?;
            drop(file);
            say("open")?;
            lines.next();
            mapping.write(b"MAP");
            say("wrote")?;
            lines.next();
            mapping.sync()?;
            say("synced")?;
        }
        _ => panic!("unknown way to hold a file"),
    }
    lines.next();
    Ok(())
}

struct Other {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
}

impl Other {
    fn start(path: &Path, how: &str) -> io::Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["hold".as_ref(), path.as_os_str(), how.as_ref()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let out = BufReader::new(child.stdout.take().expect("piped"));
        let mut other = Self { child, out };
        assert_eq!(other.answer()?, "open");
        Ok(other)
    }

    fn answer(&mut self) -> io::Result<String> {
        let mut line = String::new();
        self.out.read_line(&mut line)?;
        Ok(line.trim_end().to_owned())
    }

    fn go(&mut self) -> io::Result<String> {
        self.child.stdin.as_mut().expect("piped").write_all(b"\n")?;
        self.answer()
    }

    fn end(mut self) -> io::Result<()> {
        drop(self.child.stdin.take());
        self.child.wait().map(drop)
    }
}

fn open_elsewhere(path: &Path) -> String {
    match sys::others_have_it_open(path) {
        Ok(true) => "yes".to_owned(),
        Ok(false) => "no".to_owned(),
        Err(error) => errno_name(&error),
    }
}

pub fn run(dir: &Path) -> io::Result<()> {
    println!(
        "| The other process holds P | \"Open elsewhere?\" asked of S | P after its write | S after its write | S's mtime moved | After it ended |\n|---|---|---|---|---|---|"
    );
    for how in ["read", "truncate", "append", "keep", "map"] {
        let at = dir.join(how);
        fs::create_dir_all(&at)?;
        let (p, s) = (at.join("p.md"), at.join("s.tmp"));
        fs::write(&p, "old")?;
        fs::write(&s, "new")?;
        let mut other = Other::start(&p, how)?;
        // Where there is no exchange, the two steps do the same to the holder.
        let how_swapped = if sys::exchange(&s, &p).is_ok() {
            "exchange"
        } else {
            let out = at.join("out.tmp");
            fs::rename(&p, &out)?;
            fs::rename(&s, &p)?;
            fs::rename(&out, &s)?;
            "two renames"
        };
        let held = open_elsewhere(&s);
        let before = fs::metadata(&s)?;
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let said = other.go()?;
        let after = fs::metadata(&s)?;
        let moved = (before.mtime(), before.mtime_nsec()) != (after.mtime(), after.mtime_nsec());
        let (now_p, now_s) = (fs::read_to_string(&p)?, fs::read_to_string(&s)?);
        let mut moved = moved.to_string();
        if how == "map" {
            other.go()?;
            let synced = fs::metadata(&s)?;
            moved = format!(
                "{moved}; after msync {}",
                (before.mtime(), before.mtime_nsec()) != (synced.mtime(), synced.mtime_nsec())
            );
        }
        let how = if how == "read" {
            format!("read (it read `{said}`)")
        } else {
            how.to_owned()
        };
        other.end()?;
        println!(
            "| {how}, {how_swapped} | {held} | `{now_p}` | `{now_s}` | {moved} | {} |",
            open_elsewhere(&s)
        );
    }

    let at = dir.join("unlinked");
    fs::create_dir_all(&at)?;
    let p = at.join("p.md");
    fs::write(&p, "old")?;
    let mut other = Other::start(&p, "keep")?;
    fs::remove_file(&p)?;
    println!(
        "\nA write to a file whose last name is gone: the writer is told `{}`.",
        other.go()?
    );
    other.end()?;

    let missing = open_elsewhere(&p);
    println!("The question asked of a missing file: {missing}.");
    Ok(())
}
