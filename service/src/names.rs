//! Tells Windows to ask our name server for `.alan`, by one rule in its name resolution policy table (NRPT). Others,
//! such as Tailscale, have rules there too: we only ever touch the one key with our own id.

use alan_core::dns::NAME_SERVER;
use alan_net::names::SystemNames;
use anyhow::{Context, Result};
use tracing::warn;
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR},
        System::{
            GroupPolicy::{RP_FORCE, RefreshPolicyEx},
            Registry::{
                HKEY, HKEY_LOCAL_MACHINE, KEY_ENUMERATE_SUB_KEYS, KEY_SET_VALUE, REG_CREATE_KEY_DISPOSITION,
                REG_DWORD, REG_MULTI_SZ, REG_OPEN_CREATE_OPTIONS, REG_OPTION_VOLATILE, REG_SZ,
                REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegEnumKeyW, RegOpenKeyExW,
                RegSetValueExW,
            },
        },
    },
    core::{BOOL, HSTRING, PCWSTR},
};

const TABLE: &str = r"SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig";
/// If an administrator's group policy has rules here, Windows ignores the other table.
const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows NT\DNSClient\DnsPolicyConfig";
const OURS: &str = "{6c4b9a1e-4d0b-4c7c-9b57-a1a9213e0053}";

#[link(name = "dnsapi")]
unsafe extern "system" {
    fn DnsFlushResolverCache() -> BOOL;
}

pub struct Nrpt;

impl SystemNames for Nrpt {
    fn set(&self) -> Result<()> {
        let table = if others_in(HKEY_LOCAL_MACHINE, POLICY) {
            POLICY
        } else {
            TABLE
        };
        // Gone after a restart of Windows, even if we never get to delete it.
        add(HKEY_LOCAL_MACHINE, table, REG_OPTION_VOLATILE).context("cannot set the rule for .alan")?;
        apply(table == POLICY);
        Ok(())
    }

    fn clear(&self) {
        for table in [TABLE, POLICY] {
            match remove(HKEY_LOCAL_MACHINE, table) {
                Ok(true) => apply(table == POLICY),
                Ok(false) => {}
                Err(e) => warn!("cannot remove the rule for .alan: {e:#}"),
            }
        }
    }
}

