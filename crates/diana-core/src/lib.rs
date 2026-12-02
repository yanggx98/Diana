//! UI-free core of Diana. Must not depend on gpui.

pub mod attachment;
pub mod block_edit;
mod buffer;
pub mod callout;
pub mod db;
pub mod display;
mod document;
pub mod emoji;
pub mod emoji_pack;
mod format;
pub mod frontmatter;
pub mod git;
pub mod highlight;
mod history;
pub mod link;
mod list_edit;
pub mod markdown;
pub mod motion;
mod outline;
pub mod search;
pub mod slash;
pub mod table_edit;
pub mod tags;
mod tree;
pub mod update;
mod vault;
pub mod watch;

pub use buffer::{Buffer, Edit, Selection};
pub use db::{DbError, VaultDb};
pub use document::{Document, DocumentError, Eol, content_hash};
pub use emoji_pack::EmojiPack;
pub use format::{Format, FormatEdit, apply_format, toggle_task};
pub use history::{EditKind, History};
pub use outline::{Heading, headings};
pub use tree::{TreeRow, TreeRowKind, count_matches, filter_rows, top_level_folders, visible_rows};
pub use vault::{Folder, Note, Vault, VaultError};
