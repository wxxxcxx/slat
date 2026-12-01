mod loader;
#[cfg(test)]
mod tests;

pub use loader::{
    ConfigDocument, ConfigFormat, load_document, load_from_source, parse_bindings, parse_source,
};
pub(crate) use loader::{bundled_document, load_value};
