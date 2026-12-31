use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

#[derive(Debug, Clone)]
pub struct UrlPolicy {
    pub allow_loopback: bool,
}

impl UrlPolicy {
    pub fn production() -> Self {
        Self {
            allow_loopback: false,
        }
    }
}

pub fn validate_navigation_url(raw: &str, policy: &UrlPolicy) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("invalid_url".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file:")
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("about:")
        || lower.starts_with("blob:")
        || lower.starts_with("view-source:")
    {
        return Err("blocked_url_scheme".into());
    }
    let (scheme, rest) = split_scheme(trimmed).ok_or_else(|| "invalid_url".to_string())?;
    if scheme != "http" && scheme != "https" {
        return Err("blocked_url_scheme".into());
    }
    if rest.contains('@') {
        return Err("url_userinfo_rejected".into());
    }
    let host = extract_host(rest).ok_or_else(|| "invalid_url".to_string())?;
    if host.is_empty() {
        return Err("invalid_url".into());
    }
    check_host(&host, policy)?;
    Ok(trimmed.to_string())
}

pub fn validate_current_url(raw: &str, policy: &UrlPolicy) -> Result<(), String> {
    if raw.is_empty() || raw == "about:blank" {
        return Ok(());
    }
    validate_navigation_url(raw, policy).map(|_| ())
}

/// Saklanmış Browser Evidence URL'sini denetler. Üretim navigasyon politikasındaki
/// şema, userinfo ve özel ağ kuralları durur; tarihsel loopback kaydı için
/// loopback kabul edilir. Hostname için yeniden DNS çözülmez.
pub fn validate_stored_browser_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("invalid_url".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file:")
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("about:")
        || lower.starts_with("blob:")
        || lower.starts_with("view-source:")
    {
        return Err("blocked_url_scheme".into());
    }
    let (scheme, rest) = split_scheme(trimmed).ok_or_else(|| "invalid_url".to_string())?;
    if scheme != "http" && scheme != "https" {
        return Err("blocked_url_scheme".into());
    }
    if rest.contains('@') {
        return Err("url_userinfo_rejected".into());
    }
    let host = extract_host(rest).ok_or_else(|| "invalid_url".to_string())?;
    if host.is_empty() {
        return Err("invalid_url".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !ip.is_loopback() && !ip.is_unspecified() {
            check_ip(
                ip,
                &UrlPolicy {
                    allow_loopback: true,
                },
            )?;
        }
    }
    Ok(trimmed.to_string())
}

fn split_scheme(raw: &str) -> Option<(String, &str)> {
    let (scheme, rest) = raw.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), rest))
}

fn extract_host(rest: &str) -> Option<String> {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.starts_with('[') {
        let end = authority.find(']')?;
        return Some(authority[1..end].to_string());
    }
    let host = authority.split(':').next().unwrap_or(authority);
    Some(host.trim().trim_end_matches('.').to_ascii_lowercase())
}

fn check_host(host: &str, policy: &UrlPolicy) -> Result<(), String> {
    if host == "localhost" || host.ends_with(".localhost") || host == "localhost.localdomain" {
        return loopback_or_block(policy);
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return check_ip(ip, policy);
    }
    let lookup = format!("{host}:80");
    let addrs = lookup
        .to_socket_addrs()
        .map_err(|_| "dns_resolution_failed".to_string())?;
    let mut saw = false;
    for addr in addrs {
        saw = true;
        check_ip(addr.ip(), policy)?;
    }
    if !saw {
        return Err("dns_resolution_failed".into());
    }
    Ok(())
}

fn loopback_or_block(policy: &UrlPolicy) -> Result<(), String> {
    if policy.allow_loopback {
        Ok(())
    } else {
        Err("localhost_blocked".into())
    }
}

fn check_ip(ip: IpAddr, policy: &UrlPolicy) -> Result<(), String> {
    match ip {
        IpAddr::V4(v4) => check_v4(v4, policy),
        IpAddr::V6(v6) => check_v6(v6, policy),
    }
}

fn check_v4(ip: Ipv4Addr, policy: &UrlPolicy) -> Result<(), String> {
    if ip.is_loopback() || ip.is_unspecified() {
        return loopback_or_block(policy);
    }
    let octets = ip.octets();
    let cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
    if ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || cgnat
        || octets[0] == 169 && octets[1] == 254
        || octets == [169, 254, 169, 254]
    {
        return Err("private_network_blocked".into());
    }
    Ok(())
}

fn check_v6(ip: Ipv6Addr, policy: &UrlPolicy) -> Result<(), String> {
    if ip.is_loopback() || ip.is_unspecified() {
        return loopback_or_block(policy);
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return check_v4(v4, policy);
    }
    let segments = ip.segments();
    let unique_local = (segments[0] & 0xfe00) == 0xfc00;
    let link_local = (segments[0] & 0xffc0) == 0xfe80;
    if unique_local || link_local || ip.is_multicast() {
        return Err("private_network_blocked".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_javascript_urls_are_blocked() {
        let policy = UrlPolicy::production();
        assert_eq!(
            validate_navigation_url("file:///etc/passwd", &policy).unwrap_err(),
            "blocked_url_scheme"
        );
        assert_eq!(
            validate_navigation_url("javascript:alert(1)", &policy).unwrap_err(),
            "blocked_url_scheme"
        );
    }

    #[test]
    fn localhost_is_blocked_by_default() {
        let policy = UrlPolicy::production();
        assert_eq!(
            validate_navigation_url("http://127.0.0.1:8080/", &policy).unwrap_err(),
            "localhost_blocked"
        );
        assert_eq!(
            validate_navigation_url("http://localhost/", &policy).unwrap_err(),
            "localhost_blocked"
        );
    }

    #[test]
    fn private_networks_are_blocked() {
        let policy = UrlPolicy::production();
        assert_eq!(
            validate_navigation_url("http://192.168.1.10/", &policy).unwrap_err(),
            "private_network_blocked"
        );
        assert_eq!(
            validate_navigation_url("http://10.0.0.5/", &policy).unwrap_err(),
            "private_network_blocked"
        );
        assert_eq!(
            validate_navigation_url("http://169.254.169.254/", &policy).unwrap_err(),
            "private_network_blocked"
        );
        assert_eq!(
            validate_navigation_url("http://100.64.0.10/", &policy).unwrap_err(),
            "private_network_blocked"
        );
    }

    #[test]
    fn public_https_ip_is_allowed_without_dns() {
        let policy = UrlPolicy::production();
        assert!(validate_navigation_url("https://1.1.1.1/path", &policy).is_ok());
    }

    #[test]
    fn loopback_can_be_enabled_for_local_tests() {
        let policy = UrlPolicy {
            allow_loopback: true,
        };
        assert!(validate_navigation_url("http://127.0.0.1:9/", &policy).is_ok());
    }
}
