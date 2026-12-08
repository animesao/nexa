//! `nexa deps tree` - show the runtime dependency graph a plan would create.

use anyhow::Result;
use nexa_resolver::{InstalledState, Request, Resolver};
use serde::Serialize;

use crate::context::Context;
use crate::output::{self, Format};

/// One node of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node {
    /// Package id.
    pub id: String,
    /// Version that would be chosen.
    pub version: String,
    /// Dependencies, recursively.
    pub dependencies: Vec<Node>,
}

/// Run the command.
///
/// # Errors
/// Resolution errors, missing registry.
pub fn run(ctx: &Context, id: &str, format: Format) -> Result<()> {
    let registry = ctx.registry()?;
    let resolver = Resolver::new(
        registry,
        ctx.config().channel,
        ctx.system(),
        ctx.config().allow_channel_fallback,
    );
    let plan = resolver.plan(&[Request::new(id)], &InstalledState::default())?;

    // Rebuild the tree from the plan's nodes: each node lists its runtime dependencies, which is
    // exactly the tree to print, and the requested package is the tree's root even when it has
    // no dependencies at all.
    let mut nodes: std::collections::BTreeMap<String, (String, Vec<String>)> =
        std::collections::BTreeMap::new();
    for step in &plan.steps {
        let nexa_resolver::Step::Change(change) = step;
        if let nexa_resolver::SystemChange::Install { node, .. } = change {
            nodes.insert(
                node.id.clone(),
                (node.version.to_string(), node.dependencies.clone()),
            );
        }
    }
    let graph = Graph { nodes: &nodes };
    let tree = graph.node(id).ok_or_else(|| {
        anyhow::anyhow!("`{id}` is not part of the plan for this system; nothing to show")
    })?;

    if format.is_json() {
        return output::json(&tree);
    }
    if tree.dependencies.is_empty() {
        output::note(format!("`{id}` has no runtime dependencies"));
    }
    print_tree(&tree, 0);
    Ok(())
}

struct Graph<'a> {
    nodes: &'a std::collections::BTreeMap<String, (String, Vec<String>)>,
}

impl Graph<'_> {
    fn node(&self, id: &str) -> Option<Node> {
        let (version, dependencies) = self.nodes.get(id)?;
        Some(Node {
            id: id.to_string(),
            version: version.clone(),
            dependencies: dependencies
                .iter()
                .filter_map(|dependency| self.node(dependency))
                .collect(),
        })
    }
}

fn print_tree(node: &Node, depth: usize) {
    output::line(format!(
        "{}{} {}",
        "  ".repeat(depth),
        node.id,
        node.version
    ));
    for dependency in &node.dependencies {
        print_tree(dependency, depth + 1);
    }
}
