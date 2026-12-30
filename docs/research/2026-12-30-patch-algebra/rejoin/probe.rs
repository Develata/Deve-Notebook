#![forbid(unsafe_code)]
#[allow(
    dead_code,
    reason = "Only reuse the original study's public pin and trial APIs"
)]
#[path = "../../../../experiments/adoption-model/tests/grouped/mod.rs"]
mod grouped;
#[allow(
    dead_code,
    reason = "Existing text and tree comparators for representable controls"
)]
#[path = "../../../../experiments/adoption-model/tests/kernels/mod.rs"]
mod kernels;

mod cases;
mod offline;
mod summary;

fn main() {
    cases::run();
    offline::run(true);
    offline::run(false);
}
