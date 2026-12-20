use clap::ValueEnum;
use k8s_openapi::api::core::v1::Node;
use std::{
    collections::HashSet,
    fmt,
    sync::{Mutex, PoisonError},
};

/// The node address used as a balancer target, named as in a node's `status.addresses`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, ValueEnum)]
pub enum AddressType {
    /// The address a cloud controller sets for traffic from outside the cluster.
    #[default]
    #[value(name = "ExternalIP")]
    ExternalIP,
    /// The address the kubelet reports: on a server with one public address, that address.
    #[value(name = "InternalIP")]
    InternalIP,
}

impl AddressType {
    /// The target type for a balancer: `InternalIP` in a network, else the configured one.
    #[must_use]
    pub const fn choose(configured: Self, networked: bool) -> Self {
        if networked {
            Self::InternalIP
        } else {
            configured
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExternalIP => "ExternalIP",
            Self::InternalIP => "InternalIP",
        }
    }
}

impl fmt::Display for AddressType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The addresses of the type in the status of the node.
#[must_use]
pub fn find_addresses(node: &Node, address_type: AddressType) -> Vec<&str> {
    node.status
        .iter()
        .flat_map(|status| status.addresses.iter().flatten())
        .filter(|address| address.type_ == address_type.as_str())
        .map(|address| address.address.as_str())
        .collect()
}

/// Nodes last seen without an address of the target type,
/// so that each is reported once, not on every reconcile of every service.
#[derive(Default)]
pub struct MissingAddresses {
    nodes: Mutex<HashSet<(String, AddressType)>>,
}

impl MissingAddresses {
    /// Record whether the node has an address of the type.
    /// True when it has none, and had one or was not recorded the last time.
    pub fn record(&self, node: &str, address_type: AddressType, found: bool) -> bool {
        let mut nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (node.to_string(), address_type);
        if found {
            nodes.remove(&key);
            false
        } else {
            nodes.insert(key)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AddressType, MissingAddresses, find_addresses};
    use k8s_openapi::api::core::v1::{Node, NodeAddress, NodeStatus};

    fn node(addresses: &[(&str, &str)]) -> Node {
        Node {
            status: Some(NodeStatus {
                addresses: Some(
                    addresses
                        .iter()
                        .map(|(type_, address)| NodeAddress {
                            type_: (*type_).to_string(),
                            address: (*address).to_string(),
                        })
                        .collect(),
                ),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_balancer_without_a_network_targets_the_configured_type() {
        for configured in [AddressType::ExternalIP, AddressType::InternalIP] {
            assert_eq!(AddressType::choose(configured, false), configured);
        }
    }

    #[test]
    fn a_balancer_in_a_network_always_targets_the_internal_ip() {
        for configured in [AddressType::ExternalIP, AddressType::InternalIP] {
            assert_eq!(
                AddressType::choose(configured, true),
                AddressType::InternalIP
            );
        }
    }

    #[test]
    fn only_addresses_of_the_type_are_found() {
        let node = node(&[
            ("Hostname", "node-1"),
            ("InternalIP", "10.0.0.1"),
            ("ExternalIP", "203.0.113.1"),
            ("ExternalIP", "2001:db8::1"),
        ]);
        assert_eq!(
            find_addresses(&node, AddressType::ExternalIP),
            ["203.0.113.1", "2001:db8::1"]
        );
        assert_eq!(find_addresses(&node, AddressType::InternalIP), ["10.0.0.1"]);
    }

    // A cloud controller may remove an ExternalIP
    // that equals the InternalIP, leaving only the InternalIP.
    #[test]
    fn a_node_without_the_type_has_no_address_to_target() {
        let node = node(&[("InternalIP", "203.0.113.1")]);
        let empty: [&str; 0] = [];
        assert_eq!(find_addresses(&node, AddressType::ExternalIP), empty);
        assert_eq!(
            find_addresses(&Node::default(), AddressType::InternalIP),
            empty
        );
    }

    #[test]
    fn a_missing_address_is_reported_once_until_the_node_has_one_again() {
        let missing = MissingAddresses::default();
        assert!(missing.record("node-1", AddressType::ExternalIP, false));
        assert!(!missing.record("node-1", AddressType::ExternalIP, false));
        assert!(!missing.record("node-1", AddressType::ExternalIP, true));
        assert!(missing.record("node-1", AddressType::ExternalIP, false));
    }

    // One node can be the target of balancers with and without a network
    // by different types, and a node with only one of them must not be reported on every pass.
    #[test]
    fn each_node_and_type_is_reported_on_its_own() {
        let missing = MissingAddresses::default();
        assert!(missing.record("node-1", AddressType::ExternalIP, false));
        assert!(!missing.record("node-1", AddressType::InternalIP, true));
        assert!(!missing.record("node-1", AddressType::ExternalIP, false));
        assert!(missing.record("node-2", AddressType::ExternalIP, false));
        assert!(missing.record("node-1", AddressType::InternalIP, false));
    }

    #[test]
    fn the_names_match_the_node_address_types() {
        assert_eq!(AddressType::ExternalIP.to_string(), "ExternalIP");
        assert_eq!(AddressType::InternalIP.to_string(), "InternalIP");
        assert_eq!(AddressType::default(), AddressType::ExternalIP);
    }
}
