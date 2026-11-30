//! Network bridge: user-mode NAT with ADB and game port forwards.

use engine2_core::config::{InstanceConfig, Protocol};

/// Build the `-netdev user,...` argument: ADB forward plus user-configured
/// game matchmaking ports.
pub fn netdev_arg(cfg: &InstanceConfig) -> String {
    let mut s = format!(
        "user,id=n0,hostfwd=tcp:127.0.0.1:{}-:{}",
        cfg.adb_port,
        crate::adb::GUEST_ADB_PORT
    );
    for (host, proto, guest) in &cfg.port_forwards {
        s.push_str(&format!(
            ",hostfwd={}:127.0.0.1:{}-:{}",
            proto.as_str(),
            host,
            guest
        ));
    }
    s
}

/// Common game networking ports worth exposing (Free Fire / PUBG class).
pub fn common_game_ports() -> Vec<(u16, Protocol, u16)> {
    vec![
        (10000, Protocol::Udp, 10000),
        (10001, Protocol::Udp, 10001),
        (27015, Protocol::Udp, 27015),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine2_core::config::InstanceConfig;

    #[test]
    fn adb_forward_always_present() {
        let cfg = InstanceConfig::new_default("t");
        let arg = netdev_arg(&cfg);
        assert!(arg.contains("user,id=n0"));
        assert!(arg.contains("hostfwd=tcp:127.0.0.1:5555-:5555"));
    }
}
