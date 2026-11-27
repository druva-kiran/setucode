//! Core domain logic for SetuCode.
#![forbid(unsafe_code)]

pub mod agent_loop;
pub mod bus;
pub mod config;
pub mod context;
pub mod diagnostics;
pub mod edit;
pub mod hooks;
pub mod mcp;
pub mod memory;
pub mod policy;
pub mod providers;
pub mod shadowgit;
pub mod skills;
pub mod store;
pub mod subagents;
pub mod testkit;
pub mod tools;
