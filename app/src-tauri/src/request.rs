use serde::{Deserialize, Serialize};

/// What the window may ask of the service. Anything else is refused before it reaches the pipe.
/// No field may be called `id`: that is the number of the request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello {
        protocol: u32,
    },
    On {},
    Off {},
    SetName {
        name: String,
    },
    Join {
        code: String,
    },
    Leave {
        room: String,
    },
    SwitchRoom {
        room: String,
        on: bool,
    },
    LanRoom {
        room: Option<String>,
    },
    FindLanGames {
        on: bool,
    },
    Host {
        room: String,
        ports: Vec<Port>,
        label: String,
    },
    Unhost {
        label: String,
    },
    CreateRoom {
        name: String,
    },
    Rules(Rules),
    Invite {
        room: String,
        label: String,
        hours: u32,
    },
    CancelInvite {
        room: String,
        invite: String,
    },
    RemoveMember {
        room: String,
        device: String,
    },
    SetOnly {
        room: String,
        device: String,
        only: Option<Vec<String>>,
    },
    SetMachine {
        room: String,
        device: String,
        machine: bool,
    },
    SetNameEntry {
        room: String,
        name: String,
        device: Option<String>,
    },
    DeleteRoom {
        room: String,
    },
    RelayHost {
        on: bool,
        url: String,
    },
    AdminOverview {},
    AdminCreators {
        device: String,
        allowed: bool,
    },
    AdminBan {
        device: String,
        banned: bool,
    },
    AdminNames {
        name: String,
        device: Option<String>,
        room: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub proto: Proto,
    pub port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Proto {
    Tcp,
    Udp,
}

/// Only the fields that change are sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub room: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admins: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<Who>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove: Option<Who>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names_by: Option<Who>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    Owner,
    Admins,
    Members,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::Request;

    fn same(value: Value) {
        let request: Request =
            serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(serde_json::to_value(request).unwrap(), value);
    }

    #[test]
    fn requests_look_as_in_the_contract() {
        same(json!({"do": "hello", "protocol": 1}));
        same(json!({"do": "on"}));
        same(json!({"do": "switch_room", "room": "r", "on": true}));
        same(json!({"do": "lan_room", "room": null}));
        same(
            json!({"do": "host", "room": "r", "ports": [{"proto": "udp", "port": 3979}], "label": "OpenTTD"}),
        );
        same(json!({"do": "rules", "room": "r", "invite": "members"}));
        same(json!({"do": "cancel_invite", "room": "r", "invite": "i"}));
        same(json!({"do": "set_only", "room": "r", "device": "a", "only": null}));
        same(json!({"do": "set_machine", "room": "r", "device": "a", "machine": true}));
        same(json!({"do": "set_name_entry", "room": "r", "name": "minecraft", "device": null}));
        same(json!({"do": "admin_names", "name": "mygame", "device": "a", "room": "r"}));
    }

    #[test]
    fn everything_else_is_refused() {
        for value in [
            json!({"do": "shell", "command": "calc"}),
            json!({"do": "leave", "room": "r", "also": 1}),
            json!({"do": "host", "room": "r", "ports": [{"proto": "icmp", "port": 1}], "label": ""}),
            json!({"do": "host", "room": "r", "ports": [{"proto": "tcp", "port": 70000}], "label": ""}),
            json!({"do": "rules", "room": "r", "relays": 5}),
            json!({"do": "remove_member", "room": "r", "device": "a", "id": "a"}),
            json!({"do": "cancel_invite", "room": "r"}),
            json!({"room": "r"}),
        ] {
            assert!(
                serde_json::from_value::<Request>(value.clone()).is_err(),
                "{value}"
            );
        }
    }
}
