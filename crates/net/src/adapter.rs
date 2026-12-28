//! The TUN adapter, joined to the node by two channels of IPv4 packets. Tests put their own ends in its place.

use std::{fs, io, net::Ipv4Addr, path::Path, sync::Arc, thread, time::Duration};

use alan_core::Id;
use anyhow::{Context, Result, ensure};
use tokio::sync::mpsc;
use tracing::{error, warn};
use tun_rs::{AsyncDevice, DeviceBuilder};

pub const NAME: &str = "alan";
/// Fits the smallest datagram that a connection carries (about 1160 bytes) before it has measured its path.
pub const MTU: u16 = 1150;
pub const QUEUE: usize = 1024;
const PREFIX: u8 = 16;

pub struct Adapter {
    pub to_system: mpsc::Sender<Vec<u8>>,
    pub from_system: mpsc::Receiver<Vec<u8>>,
}

/// Whether another network of this computer uses our addresses, and its name.
pub fn range_in_use() -> Option<String> {
    let interfaces = netdev::get_interfaces().into_iter();
    let ours = |ip: Ipv4Addr| ip.octets()[..2] == [10, 213];
    interfaces
        .filter(|i| i.name != NAME && i.friendly_name.as_deref() != Some(NAME))
        .find(|i| i.ipv4.iter().any(|net| ours(net.addr())))
        .map(|i| i.friendly_name.unwrap_or(i.name))
}

/// Creates the adapter. It disappears when both ends are dropped, or with the process.
pub fn open(id: &Id, ip: Ipv4Addr) -> Result<Adapter> {
    let builder = DeviceBuilder::new().name(NAME).ipv4(ip, PREFIX, None);
    let device = platform(builder, id)?
        .build_async()
        .context("cannot create the network adapter (it needs admin rights or NET_ADMIN)")?;
    Ok(connect(device))
}

/// Opens an adapter that somebody else has created for this user, and configures nothing, so it needs no rights.
/// Writes our address into `address_file`, and waits until the adapter has it.
pub fn open_existing(address_file: &Path, ip: Ipv4Addr) -> Result<Adapter> {
    fs::write(address_file, ip.to_string()).context("cannot ask for the address")?;
    let has_address = || {
        let interfaces = netdev::get_interfaces().into_iter();
        let mut ours = interfaces.filter(|i| i.name == NAME).flat_map(|i| i.ipv4);
        ours.any(|net| net.addr() == ip)
    };
    let mut waits = 0..100;
    while !has_address() {
        ensure!(
            waits.next().is_some(),
            "the prepared network adapter did not get the address {ip}"
        );
        thread::sleep(Duration::from_millis(100));
    }
    let builder = DeviceBuilder::new().name(NAME).inherit_enable_state();
    let device = builder
        .build_async()
        .context("cannot open the prepared network adapter")?;
    Ok(connect(device))
}

fn connect(device: AsyncDevice) -> Adapter {
    let device = Arc::new(device);
    let (to_system, mut outgoing) = mpsc::channel::<Vec<u8>>(QUEUE);
    let (incoming, from_system) = mpsc::channel(QUEUE);
    let reader = device.clone();
    let reading = tokio::spawn(async move {
        let mut buffer = vec![0; usize::from(u16::MAX)];
        loop {
            match reader.recv(&mut buffer).await {
                Ok(n) => {
                    if incoming.send(buffer[..n].to_vec()).await.is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return error!("the network adapter failed: {e}"),
            }
        }
    });
    tokio::spawn(async move {
        while let Some(packet) = outgoing.recv().await {
            if let Err(e) = device.send(&packet).await {
                warn!("the network adapter refused a packet: {e}");
            }
        }
        reading.abort();
    });
    Adapter {
        to_system,
        from_system,
    }
}

#[cfg(windows)]
fn platform(builder: DeviceBuilder, id: &Id) -> Result<DeviceBuilder> {
    // An absolute path, so that no wintun.dll from elsewhere is loaded.
    let dll = std::env::current_exe()?.with_file_name("wintun.dll");
    anyhow::ensure!(dll.is_file(), "{} is missing", dll.display());

    // A fixed identity: with a random one, Windows would remember a new network for every start.
    let guid = id
        .as_bytes()
        .iter()
        .fold(0x6c62272e07bb014262b821756295c58d_u128, |hash, byte| {
            (hash ^ u128::from(*byte)).wrapping_mul(0x0000000001000000000000000000013B)
        });
    Ok(builder
        .mtu_v4(MTU)
        // Broadcasts to 255.255.255.255 leave through the adapter with the lowest metric only.
        .metric(1)
        .description("Alan")
        .device_guid(guid)
        .wintun_file(dll.to_string_lossy().into_owned()))
}

#[cfg(not(windows))]
fn platform(builder: DeviceBuilder, _id: &Id) -> Result<DeviceBuilder> {
    Ok(builder.mtu(MTU))
}
