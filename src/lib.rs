//! The engine: saves files before they are changed, and brings them back.
//!
//! Start with [`snapshot::save`] and [`restore::restore`].

pub mod clock;
pub mod copy;
pub mod error;
pub mod manifest;
pub mod restore;
pub mod snapshot;
pub mod store;
