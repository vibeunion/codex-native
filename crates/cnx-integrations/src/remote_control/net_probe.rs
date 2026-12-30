//! Multi-NIC physical LAN IPv4 & Tailscale mesh interface sniffer (`net_probe`).
//!
//! - On macOS / Linux: enumerates active network interfaces directly via `libc::getifaddrs`,
//!   filtering loopback (`127.0.0.0/8`, `lo*`), link-local (`169.254.0.0/16`), and container/VM
//!   virtual bridges (`docker*`, `veth*`, `br-*`, `virbr*`, `cni*`, `flannel*`, `vboxnet*`, `vmnet*`).
//! - On Windows: combines zero-packet UDP routing table socket probes with `ipconfig` interface
//!   parsing while filtering WSL / Hyper-V / Docker / VMware virtual switches.
//! - Automatically identifies Tailscale CGNAT (`100.64.0.0/10`) virtual interface IPs and queries
//!   `tailscale status --json` (when the `tailscale` CLI is installed) for MagicDNS and HTTPS
//!   `CertDomains`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PROBE_CACHE_TTL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterfaceIpClass {
    Lan,
    Tailscale,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkProbeSnapshot {
    /// Active physical LAN IPv4 addresses (`192.168.x.x`, `10.x.x.x`, `172.16-31.x.x`),
    /// ordered with the default-route interface first.
    pub lan_ipv4s: Vec<String>,
    /// Active Tailscale `100.64.0.0/10` IPv4 addresses.
    pub tailscale_ipv4s: Vec<String>,
    /// Tailscale MagicDNS hostname (e.g. `macbook-pro.tail1234.ts.net`), if available.
    pub tailscale_magic_dns: Option<String>,
    /// First Tailscale HTTPS certificate domain from `CertDomains`, if available.
    pub tailscale_https_domain: Option<String>,
    /// Whether the `tailscale` CLI binary was discovered on this machine.
    pub tailscale_cli_found: bool,
}

impl NetworkProbeSnapshot {
    /// Builds the best LAN HTTP base URL for the given gateway port.
    pub fn primary_lan_url(&self, port: u16) -> Option<String> {
        let ip = self.lan_ipv4s.first()?;
        Some(format!("http://{ip}:{port}"))
    }

    /// Builds the best Tailscale base URL for the given gateway port.
    /// Prefers MagicDNS hostname over raw `100.x.y.z` IP when available so mobile browsers get a
    /// readable host label; still targets `:port` where `RemoteControlGateway` listens.
    pub fn primary_tailscale_url(&self, port: u16) -> Option<String> {
        if let Some(dns) = self
            .tailscale_https_domain
            .as_deref()
            .or(self.tailscale_magic_dns.as_deref())
            .filter(|s| !s.trim().is_empty())
        {
            return Some(format!(
                "http://{}:{port}",
                dns.trim().trim_end_matches('.')
            ));
        }
        let ip = self.tailscale_ipv4s.first()?;
        Some(format!("http://{ip}:{port}"))
    }
}

/// Returns true if an interface name belongs to loopback, Docker/Kubernetes/container veth bridges,
/// local hypervisor host-only networks, or Apple AWDL/AirDrop point-to-point links.
pub fn is_ignored_interface_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    const IGNORED_PREFIXES: &[&str] = &[
        "lo",
        "docker",
        "veth",
        "br-",
        "virbr",
        "cni",
        "flannel",
        "calico",
        "weave",
        "kube",
        "Podman",
        "podman",
        "vboxnet",
        "vmnet",
        "vethernet",
        "awdl",
        "llw",
        "anpi",
        "gif",
        "stf",
        "ap",
        "p2p",
        "pktap",
        "ipsec",
    ];
    IGNORED_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(&prefix.to_ascii_lowercase()))
}

fn is_tunnel_interface_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.starts_with("utun")
        || lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("tailscale")
        || lower.starts_with("wg")
}

