//! The request headers of the packs' MCP servers, in the credential vault: one
//! entry per server, a JSON map of names to values, under a name made up at
//! each save. `pack.json` has the headers' names and that reference; a value
//! never goes back into it.

use std::collections::BTreeMap;

use aeroric_protocol::packs::{Pack, PackServer};

use crate::context::{SecretKey, SecretStore};

fn account(reference: &str) -> SecretKey {
    SecretKey(format!("mcp-server:{reference}:headers"))
}

/// A reference is made up here and never taken from elsewhere: one written in a
/// folder that is imported, or sent by the page, could name another server's.
pub(super) fn drop_references(servers: &mut [PackServer]) {
    for server in servers {
        server.secret_ref = None;
    }
}

/// Put the values of `servers`' headers in the vault, each server's under a new
/// reference, and leave only the names. A failure leaves nothing in the vault
/// and no reference.
pub(super) fn seal(servers: &mut [PackServer], secrets: &dyn SecretStore) -> Result<(), String> {
    drop_references(servers);
    for at in 0..servers.len() {
        let server = &mut servers[at];
        let mut values = std::mem::take(&mut server.headers);
        server.headers = values.keys().map(|n| (n.clone(), String::new())).collect();
        values.retain(|_, value| !value.is_empty());
        if values.is_empty() {
            continue;
        }
        let reference = uuid::Uuid::new_v4().to_string();
        server.secret_ref = Some(reference.clone());
        let text = serde_json::to_string(&values).map_err(|e| e.to_string())?;
        if let Err(why) = secrets.set(&account(&reference), &text) {
            // A store can hold on to a value it could not save.
            forget(servers, secrets);
            drop_references(servers);
            return Err(format!("请求头没能存进凭据库，没有保存：{why}"));
        }
    }
    Ok(())
}

/// Put the values back into `packs`, in memory. One that cannot be had stays
/// empty, and its server is then not given to a session.
pub fn fill(packs: &mut [Pack], secrets: &dyn SecretStore) {
    for server in packs.iter_mut().flat_map(|pack| &mut pack.mcp_servers) {
        // The vault asks the system about an entry it does not know.
        let Some(reference) = server.secret_ref.as_ref() else {
            continue;
        };
        let held: BTreeMap<String, String> = secrets
            .get(&account(reference))
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        for (name, value) in &mut server.headers {
            *value = held.get(name).cloned().unwrap_or_default();
        }
    }
}

/// Delete the entries of `servers`; false when one stayed. It is of no use to
/// anyone: its reference is gone.
pub(super) fn forget(servers: &[PackServer], secrets: &dyn SecretStore) -> bool {
    let mut all = true;
    for server in servers {
        let Some(reference) = &server.secret_ref else {
            continue;
        };
        if secrets.delete(&account(reference)).is_err() {
            all = false;
            eprintln!(
                "[aeroric] MCP server {}: its headers were not deleted from the credential vault",
                server.name
            );
        }
    }
    all
}

#[cfg(test)]
#[path = "pack_secrets_tests.rs"]
mod tests;
