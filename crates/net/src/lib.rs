//! Alan's network: everything around `alan-core` that talks to the system, to other devices and to the front
//! desks. `docs/design.md` is the contract.

pub mod adapter;
pub mod book;
pub mod commands;
pub mod control;
pub mod daemon;
mod desks;
pub mod firewall;
pub mod gateway;
pub mod https;
pub mod limits;
pub mod names;
pub mod node;
pub mod pipe;
pub mod relay;
pub mod serve;
pub mod state;
pub mod store;
pub mod sync;
mod tcp;
pub mod util;
pub mod vault;