/// Returns true if `ip` is inside RFC 6598 CGNAT `100.64.0.0/10` (used by Tailscale).
pub fn is_tailscale_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 100 && (64..=127).contains(&b)
}

/// Classifies an `(interface_name, ipv4)` pair into physical `Lan`, `Tailscale`, or `None`.
pub fn classify_ipv4_interface(if_name: &str, ip: Ipv4Addr) -> Option<InterfaceIpClass> {
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_link_local()
    {
        return None;
    }
    if is_ignored_interface_name(if_name) {
        return None;
    }
    if is_tailscale_cgnat_ipv4(ip) {
        return Some(InterfaceIpClass::Tailscale);
    }
    let [a, b, _, _] = ip.octets();
    let is_rfc1918 = a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168);
    if is_rfc1918 && !is_tunnel_interface_name(if_name) {
        return Some(InterfaceIpClass::Lan);
    }
    None
}

fn lan_interface_priority(if_name: &str, ip: Ipv4Addr, default_route_ip: Option<Ipv4Addr>) -> u8 {
    if default_route_ip == Some(ip) {
        return 0;
    }
    let lower = if_name.to_ascii_lowercase();
    let physical_rank = if lower.starts_with("en")
        || lower.starts_with("eth")
        || lower.starts_with("wl")
        || lower.starts_with("wi-fi")
        || lower.starts_with("ethernet")
    {
        1
    } else {
        3
    };
    let [a, b, _, _] = ip.octets();
    if a == 192 && b == 168 {
        physical_rank
    } else {
        physical_rank + 1
    }
}

/// Probes the OS routing table via an unbound UDP connect (transmits 0 packets on the wire).
fn probe_udp_route_ipv4(remote_target: SocketAddr) -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect(remote_target).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() => {
            Some(v4)
        }
        _ => None,
    }
}

#[cfg(unix)]
fn enumerate_os_ipv4_interfaces() -> Vec<(String, Ipv4Addr)> {
    let mut results = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `getifaddrs` initializes `ifap` on return code 0 and is paired with `freeifaddrs`.
    let rc = unsafe { libc::getifaddrs(&mut ifap) };
    if rc != 0 || ifap.is_null() {
        return results;
    }

    let mut cur = ifap;
    while !cur.is_null() {
        // SAFETY: `cur` points to a valid node in the `ifaddrs` linked list allocated by `getifaddrs`.
        unsafe {
            let ifa = &*cur;
            let flags = ifa.ifa_flags as i32;
            let is_up = (flags & libc::IFF_UP) != 0;
            let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;
            if is_up && !is_loopback && !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
                let family = i32::from((*ifa.ifa_addr).sa_family);
                if family == libc::AF_INET {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    let name = std::ffi::CStr::from_ptr(ifa.ifa_name)
                        .to_string_lossy()
                        .into_owned();
                    results.push((name, ip));
                }
            }
            cur = ifa.ifa_next;
        }
    }

    // SAFETY: frees the list allocated by `libc::getifaddrs`.
    unsafe {
        libc::freeifaddrs(ifap);
    }
    results
}

#[cfg(windows)]
fn enumerate_os_ipv4_interfaces() -> Vec<(String, Ipv4Addr)> {
    let mut cmd = Command::new("ipconfig");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    let Ok(output) = crate::worktree::run_cmd_bounded(
        &mut cmd,
        "ipconfig",
        None,
        Duration::from_secs(2),
        128 * 1024,
        32 * 1024,
    ) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    parse_windows_ipconfig_output(&text)
}

#[cfg(not(any(unix, windows)))]
fn enumerate_os_ipv4_interfaces() -> Vec<(String, Ipv4Addr)> {
    Vec::new()
}

