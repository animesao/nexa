//! The resolved dependency graph.

use std::collections::BTreeMap;

use semver::Version;
use serde::{Deserialize, Serialize};

/// One node in a resolved graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedNode {
    /// Package id.
    pub id: String,
    /// Version chosen.
    pub version: Version,
    /// Repository-relative path to the manifest.
    pub manifest_path: String,
    /// Repository id.
    pub repository: String,
    /// Channel.
    pub channel: String,
    /// Dependencies, in declaration order.
    pub dependencies: Vec<String>,
    /// Whether the node was requested explicitly (roots are always kept).
    pub requested: bool,
}

/// A resolved graph: nodes plus the order in which they must be applied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolutionGraph {
    nodes: BTreeMap<String, ResolvedNode>,
    order: Vec<String>,
}

impl ResolutionGraph {
    /// Insert a node and record it in the application order.
    pub fn insert(&mut self, node: ResolvedNode) {
        if !self.nodes.contains_key(&node.id) {
            self.order.push(node.id.clone());
        }
        self.nodes.insert(node.id.clone(), node);
    }

    /// Whether the graph contains a package.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.nodes.contains_key(id)
    }

    /// Look up a node.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ResolvedNode> {
        self.nodes.get(id)
    }

    /// Nodes in application order (dependencies before dependants).
    #[must_use]
    pub fn order(&self) -> &[String] {
        &self.order
    }

    /// All nodes sorted by id.
    #[must_use]
    pub fn nodes(&self) -> Vec<&ResolvedNode> {
        self.nodes.values().collect()
    }

    /// Number of nodes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the graph is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Whether a node was resolved.
    #[must_use]
    pub fn version_of(&self, id: &str) -> Option<&Version> {
        self.nodes.get(id).map(|node| &node.version)
    }
}
