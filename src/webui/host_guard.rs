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
//! A request is let through when its `Host` is an IP address, `localhost`,
//! the machine's hostname or `<hostname>.local`, or a name the operator
//! allowed with `--web-allowed-host`. A request with no `Host` (not a
//! browser's) is let through too.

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
    /// Lowercased, without ports.
    names: Arc<Vec<String>>,
}

impl AllowedHosts {
    /// The machine's own names, and `extra` (`--web-allowed-host`).
    pub fn new(extra: &[String]) -> AllowedHosts {
        let hostname = crate::config::resolve_hostname().to_ascii_lowercase();
        let mut names = vec![
            "localhost".to_string(),
            format!("{hostname}.local"),
            hostname,
        ];
        names.extend(extra.iter().map(|name| name.trim().to_ascii_lowercase()));
        AllowedHosts {
            names: Arc::new(names),
        }
    }

    /// Whether a request addressed to `host` (a `Host` header's value, with
    /// or without a port) is let through.
    pub fn allows(&self, host: &str) -> bool {
        let name = host_name(host);
        name.parse::<std::net::IpAddr>().is_ok()
            || self
                .names
                .iter()
                .any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(name))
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
