use egui::accesskit::Role;
use forge_core::surface::nearest;
use forge_core::ui_drive::{UiError, UiRef, UiRegion, UiTarget};

use super::tree::Tree;

const LAST_REF: u32 = 99_999_999;
const WRAP_HEADROOM: u32 = 1_000_000;
const NEAREST: usize = 3;

#[derive(Debug, Clone, PartialEq)]
struct RefEntry {
    node: u64,
    role: Role,
    label: String,
}

#[derive(Debug, Clone)]
pub struct Refs {
    generation: u64,
    first: u32,
    next: u32,
    entries: Vec<RefEntry>,
}

impl Default for Refs {
    fn default() -> Self {
        Refs::new()
    }
}

impl Refs {
    pub fn new() -> Self {
        Refs {
            generation: 0,
            first: 1,
            next: 1,
            entries: Vec::new(),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn begin(&mut self) -> u64 {
        if self.next > LAST_REF - WRAP_HEADROOM {
            self.next = 1;
        }
        self.generation += 1;
        self.first = self.next;
        self.entries.clear();
        self.generation
    }

    pub fn mint(&mut self, tree: &Tree, node: u64) -> String {
        let role = tree.node(node).map_or(Role::Unknown, |n| n.role());
        self.entries.push(RefEntry {
            node,
            role,
            label: tree.label(node),
        });
        let index = self.next;
        self.next += 1;
        format!("n{index}")
    }

    pub fn ref_for(&self, node: u64) -> Option<String> {
        self.entries
            .iter()
            .position(|entry| entry.node == node)
            .map(|offset| format!("n{}", self.first as usize + offset))
    }

    pub fn resolve(&self, tree: &Tree, target: &UiTarget) -> Result<u64, UiError> {
        match target {
            UiTarget::Ref(reference) => self.resolve_ref(tree, reference),
            UiTarget::Id(id) => tree
                .find_author(id.as_str())
                .ok_or_else(|| not_found(tree, id.as_str(), false)),
            UiTarget::Region(region) => tree
                .find_author(region.as_str())
                .ok_or_else(|| not_found(tree, region.as_str(), true)),
        }
    }

    fn resolve_ref(&self, tree: &Tree, reference: &UiRef) -> Result<u64, UiError> {
        let stale = || UiError::StaleRef {
            reference: reference.to_string(),
        };
        let offset = reference
            .index()
            .checked_sub(self.first)
            .ok_or_else(stale)? as usize;
        let entry = self.entries.get(offset).ok_or_else(stale)?;
        let node = tree.node(entry.node).ok_or_else(stale)?;
        if node.role() != entry.role || tree.label(entry.node) != entry.label {
            return Err(stale());
        }
        Ok(entry.node)
    }
}

fn not_found(tree: &Tree, asked: &str, region: bool) -> UiError {
    let known: Vec<&str> = tree
        .author_ids()
        .into_iter()
        .filter(|id| UiRegion::parse(id).is_some() == region)
        .collect();
    UiError::NotFound {
        target: asked.to_owned(),
        near: nearest(asked, &known, NEAREST)
            .into_iter()
            .map(str::to_owned)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn begin_bumps_generation_and_wraps_before_the_ref_limit() {
        let mut refs = Refs::new();
        assert_eq!(refs.begin(), 1);
        assert_eq!(refs.first, 1);
        refs.next = LAST_REF - 10;
        assert_eq!(refs.begin(), 2);
        assert_eq!(refs.first, 1);
        assert!(refs.entries.is_empty());
    }
}
