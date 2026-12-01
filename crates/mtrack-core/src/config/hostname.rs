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

/// Resolves the effective hostname for profile matching.
///
/// Priority:
/// 1. MTRACK_HOSTNAME environment variable (allows override for testing/deployment)
/// 2. System hostname via gethostname()
pub fn resolve_hostname() -> String {
    hostname_or_override(std::env::var(HOSTNAME_VAR).ok())
}

/// The variable that names this host for profile matching, over the
/// system hostname.
pub const HOSTNAME_VAR: &str = "MTRACK_HOSTNAME";

/// `override_name` unless it is unset or empty, else the system hostname.
fn hostname_or_override(override_name: Option<String>) -> String {
    override_name
        .filter(|h| !h.is_empty())
        .or_else(machine_hostname)
        .unwrap_or_else(|| "unknown".to_string())
}

/// The machine's own hostname, as the OS has it, whatever `MTRACK_HOSTNAME`
/// says: what a client on the network reaches it by (with mDNS's `.local`).
pub fn machine_hostname() -> Option<String> {
    hostname::get().ok().and_then(|h| h.into_string().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_override_names_the_host() {
        assert_eq!(
            hostname_or_override(Some("test-host".to_string())),
            "test-host"
        );
    }

    #[test]
    fn an_empty_or_absent_override_falls_back_to_the_system_hostname() {
        let system = machine_hostname().unwrap_or_else(|| "unknown".to_string());
        assert_eq!(hostname_or_override(Some(String::new())), system);
        assert_eq!(hostname_or_override(None), system);
    }
}
