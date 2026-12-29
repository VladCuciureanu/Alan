//! Rules of Windows Firewall in a group of their own: for our adapter, and for the relay while one runs here.

use std::{collections::BTreeSet, mem::ManuallyDrop, time::Duration};

use alan_core::filter::{NEVER_OPEN, Port};
use alan_net::{adapter, firewall::Firewall};
use anyhow::{Context, Result, anyhow};
use tracing::warn;
use windows::{
    Win32::{
        NetworkManagement::WindowsFirewall::{
            INetFwPolicy2, INetFwRule, INetFwRules, NET_FW_ACTION_ALLOW, NET_FW_ACTION_BLOCK,
            NET_FW_PROFILE2_ALL, NET_FW_RULE_DIR_IN, NetFwPolicy2, NetFwRule,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
                SAFEARRAY,
            },
            Ole::{IEnumVARIANT, SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
            Variant::{VARIANT, VARIANT_0_0, VT_ARRAY, VT_VARIANT},
        },
    },
    core::{BSTR, Interface},
};

const GROUP: &str = "Alan";
const MEMBERS: &str = "10.213.0.0/16";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    name: String,
    allow: bool,
    /// ICMP, TCP or UDP by their number.
    protocol: i32,
    ports: Option<String>,
    from: &'static str,
    /// What a rule is tied to. The relay is reached from outside, so its rule is for this program instead.
    only_for: OnlyFor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnlyFor {
    OurAdapter,
    ThisProgram,
}

/// A block wins over every permission, also over those that games got from the user.
fn rules(hosted: &BTreeSet<Port>, relay: Option<u16>) -> Vec<Rule> {
    let never: Vec<String> = NEVER_OPEN.iter().map(u16::to_string).collect();
    let block = |(protocol, name)| Rule {
        name: format!("Alan: never open ({name})"),
        allow: false,
        protocol,
        ports: Some(never.join(",")),
        from: "*",
        only_for: OnlyFor::OurAdapter,
    };
    let allow = |port: &Port| {
        let (protocol, name, port) = match port {
            Port::Tcp(port) => (6, format!("TCP {port}"), Some(port.to_string())),
            Port::Udp(port) => (17, format!("UDP {port}"), Some(port.to_string())),
            Port::Ping => (1, "ping".into(), None),
        };
        Rule {
            name: format!("Alan: hosted {name}"),
            allow: true,
            protocol,
            ports: port,
            from: MEMBERS,
            only_for: OnlyFor::OurAdapter,
        }
    };
    let relay = relay.map(|port| Rule {
        name: format!("Alan: relay TCP {port}"),
        allow: true,
        protocol: 6,
        ports: Some(port.to_string()),
        from: "*",
        only_for: OnlyFor::ThisProgram,
    });
    let blocks = [(6, "TCP"), (17, "UDP")].map(block);
    blocks
        .into_iter()
        .chain(hosted.iter().map(allow))
        .chain(relay)
        .collect()
}

pub struct WindowsFirewall;

impl Firewall for WindowsFirewall {
    fn set(&self, hosted: &BTreeSet<Port>, relay: Option<u16>) -> Result<()> {
        let wanted = rules(hosted, relay);
        with_com(move || {
            let all = policy()?;
            let adapter = only(adapter::NAME)?;
            // Windows needs a moment to know a new adapter by its name.
            for _ in 0..10 {
                if build(&wanted[0], &adapter).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            // The new ones first, so that the blocks have no gap.
            let old = ours(&all)?;
            for rule in &wanted {
                if !old.contains(&rule.name) {
                    let made = build(rule, &adapter).with_context(|| rule.name.clone())?;
                    // SAFETY: a complete rule of our own.
                    unsafe { all.Add(&made) }.with_context(|| rule.name.clone())?;
                }
            }
            let outdated = |name: &&String| !wanted.iter().any(|rule| rule.name == **name);
            remove(&all, old.iter().filter(outdated))
        })
    }

    fn clear(&self) {
        let result = with_com(|| {
            let all = policy()?;
            remove(&all, ours(&all)?.iter())
        });
        if let Err(e) = result {
            warn!("cannot remove the firewall's rules: {e:#}");
        }
    }
}

/// On a thread of its own, because COM is set up for each thread.
fn with_com<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let thread = std::thread::spawn(|| {
        // SAFETY: ended below, after `work` has dropped all its objects.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let result = work();
        unsafe { CoUninitialize() };
        result
    });
    thread.join().map_err(|_| anyhow!("the firewall thread failed"))?
}