/// Parses Windows `ipconfig` stdout (English & localized Chinese/international layouts) into
/// `(adapter_section_label, Ipv4Addr)` pairs while skipping virtual hypervisor/WSL/Docker adapters.
pub fn parse_windows_ipconfig_output(stdout: &str) -> Vec<(String, Ipv4Addr)> {
    let mut out = Vec::new();
    let mut current_adapter = String::from("ethernet");
    let mut ignore_section = false;

    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_indented = raw_line.starts_with(' ') || raw_line.starts_with('\t');
        if !is_indented && trimmed.ends_with(':') {
            let header = trimmed.trim_end_matches(':').trim();
            let lower = header.to_ascii_lowercase();
            ignore_section = lower.contains("vethernet")
                || lower.contains("docker")
                || lower.contains("wsl")
                || lower.contains("vmware")
                || lower.contains("virtualbox")
                || lower.contains("hyper-v")
                || lower.contains("loopback");
            current_adapter = if lower.contains("tailscale") {
                "tailscale0".to_string()
            } else if lower.contains("wi-fi") || lower.contains("wlan") || header.contains("无线")
            {
                "wlan0".to_string()
            } else {
                "eth0".to_string()
            };
            continue;
        }
        if ignore_section {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("ipv4") || (lower.starts_with("ip ") && lower.contains(':')) {
            if let Some((_, rhs)) = trimmed.split_once(':') {
                let candidate = rhs
                    .trim()
                    .trim_end_matches("(Preferred)")
                    .trim_end_matches("(首选)")
                    .trim();
                if let Ok(ip) = candidate.parse::<Ipv4Addr>() {
                    out.push((current_adapter.clone(), ip));
                }
            }
        }
    }
    out
}

