//! What Alan decides, without I/O and without a clock: the caller passes bytes and the time.
//!
//! Wall-clock times are Unix seconds. `DESIGN.md` is the contract.

pub mod addresses;
mod builders;
pub mod code;
pub mod dns;
pub mod documents;
pub mod envelope;
pub mod error;
pub mod filter;
pub mod keys;
pub mod request;
pub mod rooms;
pub mod text;

pub use builders::{NewRoom, RulesChange};
pub use error::{Refused, Result};
pub use keys::{Id, RootKeys, Secret, Signer};
