//! The owner relation of names_model.py, restricted to one change
//! at a time between converged states. This model does not infer
//! owners from observed inodes, fingerprints, or the paired records.
use super::*;

struct Named {
    node: NodeId,
    dir: usize,
    name: String,
    text: String,
}
impl Named {
    fn path(&self) -> PathBuf {
        Path::new(&format!("set{}", self.dir)).join(&self.name)
    }
}

const SEED: u64 = 0x54a2_fed1_1a4e_c023;
struct Choices(u64);
impl Choices {
    fn pick(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as usize % n
    }
}

fn walk_names(steps: usize) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    eprintln!("folder_names_random seed={SEED:#x}, steps={steps}");
    let mut rng = Choices(SEED);
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    for i in 0..6 {
        put(
            &fs,
            &format!("set{}/init{i}.md", i % 2),
            &format!("text of {i}"),
        );
    }
    names(&mut active, &mut e, NOW);
    let dirs = [id(&e, "set0"), id(&e, "set1")];
    let mut model: Vec<_> = (0..6)
        .map(|i| {
            let name = format!("init{i}.md");
            let node = id(&e, &name);
            take(&mut active, &mut e, node);
            Named {
                node,
                dir: i % 2,
                name,
                text: format!("text of {i}"),
            }
        })
        .collect();
    let mut coverage = [false; 6];
    for step in 0..steps {
        let now = NOW + step as u64 * 61_000;
        let i = rng.pick(model.len());
        let j = (i + 1 + rng.pick(model.len() - 1)) % model.len();
        let dir = rng.pick(2);
        let name = format!("new{step}.md");
        let target = root.join(format!("set{dir}")).join(&name);
        let at = root.join(model[i].path());
        let action = if step < 6 { step } else { rng.pick(6) };
        coverage[action] = true;
        let mut changed = None;
        let mut created = None;
        let mut break_at = None;
        match action {
            0 => {
                fs::rename(at, target).unwrap();
                model[i].dir = dir;
                model[i].name = name;
            }
            1 if active.row.identity || model[i].text != model[j].text => {
                let other = root.join(model[j].path());
                let temp = root.join(".switch");
                fs::rename(&at, &temp).unwrap();
                fs::rename(&other, &at).unwrap();
                fs::rename(temp, other).unwrap();
                let (left, right) = model.split_at_mut(i.max(j));
                let (a, b) = (&mut left[i.min(j)], &mut right[0]);
                std::mem::swap(&mut a.dir, &mut b.dir);
                std::mem::swap(&mut a.name, &mut b.name);
            }
            2 if model.len() < 24 => {
                fs::copy(&at, target).unwrap();
                created = Some((dir, name, model[i].text.clone()));
            }
            3 | 4 => {
                shift(
                    &mut e,
                    &w,
                    model[i].node,
                    dirs[dir],
                    &name,
                    10_000 + step as u64,
                );
                model[i].dir = dir;
                model[i].name = name;
                if action == 4 {
                    break_at = Some(rng.pick(2));
                }
            }
            _ => {
                model[i].text.push_str(&format!(" / save {step}"));
                fs::write(at, &model[i].text).unwrap();
                changed = Some(model[i].node);
            }
        }
        let mut report = names(&mut active, &mut e, now);
        if let Some((dir, name, text)) = created {
            let node = id(&e, &name);
            assert!(!model.iter().any(|n| n.node == node));
            changed = Some(node);
            model.push(Named {
                node,
                dir,
                name,
                text,
            });
        }
        if let Some(stop) = break_at {
            fs.calls.borrow_mut().clear();
            fs.after_move.set(Some(stop));
            let attempt = catch_unwind(AssertUnwindSafe(|| {
                active.project_names(&mut e, &mut report, Some(now))
            }));
            let Err(reason) = attempt else {
                panic!("missed stop, step {step}")
            };
            if !reason
                .downcast_ref::<String>()
                .is_some_and(|s| s.starts_with("stopped after "))
            {
                std::panic::resume_unwind(reason);
            }
            assert_eq!(fs.stop.take(), Some(fs.calls.borrow().len()));
            drop(active);
            active = Bound::start(&fs, &mut e, |_| {}).unwrap();
            report = names(&mut active, &mut e, now);
        }
        if rng.pick(4) == 0 {
            drop(active);
            active = Bound::start(&fs, &mut e, |_| {}).unwrap();
            report = names(&mut active, &mut e, now);
        }
        if let Some(node) = changed {
            take(&mut active, &mut e, node);
        }
        active
            .project_names(&mut e, &mut report, Some(now))
            .unwrap();
        assert!(
            report.problems.is_empty(),
            "step {step} {:?}",
            report.problems
        );
        let state = tree(&e);
        let actual = catalog(&active, &e);
        let paths = actual.paths();
        assert!(actual.opens.is_empty());
        assert_eq!(state.live.len(), model.len() + 2);
        for item in &model {
            let location = &state.nodes[&item.node].at;
            assert_eq!(location.parent, dirs[item.dir], "step {step}");
            assert_eq!(location.name, item.name, "step {step}");
            assert_eq!(paths[&item.node], item.path(), "step {step}");
            assert_eq!(
                fs::read(root.join(item.path())).unwrap(),
                item.text.as_bytes(),
                "step {step}"
            );
            assert_eq!(read(&e, item.node), item.text, "step {step}");
        }
    }
    assert_eq!(coverage, [true; 6]);
    e.store.test_audit_primary().unwrap();
}

#[test]
fn the_owner_relation_survives_mixed_changes() {
    walk_names(12);
}

#[test]
#[ignore = "seeded random name changes and restarts over real files"]
fn folder_names_random() {
    walk_names(1024);
}
