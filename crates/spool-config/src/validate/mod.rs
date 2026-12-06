//! The single canonical-document validator.
//!
//! Every front-end produces the same `ConfigValue` tree; only this module
//! assigns meaning to it. It produces `LayoutConfig` plus the window-rule
//! configuration, or one positioned error that makes the caller fall back to
//! the bundled defaults as a whole.

mod document;
mod keys;
mod layout;
mod primitives;
mod rules;
mod standin_controls;
mod toast;

pub(crate) use document::validate_document;
