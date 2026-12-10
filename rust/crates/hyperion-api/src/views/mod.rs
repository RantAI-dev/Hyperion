//! The JSON a client sees, one module per area. Database rows carry internal columns (hashes,
//! ciphertext, org ids); these views are the wire shapes in `packages/sdk/src/types`.

pub mod identity;
pub mod library;
pub mod monitor;
pub mod run;
pub mod suite;
pub mod target;
