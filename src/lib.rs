//! julienne: Julia sets, cut fine.
//!
//! `render` iterates, `score` measures, `search` hunts, `colour` paints, `export` writes files,
//! `tui` is the explorer, `update` fetches the next release. A [`recipe::Recipe`] ties the first
//! six together.

pub mod bench;
pub mod colour;
pub mod export;
pub mod recipe;
pub mod render;
pub mod score;
pub mod search;
pub mod tui;
pub mod update;