fn policy() -> Result<INetFwRules> {
    // SAFETY: COM is ready on this thread.
    unsafe {
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        Ok(policy.Rules()?)
    }
}

/// The names of the rules in our group.
fn ours(all: &INetFwRules) -> Result<Vec<String>> {
    let mut found = Vec::new();
    // SAFETY: `one` is initialized and released by its Drop.
    unsafe {
        let list: IEnumVARIANT = all._NewEnum()?.cast()?;
        loop {
            let mut one = [VARIANT::default()];
            let mut count = 0;
            if list.Next(&mut one, &mut count).is_err() || count == 0 {
                return Ok(found);
            }
            let rule: INetFwRule = windows::core::IUnknown::try_from(&one[0])
                .or_else(|_| {
                    windows::Win32::System::Com::IDispatch::try_from(&one[0]).and_then(|d| d.cast())
                })?
                .cast()?;
            if rule.Grouping().is_ok_and(|group| group == GROUP) {
                found.push(rule.Name()?.to_string());
            }
        }
    }
}

fn remove<'a>(all: &INetFwRules, names: impl Iterator<Item = &'a String>) -> Result<()> {
    for name in names {
        // SAFETY: a plain call. Windows removes by name; ours all begin with "Alan: ".
        unsafe { all.Remove(&BSTR::from(name)) }.with_context(|| name.clone())?;
    }
    Ok(())
}

/// A list with one adapter's name, as the firewall wants it.
fn only(adapter: &str) -> Result<VARIANT> {
    let name = VARIANT::from(BSTR::from(adapter));
    // SAFETY: the array gets a copy of `name`, and the VARIANT then owns the array.
    unsafe {
        let list: *mut SAFEARRAY = SafeArrayCreateVector(VT_VARIANT, 0, 1);
        anyhow::ensure!(!list.is_null(), "out of memory");
        if let Err(e) = SafeArrayPutElement(list, &0, (&raw const name).cast()) {
            let _ = SafeArrayDestroy(list);
            return Err(e.into());
        }
        let mut all = VARIANT::default();
        let mut inner = VARIANT_0_0 {
            vt: windows::Win32::System::Variant::VARENUM(VT_ARRAY.0 | VT_VARIANT.0),
            ..Default::default()
        };
        inner.Anonymous.parray = list;
        all.Anonymous.Anonymous = ManuallyDrop::new(inner);
        Ok(all)
    }
}

