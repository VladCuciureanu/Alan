//! What Alan decides, without I/O and without a clock: the caller passes bytes and the time.
//!
//! Wall-clock times are Unix seconds. `docs/design.md` is the contract.

pub mod addresses;
mod builders;
pub mod code;
pub mod desk;
pub mod dns;
pub mod documents;
pub mod envelope;
pub mod error;
pub mod filter;
pub mod keys;
mod readdress;
pub mod request;
pub mod rooms;
pub mod sealed;
pub mod text;
pub mod words;

pub use builders::{NewRoom, RulesChange};
pub use error::{Refused, Result};
pub use keys::{Id, Secret, Signer};
pub use sealed::{Random, RoomSecret};
