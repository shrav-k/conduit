//! Portable core for Conduit's root app. Only display types cross the page boundary.
#![forbid(unsafe_code)]

mod binding;
mod catalog;
mod client;
mod commands;
mod facts;
mod forms;
mod identity;
mod installed;
mod results;
mod views;

pub use binding::{Bridge, Caller, Reader};
pub use catalog::Read;
pub use client::{CLIENTS, Command, Session};
pub use commands::COMMANDS;
pub use forms::{Control, Entry, Field, Form, Input, Limits};
pub use identity::{Authority, Grant, Handle, Identity, Target, Window, WindowKind};
pub use results::{Diagnostic, Local, Outcome, Report};
pub use views::*;

#[cfg(test)]
#[path = "../tests/fixtures/cases.rs"]
mod cases;
