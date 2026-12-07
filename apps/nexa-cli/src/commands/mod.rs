//! One module per command. Each module parses nothing: `cli.rs` does that, and hands the
//! module plain values. That keeps argument handling testable separately from behaviour and
//! keeps business logic out of the CLI.

pub mod clean;
pub mod deps;
pub mod doctor;
pub mod history;
pub mod info;
pub mod install;
pub mod list;
pub mod profile;
pub mod remove;
pub mod repo;
pub mod rollback;
pub mod search;
pub mod verify;
