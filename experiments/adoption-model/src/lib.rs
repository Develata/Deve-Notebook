//! An executable model of partial adoption (`docs/work/adoption.md`).
//!
//! `DESIGN.md` states the definitions, the properties and the search
//! bounds. The model compares candidate designs. It chooses none.

pub mod candidates;
pub mod cases;
pub mod closing;
pub mod commands;
mod copies;
pub mod findings;
pub mod interference;
pub mod judge;
pub mod op;
pub mod properties;
pub mod refusals;
pub mod results;
pub mod review;
pub mod rights;
#[cfg(test)]
mod rules2;
pub mod scenarios;
pub mod search;
pub mod story;
pub mod trace;
