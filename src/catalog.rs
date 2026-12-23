//! The Addressables catalog: what it contains, which part is wanted and which files that needs.
mod parser;
mod plan;
mod selection;

pub use parser::{Catalog, Location};
pub use plan::{Asset, Plan};
pub use selection::Selection;
