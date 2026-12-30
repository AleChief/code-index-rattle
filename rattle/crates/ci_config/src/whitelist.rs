//! С каких адресов принимаются запросы: сама машина и машины из `serve.toml`.

use crate::serve::ServeConfig;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub fn build(config: &ServeConfig) -> Vec<IpAddr> {
    let mut out = vec![
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1)),
    ];
    add(&mut out, config.me.ip.as_str());
    for entry in &config.paths {
        add(&mut out, entry.ip.as_str());
    }
    out
}

fn add(list: &mut Vec<IpAddr>, text: &str) {
    if let Ok(address) = text.parse::<IpAddr>() {
        if !list.contains(&address) {
            list.push(address);
        }
    }
}

/// `::ffff:127.0.0.1` — тот же адрес, что `127.0.0.1`.
pub fn normalize(address: IpAddr) -> IpAddr {
    if let IpAddr::V6(six) = address {
        if let Some(four) = six.to_ipv4_mapped() {
            return IpAddr::V4(four);
        }
    }
    address
}

pub fn is_allowed(list: &[IpAddr], peer: IpAddr) -> bool {
    list.contains(&normalize(peer))
}

/// Тело ответа 403 для чужого адреса.
pub fn refusal(peer: IpAddr) -> String {
    format!(
        "{{\"error\":\"forbidden\",\"peer\":\"{}\"}}",
        normalize(peer)
    )
}
