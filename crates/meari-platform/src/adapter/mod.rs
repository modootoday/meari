//! Per-OS adapters. OS-specific code lives only here; selection lives only in the crate root.
pub mod clipboard;
pub mod file_dialog;
pub mod file_drop;
pub mod macos;
pub mod menu;
pub mod portable;
pub mod unix;
pub mod windows;
