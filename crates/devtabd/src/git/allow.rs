//! The person's permissions for the page to push (§6.9, S14): the first push of a project to a remote waits for
//! the companion's window (or, without one, for `devtab push-allow` in the project's folder); the answer is kept in
//! `config.toml` for the triple (project id, remote's name, push address after `url.<base>.insteadOf` and
//! `pushInsteadOf`). The address is kept as a hash — the configuration never holds an address, which may carry a
//! token — so a new address (changed by the person, by a file `include.path` names, by `insteadOf`) asks again.
//! Forgotten when the project stops being writable (made read-only, its trusted folder removed), is removed, or by
//! `devtab push-forget` ([`forget_unwritable`] runs inside every change of the configuration).

use super::push::Target;
use crate::config::{Config, PushAllowed};
use crate::policy::classes;
use crate::state::{Supervisor, lock};
use devtab_companion_api::methods::ProjectClass;
use sha2::{Digest, Sha256};

/// The hash of a remote's push addresses that a permission names.
pub fn address_key(urls: &[String]) -> String {
    let mut urls = urls.to_vec();
    urls.sort();
    devtab_server_client::pin::hex(&Sha256::digest(urls.join("\n").as_bytes()))
}

/// Whether the person allowed pushes of `project` to this target.
pub fn allowed(config: &Config, project: &str, t: &Target) -> bool {
    allowed_for(config, project, &t.remote, &t.urls)
}

/// Whether the person allowed pushes of `project` to `remote` at `urls`.
pub fn allowed_for(config: &Config, project: &str, remote: &str, urls: &[String]) -> bool {
    let key = address_key(urls);
    config
        .push_allowed
        .get(project)
        .is_some_and(|all| all.iter().any(|a| a.remote == remote && a.address == key))
}

/// Drops the permissions of every project that is not writable now, or no longer added. A project whose settings this
/// version does not understand is not opened, and keeps them for the version that does.
pub fn forget_unwritable(config: &mut Config) {
    let writable: Vec<String> = config
        .projects
        .iter()
        .filter(|p| {
            classes::effective(p, &config.locations).class == ProjectClass::Mine
                || config.not_understood(p).is_some()
        })
        .map(|p| p.id.clone())
        .collect();
    config
        .push_allowed
        .retain(|id, all| writable.contains(id) && !all.is_empty());
    config
        .rest
        .forget_push(&|id, _| !writable.iter().any(|w| w == id));
}

impl Supervisor {
    /// Remembers a permission (`via`: `window` or `terminal`); false when it was there already.
    pub fn allow_push(
        &self,
        project: &str,
        remote: &str,
        urls: &[String],
        via: &str,
    ) -> std::io::Result<bool> {
        let mut config = lock(&self.config);
        if allowed_for(&config, project, remote, urls) {
            return Ok(false);
        }
        let mut next = config.clone();
        let all = next.push_allowed.entry(project.to_owned()).or_default();
        // One permission per remote: a new address replaces the old one.
        all.retain(|a| a.remote != remote);
        next.rest
            .forget_push(&|id, r| id == project && r == Some(remote));
        all.push(PushAllowed {
            remote: remote.to_owned(),
            address: address_key(urls),
            via: via.to_owned(),
            allowed_ms: self.clock.now_ms(),
        });
        next.save(&self.layout)?;
        *config = next;
        Ok(true)
    }

    /// Forgets the permissions of a project: one remote's, or all; the remotes forgotten.
    pub fn forget_push(&self, project: &str, remote: Option<&str>) -> std::io::Result<Vec<String>> {
        let mut config = lock(&self.config);
        let mut next = config.clone();
        let mut gone = Vec::new();
        if let Some(all) = next.push_allowed.get_mut(project) {
            all.retain(|a| {
                let forget = remote.is_none_or(|r| r == a.remote);
                if forget {
                    gone.push(a.remote.clone());
                }
                !forget
            });
            if all.is_empty() {
                next.push_allowed.remove(project);
            }
        }
        next.rest
            .forget_push(&|id, r| id == project && (remote.is_none() || remote == r));
        if next == *config {
            return Ok(gone);
        }
        next.save(&self.layout)?;
        *config = next;
        Ok(gone)
    }
}