fn find_tailscale_cli() -> Option<PathBuf> {
    if let Ok(paths) = std::env::var("PATH") {
        for dir in std::env::split_paths(&paths) {
            for name in ["tailscale", "tailscale.exe"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    let well_known = [
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/opt/homebrew/bin/tailscale",
        "/usr/local/bin/tailscale",
        "/usr/bin/tailscale",
        r"C:\Program Files\Tailscale\tailscale.exe",
    ];
    well_known
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedTailscaleStatus {
    pub ipv4s: Vec<String>,
    pub magic_dns: Option<String>,
    pub https_domain: Option<String>,
}

/// Parses `tailscale status --json` output to extract active Tailscale IPv4s, MagicDNS name,
/// and `CertDomains`.
pub fn parse_tailscale_status_json(raw_json: &str) -> Option<ParsedTailscaleStatus> {
    let val: Value = serde_json::from_str(raw_json).ok()?;
    let backend_state = val
        .get("BackendState")
        .and_then(|v| v.as_str())
        .unwrap_or("Running");
    if matches!(backend_state, "Stopped" | "NoState" | "NeedsLogin") {
        return Some(ParsedTailscaleStatus::default());
    }

    let mut ipv4s = Vec::new();
    let mut collect_ips = |arr: Option<&Vec<Value>>| {
        if let Some(list) = arr {
            for item in list {
                if let Some(s) = item.as_str() {
                    if let Ok(ip) = s.trim().parse::<Ipv4Addr>() {
                        if is_tailscale_cgnat_ipv4(ip) {
                            let s_ip = ip.to_string();
                            if !ipv4s.contains(&s_ip) {
                                ipv4s.push(s_ip);
                            }
                        }
                    }
                }
            }
        }
    };
    collect_ips(val.get("TailscaleIPs").and_then(|v| v.as_array()));
    collect_ips(
        val.get("Self")
            .and_then(|s| s.get("TailscaleIPs"))
            .and_then(|v| v.as_array()),
    );

    let magic_dns = val
        .get("Self")
        .and_then(|s| s.get("DNSName"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty() && s.contains('.'));

    let https_domain = val
        .get("CertDomains")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty());

    Some(ParsedTailscaleStatus {
        ipv4s,
        magic_dns,
        https_domain,
    })
}

/// Executes a fresh synchronous probe of physical LAN NICs and Tailscale status.
pub fn probe_network_interfaces_now() -> NetworkProbeSnapshot {
    let default_lan_route = probe_udp_route_ipv4(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
        80,
    ));
    let tailscale_route = probe_udp_route_ipv4(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(100, 100, 100, 100)),
        80,
    ));

    let raw_ifaces = enumerate_os_ipv4_interfaces();
    let mut lan_candidates: Vec<(u8, String)> = Vec::new();
    let mut tailscale_ipv4s: Vec<String> = Vec::new();

    for (if_name, ip) in raw_ifaces {
        match classify_ipv4_interface(&if_name, ip) {
            Some(InterfaceIpClass::Lan) => {
                let prio = lan_interface_priority(&if_name, ip, default_lan_route);
                let ip_str = ip.to_string();
                if !lan_candidates
                    .iter()
                    .any(|(_, existing)| existing == &ip_str)
                {
                    lan_candidates.push((prio, ip_str));
                }
            }
            Some(InterfaceIpClass::Tailscale) => {
                let ip_str = ip.to_string();
                if !tailscale_ipv4s.contains(&ip_str) {
                    tailscale_ipv4s.push(ip_str);
                }
            }
            None => {}
        }
    }

    // Fallback to UDP route probe if OS interface enumeration yielded no LAN address (e.g. restricted container/Windows locale)
    if let Some(route_ip) = default_lan_route {
        if classify_ipv4_interface("eth0", route_ip) == Some(InterfaceIpClass::Lan) {
            let s = route_ip.to_string();
            if !lan_candidates.iter().any(|(_, existing)| existing == &s) {
                lan_candidates.push((0, s));
            }
        }
    }
    if let Some(ts_ip) = tailscale_route {
        if is_tailscale_cgnat_ipv4(ts_ip) {
            let s = ts_ip.to_string();
            if !tailscale_ipv4s.contains(&s) {
                tailscale_ipv4s.push(s);
            }
        }
    }

    lan_candidates.sort_by_key(|(prio, _)| *prio);
    let lan_ipv4s: Vec<String> = lan_candidates.into_iter().map(|(_, ip)| ip).collect();

    let ts_cli = find_tailscale_cli();
    let tailscale_cli_found = ts_cli.is_some();
    let mut tailscale_magic_dns = None;
    let mut tailscale_https_domain = None;

    if let Some(bin) = ts_cli {
        let mut cmd = Command::new(&bin);
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.args(["status", "--json"]);
        if let Ok(output) = crate::worktree::run_cmd_bounded(
            &mut cmd,
            "tailscale status --json",
            None,
            Duration::from_millis(1500),
            256 * 1024,
            32 * 1024,
        ) {
            if output.status.success() {
                let json_str = String::from_utf8_lossy(&output.stdout);
                if let Some(parsed) = parse_tailscale_status_json(&json_str) {
                    for ip in parsed.ipv4s {
                        if !tailscale_ipv4s.contains(&ip) {
                            tailscale_ipv4s.push(ip);
                        }
                    }
                    tailscale_magic_dns = parsed.magic_dns;
                    tailscale_https_domain = parsed.https_domain;
                }
            }
        }
    }

    NetworkProbeSnapshot {
        lan_ipv4s,
        tailscale_ipv4s,
        tailscale_magic_dns,
        tailscale_https_domain,
        tailscale_cli_found,
    }
}

static PROBE_CACHE: OnceLock<Mutex<Option<(Instant, NetworkProbeSnapshot)>>> = OnceLock::new();

/// Returns a cached `NetworkProbeSnapshot` (refreshed automatically after 15s TTL).
pub fn probe_network_cached() -> NetworkProbeSnapshot {
    let cell = PROBE_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cell.lock() {
        if let Some((ts, snap)) = guard.as_ref() {
            if ts.elapsed() < PROBE_CACHE_TTL {
                return snap.clone();
            }
        }
    }
    refresh_network_probe_cache()
}

/// Forces an immediate network & Tailscale interface re-probe and updates the global cache.
pub fn refresh_network_probe_cache() -> NetworkProbeSnapshot {
    let fresh = probe_network_interfaces_now();
    let cell = PROBE_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cell.lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_loopback_link_local_and_docker_bridges_while_extracting_lan_and_tailscale() {
        assert_eq!(
            classify_ipv4_interface("lo0", Ipv4Addr::new(127, 0, 0, 1)),
            None
        );
        assert_eq!(
            classify_ipv4_interface("en0", Ipv4Addr::new(169, 254, 12, 34)),
            None
        );
        assert_eq!(
            classify_ipv4_interface("docker0", Ipv4Addr::new(172, 17, 0, 1)),
            None
        );
        assert_eq!(
            classify_ipv4_interface("br-8f3a12c", Ipv4Addr::new(172, 18, 0, 1)),
            None
        );
        assert_eq!(
            classify_ipv4_interface("veth99abc", Ipv4Addr::new(10, 244, 0, 5)),
            None
        );
        assert_eq!(
            classify_ipv4_interface("vmnet8", Ipv4Addr::new(192, 168, 150, 1)),
            None
        );
        assert_eq!(
            classify_ipv4_interface("en0", Ipv4Addr::new(192, 168, 31, 88)),
            Some(InterfaceIpClass::Lan)
        );
        assert_eq!(
            classify_ipv4_interface("eth0", Ipv4Addr::new(10, 0, 4, 21)),
            Some(InterfaceIpClass::Lan)
        );
        assert_eq!(
            classify_ipv4_interface("utun4", Ipv4Addr::new(100, 95, 12, 7)),
            Some(InterfaceIpClass::Tailscale)
        );
        assert_eq!(
            classify_ipv4_interface("tailscale0", Ipv4Addr::new(100, 64, 0, 1)),
            Some(InterfaceIpClass::Tailscale)
        );
        // 100.128.x.x is outside 100.64.0.0/10 CGNAT
        assert_eq!(
            classify_ipv4_interface("en0", Ipv4Addr::new(100, 128, 1, 1)),
            None
        );
    }

    #[test]
    fn parses_tailscale_status_json_magic_dns_and_cert_domains() {
        let sample = r#"{
            "BackendState": "Running",
            "TailscaleIPs": ["100.101.42.9", "fd7a:115c:a1e0::9"],
            "CertDomains": ["zhd-macbook.tail99a1.ts.net"],
            "Self": {
                "DNSName": "zhd-macbook.tail99a1.ts.net.",
                "TailscaleIPs": ["100.101.42.9"]
            }
        }"#;
        let parsed = parse_tailscale_status_json(sample).expect("valid status json");
        assert_eq!(parsed.ipv4s, vec!["100.101.42.9".to_string()]);
        assert_eq!(
            parsed.magic_dns.as_deref(),
            Some("zhd-macbook.tail99a1.ts.net")
        );
        assert_eq!(
            parsed.https_domain.as_deref(),
            Some("zhd-macbook.tail99a1.ts.net")
        );

        let stopped = r#"{"BackendState": "Stopped", "TailscaleIPs": ["100.101.42.9"]}"#;
        let parsed_stopped = parse_tailscale_status_json(stopped).unwrap();
        assert!(parsed_stopped.ipv4s.is_empty());
    }

    #[test]
    fn parses_windows_ipconfig_and_skips_wsl_and_docker_vethernet() {
        let sample = r#"
Windows IP Configuration

Ethernet adapter vEthernet (WSL):

   Connection-specific DNS Suffix  . :
   IPv4 Address. . . . . . . . . . . : 172.26.144.1

Wireless LAN adapter Wi-Fi:

   IPv4 Address. . . . . . . . . . . : 192.168.1.56(Preferred)
   Subnet Mask . . . . . . . . . . . : 255.255.255.0

Unknown adapter Tailscale:

   IPv4 Address. . . . . . . . . . . : 100.88.14.2
"#;
        let parsed = parse_windows_ipconfig_output(sample);
        assert_eq!(
            parsed,
            vec![
                ("wlan0".to_string(), Ipv4Addr::new(192, 168, 1, 56)),
                ("tailscale0".to_string(), Ipv4Addr::new(100, 88, 14, 2)),
            ]
        );
    }
}
