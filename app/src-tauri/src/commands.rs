//! Host API commands, one module per feature. The handler list stays in lib.rs.

pub(crate) mod blocks;
pub(crate) mod catalog;
pub(crate) mod collab;
pub(crate) mod definitions;
pub(crate) mod drafts;
pub(crate) mod editor;
pub(crate) mod files;
pub(crate) mod library;
pub(crate) mod lookup;
pub(crate) mod migrations;
pub(crate) mod overlay;
pub(crate) mod pages;
pub(crate) mod properties;
pub(crate) mod schemas;
pub(crate) mod shell;
pub(crate) mod vault;
pub(crate) mod views;
