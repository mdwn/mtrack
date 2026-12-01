// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//

//! The web server answers only requests addressed to it by a name that is
//! its own: a DNS-rebinding page on any browser that reaches the show
//! network would otherwise drive the player under the attacker's own domain
//! name, and the browser, seeing one origin, would let it (#842). The MCP
//! server guards the same way.
//!
//! A request is let through when its `Host` is an IP address (any: one is
//! no name an attacker can point at the player), `localhost`, the machine's
//! hostname or its `.local` name (with the `-N` avahi gives a second machine
//! of one name), or a name the operator allowed with `--web-allowed-host`
//! (`*` allows every name, and turns this off). A request with no `Host`
//! (not a browser's) is let through too.

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

/// The names the web server answers to.
#[derive(Clone, Debug)]
pub struct AllowedHosts {
    /// Names answered to as they are, lowercased, without ports.
    names: Arc<Vec<String>>,
    /// The machine's names' first labels: each answered to with `.local`,
    /// and with the `-N` avahi gives a second machine of the same name
    /// (`mtrack-2.local`).
    labels: Arc<Vec<String>>,
    /// `--web-allowed-host '*'`: every name answered to.
    any: bool,
}

impl AllowedHosts {
    /// The machine's own names, and `extra` (`--web-allowed-host`).
    pub fn new(extra: &[String]) -> AllowedHosts {
        // The OS's hostname, and the one the player goes by
        // (`MTRACK_HOSTNAME`, which picks a profile), when they differ.
        let own: Vec<String> = [
            mtrack_core::config::hostname::machine_hostname(),
            Some(crate::config::resolve_hostname()),
        ]
        .into_iter()
        .flatten()
        .map(|name| name.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect();
        let labels: Vec<String> = own
            .iter()
            .filter_map(|name| name.split('.').next())
            .map(str::to_string)
            .collect();
        let mut names = vec!["localhost".to_string()];
        names.extend(own);
        let extra: Vec<String> = extra
            .iter()
            .map(|name| name.trim().to_ascii_lowercase())
            .collect();
        let any = extra.iter().any(|name| name == "*");
        names.extend(extra);
        AllowedHosts {
            names: Arc::new(names),
            labels: Arc::new(labels),
            any,
        }
    }

    /// Whether a request addressed to `host` (a `Host` header's value, with
    /// or without a port) is let through.
    pub fn allows(&self, host: &str) -> bool {
        let name = host_name(host).to_ascii_lowercase();
        if self.any || name.parse::<std::net::IpAddr>().is_ok() || self.names.contains(&name) {
            return true;
        }
        // `<label>.local`, or `<label>-N.local` as avahi renames a second.
        let Some(stem) = name.strip_suffix(".local") else {
            return false;
        };
        let base = match stem.rsplit_once('-') {
            Some((base, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => base,
            _ => stem,
        };
        self.labels
            .iter()
            .any(|label| label == stem || label == base)
    }
}

/// A `Host` header's name, without its port: `[::1]:8080` is `::1`.
fn host_name(host: &str) -> &str {
    let host = host.trim();
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    }
}

/// The middleware: a request addressed to a name the server does not answer
/// to is refused, saying what to do if the name is the operator's own.
pub async fn guard(State(allowed): State<AllowedHosts>, request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    match host {
        Some(host) if !allowed.allows(host) => {
            let name = host_name(host).to_string();
            tracing::warn!(
                host = name,
                "Web request refused: not addressed to this player"
            );
            (
                StatusCode::FORBIDDEN,
                format!(
                    "This player does not answer to the name \"{name}\". If that is how you \
                     reach it, start it with --web-allowed-host {name}\n"
                ),
            )
                .into_response()
        }
        _ => next.run(request).await,
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn its_own_names_and_addresses_are_answered() {
        let allowed = AllowedHosts::new(&["Stage.Example".to_string()]);
        let hostname = crate::config::resolve_hostname();
        for host in [
            "192.168.1.20:8080",
            "10.0.0.5",
            "[::1]:8080",
            "[fe80::1]",
            "localhost:8080",
            "LOCALHOST",
            "stage.example:8080",
            &format!("{hostname}:8080"),
            &format!("{hostname}.local:8080"),
        ] {
            assert!(allowed.allows(host), "{host}");
        }
    }

    #[test]
    fn a_second_machine_of_one_name_and_a_long_hostname_are_answered() {
        let allowed = AllowedHosts {
            names: Arc::new(vec!["localhost".into(), "stage.example.lan".into()]),
            labels: Arc::new(vec!["stage".into()]),
            any: false,
        };
        for host in ["stage.local", "stage-2.local:8080", "stage.example.lan"] {
            assert!(allowed.allows(host), "{host}");
        }
        assert!(!allowed.allows("stage-x.local"));
    }

    #[test]
    fn a_rebinding_name_is_refused() {
        let allowed = AllowedHosts::new(&[]);
        for host in [
            "attacker.example:8080",
            "attacker.example",
            "evil.localhost.example",
        ] {
            assert!(!allowed.allows(host), "{host}");
        }
        assert!(AllowedHosts::new(&["*".to_string()]).allows("anything.example"));
    }
}