/// Windows notices the change by itself; this only makes it forget what it asked before.
fn apply(policy: bool) {
    // SAFETY: no pointers.
    unsafe {
        if policy && let Err(e) = RefreshPolicyEx(true, RP_FORCE) {
            warn!("cannot apply the rule for .alan: {e}");
        }
        let _ = DnsFlushResolverCache();
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: open, and ours.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn found(result: WIN32_ERROR) -> windows::core::Result<bool> {
    match result {
        ERROR_FILE_NOT_FOUND => Ok(false),
        other => other.ok().map(|()| true),
    }
}

fn others_in(root: HKEY, table: &str) -> bool {
    let mut key = HKEY::default();
    // SAFETY: `key` is closed by `Key`; the buffer's length is passed on.
    unsafe {
        if RegOpenKeyExW(
            root,
            &HSTRING::from(table),
            None,
            KEY_ENUMERATE_SUB_KEYS,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let key = Key(key);
        let mut name = [0; 256];
        (0..)
            .take_while(|n| RegEnumKeyW(key.0, *n, Some(&mut name)).is_ok())
            .count()
            > 0
    }
}

fn multi(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0, 0]);
    units.flat_map(u16::to_le_bytes).collect()
}

fn single(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn values() -> [(&'static str, REG_VALUE_TYPE, Vec<u8>); 6] {
    [
        ("Version", REG_DWORD, 1u32.to_le_bytes().into()),
        ("Name", REG_MULTI_SZ, multi(".alan")),
        ("GenericDNSServers", REG_SZ, single(&NAME_SERVER.to_string())),
        // 8: the list of servers above is what counts.
        ("ConfigOptions", REG_DWORD, 8u32.to_le_bytes().into()),
        ("DisplayName", REG_SZ, single("Alan")),
        ("Comment", REG_SZ, single("Set by Alan while it is on")),
    ]
}

fn add(root: HKEY, table: &str, options: REG_OPEN_CREATE_OPTIONS) -> Result<()> {
    remove(root, table)?;
    let mut key = HKEY::default();
    let path = HSTRING::from(format!(r"{table}\{OURS}"));
    let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
    // SAFETY: the strings outlive the calls; `key` is closed by `Key`.
    unsafe {
        RegCreateKeyExW(
            root,
            &path,
            None,
            PCWSTR::null(),
            options,
            KEY_SET_VALUE,
            None,
            &mut key,
            Some(&mut disposition),
        )
        .ok()?;
        let key = Key(key);
        for (name, kind, data) in values() {
            let written = RegSetValueExW(key.0, &HSTRING::from(name), None, kind, Some(&data)).ok();
            if let Err(e) = written {
                drop(key);
                let _ = remove(root, table);
                return Err(e.into());
            }
        }
    }
    Ok(())
}

/// Whether there was one.
fn remove(root: HKEY, table: &str) -> Result<bool> {
    let path = HSTRING::from(format!(r"{table}\{OURS}"));
    // SAFETY: the string outlives the call.
    Ok(found(unsafe { RegDeleteTreeW(root, &path) })?)
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::{
        KEY_ALL_ACCESS, REG_OPTION_NON_VOLATILE, RRF_RT_ANY, RegGetValueW, RegLoadAppKeyW,
    };
    use windows::core::w;

    use super::*;

    /// A registry of its own in a file. This PC's stays as it is.
    fn private(dir: &std::path::Path) -> Key {
        let mut key = HKEY::default();
        let file = HSTRING::from(dir.join("hive").as_os_str());
        unsafe { RegLoadAppKeyW(&file, &mut key, KEY_ALL_ACCESS.0, 0, None) }
            .ok()
            .unwrap();
        Key(key)
    }

    fn value(root: &Key, path: &str, name: &str) -> Option<Vec<u8>> {
        let mut data = vec![0; 200];
        let mut length = data.len() as u32;
        let (path, name) = (HSTRING::from(path), HSTRING::from(name));
        let data_at = Some(data.as_mut_ptr().cast());
        unsafe { RegGetValueW(root.0, &path, &name, RRF_RT_ANY, None, data_at, Some(&mut length)) }
            .ok()
            .ok()?;
        data.truncate(length as usize);
        Some(data)
    }

    #[test]
    fn our_rule_comes_and_goes_and_others_stay() {
        let dir = tempfile::tempdir().unwrap();
        let root = private(dir.path());
        assert!(!others_in(root.0, "Table"));
        assert!(!remove(root.0, "Table").unwrap());

        let mut other = HKEY::default();
        let path = HSTRING::from(r"Table\{5abe529b-675b-4486-8459-25a634dacc23}");
        unsafe {
            RegCreateKeyExW(
                root.0,
                &path,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut other,
                None,
            )
        }
        .ok()
        .unwrap();
        let other = Key(other);
        unsafe { RegSetValueExW(other.0, w!("Name"), None, REG_MULTI_SZ, Some(&multi(".ts.net"))) }
            .ok()
            .unwrap();
        assert!(others_in(root.0, "Table"));

        for _ in 0..2 {
            // Twice, as after a crash.
            add(root.0, "Table", REG_OPTION_NON_VOLATILE).unwrap();
        }
        let ours = format!(r"Table\{OURS}");
        assert_eq!(value(&root, &ours, "Name").unwrap(), multi(".alan"));
        assert_eq!(
            value(&root, &ours, "GenericDNSServers").unwrap(),
            single("10.213.0.53")
        );
        assert_eq!(value(&root, &ours, "ConfigOptions").unwrap(), [8, 0, 0, 0]);
        assert!(remove(root.0, "Table").unwrap());
        assert!(value(&root, &ours, "Name").is_none());
        assert_eq!(
            value(&root, r"Table\{5abe529b-675b-4486-8459-25a634dacc23}", "Name").unwrap(),
            multi(".ts.net")
        );
    }
}
