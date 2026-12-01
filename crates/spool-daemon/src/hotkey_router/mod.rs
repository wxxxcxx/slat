//! Typed config commands become the same RPC requests used by CLI and App callers.

mod route;
#[cfg(test)]
mod tests;

pub(crate) use route::request_for_binding;
