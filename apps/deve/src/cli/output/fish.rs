//! Fish needs the entire command path. The stock generator stops at
//! two levels, so a flag of 'folder marks' leaks into 'marks show'.
use clap::{Command, builder::StyledStr};
use std::io::{self, Write};

pub(super) fn generate(tree: &Command, out: &mut dyn Write) -> io::Result<()> {
    // The current word is excluded. At a branch, skip that command's
    // options and their values before looking for its next child. At
    // a leaf, further words are arguments, even if named like a command.
    // The empty argument lets argparse consume a value still being typed.
    out.write_all(
        b"function __deve_at
    set -l expected $argv[1]
    set -l path deve
    set -l words (commandline -opc)[2..]
    while set -q words[1]
        set -l options
        switch $path
",
    )?;
    let mut rules = Vec::new();
    scope(tree, "deve", out, &mut rules)?;
    out.write_all(
        b"        case '*'
            break
        end
        if string match -q -- '-*' \"$words[1]\"
            argparse -s $options -- $words '' 2>/dev/null; or return 1
            set words $argv
            test -n \"$words[1]\"; or break
        end
        set path $path/$words[1]
        set -e words[1]
    end
    test \"$path\" = \"$expected\"
end
",
    )?;
    out.write_all(&rules)
}

fn scope(cmd: &Command, path: &str, cases: &mut dyn Write, rules: &mut Vec<u8>) -> io::Result<()> {
    let branch = cmd.has_subcommands();
    if branch {
        write!(cases, "        case {path}\n            set options")?;
    }
    let prefix = format!("complete -c deve -n '__deve_at {path}'");
    for arg in cmd
        .get_arguments()
        .filter(|a| !a.is_positional() && !a.is_hide_set())
    {
        let value = arg.get_action().takes_values();
        let takes = if value { "=" } else { "" };
        write!(rules, "{prefix}")?;
        for c in arg.get_short_and_visible_aliases().into_iter().flatten() {
            write!(rules, " -s {c}")?;
            if branch {
                write!(cases, " {c}{takes}")?;
            }
        }
        for name in arg.get_long_and_visible_aliases().into_iter().flatten() {
            write!(rules, " -l {name}")?;
            if branch {
                write!(cases, " {name}{takes}")?;
            }
        }
        if value {
            write!(rules, " -r")?;
            if matches!(
                arg.get_value_hint(),
                clap::ValueHint::AnyPath
                    | clap::ValueHint::FilePath
                    | clap::ValueHint::ExecutablePath
            ) {
                write!(rules, " -F")?;
            }
        }
        description(rules, arg.get_help())?;
    }
    if branch {
        writeln!(cases)?;
    }
    for child in cmd.get_subcommands().filter(|c| !c.is_hide_set()) {
        for name in child.get_name_and_visible_aliases() {
            write!(rules, "{prefix} -f -a {name}")?;
            description(rules, child.get_about())?;
            scope(child, &format!("{path}/{name}"), cases, rules)?;
        }
    }
    Ok(())
}

fn description(rules: &mut Vec<u8>, help: Option<&StyledStr>) -> io::Result<()> {
    if let Some(help) = help {
        let text = help
            .to_string()
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
            .replace('\n', " ");
        writeln!(rules, " -d '{text}'")
    } else {
        writeln!(rules)
    }
}