fn build(rule: &Rule, adapter: &VARIANT) -> Result<INetFwRule> {
    // SAFETY: COM is ready on this thread, and all arguments outlive the calls.
    unsafe {
        let new: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
        new.SetName(&BSTR::from(&rule.name))?;
        new.SetGrouping(&BSTR::from(GROUP))?;
        new.SetDescription(&BSTR::from("Set by Alan while it is on"))?;
        // Before the ports, which exist only for TCP and UDP.
        new.SetProtocol(rule.protocol)?;
        match &rule.ports {
            Some(ports) => new.SetLocalPorts(&BSTR::from(ports))?,
            None => new.SetIcmpTypesAndCodes(&BSTR::from("8:*"))?,
        }
        new.SetRemoteAddresses(&BSTR::from(rule.from))?;
        new.SetDirection(NET_FW_RULE_DIR_IN)?;
        new.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
        match rule.only_for {
            OnlyFor::OurAdapter => new.SetInterfaces(adapter).context("our adapter")?,
            OnlyFor::ThisProgram => {
                let program = std::env::current_exe()?;
                new.SetApplicationName(&BSTR::from(program.to_str().context("this program's path")?))?;
            }
        }
        new.SetAction(if rule.allow {
            NET_FW_ACTION_ALLOW
        } else {
            NET_FW_ACTION_BLOCK
        })?;
        new.SetEnabled(true.into())?;
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_never_open_is_blocked_and_what_is_hosted_is_allowed() {
        let none = rules(&BTreeSet::new(), None);
        assert_eq!(none.len(), 2);
        for rule in &none {
            assert!(!rule.allow && rule.from == "*");
            assert_eq!(rule.ports.as_deref(), Some("135,137,138,139,445,3389,5985,5986"));
        }
        let hosted = [Port::Tcp(3979), Port::Udp(3979), Port::Ping];
        let new = rules(&hosted.into_iter().collect(), None);
        assert_eq!(new[..2], none);
        let seen: Vec<_> = new[2..]
            .iter()
            .map(|r| (r.allow, r.protocol, r.ports.as_deref(), r.from))
            .collect();
        let expected = [
            (true, 6, Some("3979"), MEMBERS),
            (true, 17, Some("3979"), MEMBERS),
            (true, 1, None, MEMBERS),
        ];
        assert_eq!(seen, expected);
        assert!(new.iter().all(|r| r.name.starts_with("Alan: ")));
        assert!(new.iter().all(|r| r.only_for == OnlyFor::OurAdapter));
    }

    #[test]
    fn only_a_relay_is_open_to_others_and_only_at_its_port() {
        let with = rules(&BTreeSet::new(), Some(3340));
        assert_eq!(with[..2], rules(&BTreeSet::new(), None));
        let relay = Rule {
            name: "Alan: relay TCP 3340".into(),
            allow: true,
            protocol: 6,
            ports: Some("3340".into()),
            from: "*",
            only_for: OnlyFor::ThisProgram,
        };
        assert_eq!(with[2..], [relay]);
    }

    #[test]
    fn windows_ties_the_relay_to_this_program_and_port() {
        with_com(|| {
            let rule = &rules(&BTreeSet::new(), Some(3340))[2];
            // Must not need our adapter: Windows knows none by this name.
            let made = build(rule, &only("alan-no-such-adapter")?)?;
            unsafe {
                let program = std::env::current_exe()?;
                assert_eq!(made.ApplicationName()?.to_string(), program.to_str().unwrap());
                assert_eq!(made.Grouping()?, GROUP);
                assert_eq!(
                    (made.Protocol()?, made.LocalPorts()?.to_string()),
                    (6, "3340".into())
                );
                assert_eq!(made.Direction()?, NET_FW_RULE_DIR_IN);
                assert_eq!(made.Action()?, NET_FW_ACTION_ALLOW);
                assert!(!made.EdgeTraversal()?.as_bool());
            }
            Ok(())
        })
        .unwrap();
    }

    /// Makes the rules without adding them, which needs no rights, and reads this PC's list.
    #[test]
    fn windows_accepts_the_rules() {
        with_com(|| {
            // An installed Alan has rules of its own.
            let before = ours(&policy()?)?;
            let some_adapter = std::process::Command::new("netsh")
                .args(["interface", "ipv4", "show", "interfaces"])
                .output()?;
            let text = String::from_utf8_lossy(&some_adapter.stdout).into_owned();
            let name = text
                .lines()
                .filter_map(|l| l.split_once("  connected"))
                .find(|(l, _)| !l.is_empty());
            let name = name.expect("some adapter").1.trim().to_owned();
            let adapter = only(&name)?;
            for rule in rules(
                &[Port::Tcp(25565), Port::Udp(3979), Port::Ping]
                    .into_iter()
                    .collect(),
                None,
            ) {
                let made = build(&rule, &adapter)?;
                unsafe {
                    assert_eq!(made.Name()?, rule.name.as_str());
                    assert_eq!(made.Grouping()?, GROUP);
                    assert_eq!(made.Protocol()?, rule.protocol);
                    assert_eq!(
                        made.Action()?,
                        if rule.allow {
                            NET_FW_ACTION_ALLOW
                        } else {
                            NET_FW_ACTION_BLOCK
                        }
                    );
                    if let Some(ports) = &rule.ports {
                        assert_eq!(made.LocalPorts()?, ports.as_str());
                    }
                    let from = made.RemoteAddresses()?.to_string();
                    assert!(
                        if rule.allow {
                            from.starts_with("10.213.0.0/")
                        } else {
                            from == "*"
                        },
                        "{from}"
                    );
                    assert_eq!(made.Interfaces()?.vt().0, VT_ARRAY.0 | VT_VARIANT.0);
                }
            }
            // An adapter that is not there is an error, and not a rule for all adapters.
            let nowhere = only("alan-no-such-adapter")?;
            assert!(build(&rules(&BTreeSet::new(), None)[0], &nowhere).is_err());
            assert_eq!(ours(&policy()?)?, before);
            Ok(())
        })
        .unwrap();
    }
}
