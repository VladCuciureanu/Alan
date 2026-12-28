//! The system's own firewall, as a second layer behind the packet filter.

use std::collections::BTreeSet;

use alan_core::filter::Port;
use anyhow::Result;

pub trait Firewall: Send + Sync {
    /// Called when the adapter is up and when the hosted ports change. Replaces everything that was set before, also
    /// what a crash left behind.
    fn set(&self, hosted: &BTreeSet<Port>) -> Result<()>;
    fn clear(&self);
}

/// Leaves the system alone.
pub struct NoFirewall;

impl Firewall for NoFirewall {
    fn set(&self, _: &BTreeSet<Port>) -> Result<()> {
        Ok(())
    }

    fn clear(&self) {}
}
