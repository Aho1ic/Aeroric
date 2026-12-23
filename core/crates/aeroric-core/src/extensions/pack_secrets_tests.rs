use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::context::MemorySecrets;

fn server(name: &str, headers: &[(&str, &str)]) -> PackServer {
    PackServer {
        name: name.into(),
        url: Some("https://x.dev/mcp".into()),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        ..PackServer::default()
    }
}

fn pack(servers: &[PackServer]) -> Pack {
    Pack {
        mcp_servers: servers.to_vec(),
        ..Pack::default()
    }
}

/// Saves `left` more entries and then only remembers them, as the keychain's
/// vault does when the system refuses the write. Counts what it is asked.
struct Refuses {
    held: MemorySecrets,
    left: AtomicUsize,
    asked: AtomicUsize,
}

impl Refuses {
    fn after(left: usize) -> Self {
        Self {
            held: MemorySecrets::default(),
            left: left.into(),
            asked: 0.into(),
        }
    }
}

impl SecretStore for Refuses {
    fn get(&self, key: &SecretKey) -> Result<Option<String>, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.held.get(key)
    }

    fn set(&self, key: &SecretKey, value: &str) -> Result<(), String> {
        self.held.set(key, value)?;
        let left = self.left.load(Ordering::SeqCst);
        self.left.store(left.saturating_sub(1), Ordering::SeqCst);
        (left > 0).then_some(()).ok_or("User canceled".into())
    }

    fn delete(&self, key: &SecretKey) -> Result<(), String> {
        self.held.delete(key)
    }
}

#[test]
fn values_go_to_the_vault_and_come_back_in_memory() {
    let vault = Refuses::after(9);
    let given = [
        server("one", &[("Authorization", "Bearer h-secret"), ("X-B", "b")]),
        server("none", &[]),
        server("part", &[("X-A", "a"), ("X-Lost", "")]),
        server("empty", &[("X-Lost", "")]),
    ];
    let mut servers = given.clone();
    seal(&mut servers, &vault).unwrap();
    let sealed = serde_json::to_string(&servers).unwrap();
    assert!(!sealed.contains("h-secret"), "{sealed}");
    let references: Vec<_> = servers.iter().map(|s| s.secret_ref.clone()).collect();
    assert!(references[0].is_some() && references[1].is_none());
    assert!(references[2].is_some() && references[3].is_none());
    assert_ne!(references[0], references[2]);
    let account = format!("mcp-server:{}:headers", references[0].as_ref().unwrap());
    assert_eq!(
        vault.held.peek(&account).unwrap(),
        r#"{"Authorization":"Bearer h-secret","X-B":"b"}"#
    );

    let mut packs = [pack(&servers)];
    fill(&mut packs, &vault);
    let filled = &packs[0].mcp_servers;
    for (filled, given) in filled.iter().zip(&given) {
        assert_eq!(filled.headers, given.headers);
    }
    assert_eq!(vault.asked.load(Ordering::SeqCst), 2, "only what is there");

    forget(&servers, &vault);
    assert!(vault.held.keys().is_empty());
    fill(&mut packs, &vault);
    let mut values = packs[0].mcp_servers[0].headers.values();
    assert!(values.all(|value| value.is_empty()), "gone, never stale");
}

/// The vault keeps in memory what it could not save: nothing of it stays, nor
/// what was saved before it. An entry named by the input is not touched.
#[test]
fn a_vault_that_refuses_leaves_nothing() {
    let vault = Refuses::after(1);
    let other = SecretKey("mcp-server:other:headers".into());
    vault.held.set(&other, "{}").unwrap();
    let mut servers = [
        server("one", &[("X-A", "h-secret")]),
        server("two", &[("X-A", "h-secret")]),
        PackServer {
            secret_ref: Some("other".into()),
            ..server("three", &[("X-A", "h-secret")])
        },
    ];
    let said = seal(&mut servers, &vault).unwrap_err();
    assert!(said.contains("User canceled"), "{said}");
    assert!(!said.contains("h-secret"), "{said}");
    assert_eq!(vault.held.keys(), [other.0]);
    assert!(servers.iter().all(|s| s.secret_ref.is_none()));
}
