//! YAML front-end: bytes to the canonical `ConfigValue` tree.
//!
//! Built directly on the `saphyr-parser` event stream so every node keeps its
//! source position. The parser is YAML 1.2; resolution follows the Core schema
//! only (`true`/`false`, `null`, decimal/hex/octal integers and finite floats).
//! `yes`/`no`/`on`/`off` therefore stay strings, and the document says so.
//!
//! Anchors and aliases are expanded. Duplicate keys, merge keys (`<<`),
//! non-string mapping keys and unknown tags are config errors, not silent
//! rewrites, because the canonical document has no way to express them.

mod builder;
mod scalars;
#[cfg(test)]
mod tests;

pub(crate) use builder::parse_yaml;
