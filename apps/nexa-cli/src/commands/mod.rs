//! One module per command.
//!
//! Each module parses nothing: `cli.rs` does that and hands the module plain values. Argument
//! handling stays testable separately from behaviour, and business logic stays out of the CLI.

pub mod backend;
pub mod build;
pub mod clean;
pub mod deps;
pub mod doctor;
pub mod history;
pub mod info;
pub mod install;
pub mod list;
pub mod platform;
pub mod profile;
pub mod publish;
pub mod remove;
pub mod repo;
pub mod resolve;
pub mod rollback;
pub mod search;
pub mod source;
pub mod sync;
pub mod system;
pub mod update;
pub mod verify;
