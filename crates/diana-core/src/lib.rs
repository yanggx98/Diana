//! UI-free core of Diana. Must not depend on gpui.

mod outline;
mod tree;
mod vault;

pub use outline::{Heading, headings};
pub use tree::{TreeRow, TreeRowKind, count_matches, filter_rows, top_level_folders, visible_rows};
pub use vault::{Folder, Note, Vault, VaultError};
