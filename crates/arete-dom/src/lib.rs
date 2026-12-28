//! Arete DOM: an arena-backed document tree owned by the Arete engine.
//!
//! This is not a general-purpose DOM implementation yet. It provides the
//! node model, tree mutation, attribute access and traversal needed by the
//! parser, style system, script bridge and layout engine.

/// Identifier of a node within a [`Document`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub usize);

#[derive(Debug, Clone)]
pub struct ElementData {
    pub name: String,
    pub attrs: Vec<(String, String)>,
}

impl ElementData {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }
}

#[derive(Debug, Clone)]
pub enum NodeData {
    Document,
    Element(ElementData),
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
}

impl Node {
    pub fn is_element(&self) -> bool {
        matches!(self.data, NodeData::Element(_))
    }

    pub fn is_text(&self) -> bool {
        matches!(self.data, NodeData::Text(_))
    }
}

/// Arena-backed document tree. Node ids are stable for the lifetime of the
/// document; nodes are never removed in this milestone (parser output only).
#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    root: NodeId,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut doc = Self {
            nodes: Vec::with_capacity(64),
            root: NodeId(0),
        };
        doc.nodes.push(Node {
            data: NodeData::Document,
            parent: None,
            children: Vec::new(),
        });
        doc
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn create_element(&mut self, name: &str) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            data: NodeData::Element(ElementData {
                name: name.to_ascii_lowercase(),
                attrs: Vec::new(),
            }),
            parent: None,
            children: Vec::new(),
        });
        id
    }

    pub fn create_element_with_attrs(
        &mut self,
        name: &str,
        attrs: Vec<(String, String)>,
    ) -> NodeId {
        let id = self.create_element(name);
        if let NodeData::Element(el) = &mut self.nodes[id.0].data {
            el.attrs = attrs;
        }
        id
    }

    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            data: NodeData::Text(text.into()),
            parent: None,
            children: Vec::new(),
        });
        id
    }

    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(Node {
            data: NodeData::Comment(text.into()),
            parent: None,
            children: Vec::new(),
        });
        id
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        debug_assert!(parent.0 < self.nodes.len());
        debug_assert!(child.0 < self.nodes.len());
        debug_assert_ne!(parent, child);
        if let Some(prev_parent) = self.nodes[child.0].parent {
            self.nodes[prev_parent.0].children.retain(|c| *c != child);
        }
        self.nodes[child.0].parent = Some(parent);
        self.nodes[parent.0].children.push(child);
    }

    /// Insert `child` into `parent` before `reference` (or append when the
    /// reference is absent or no longer a child). The child is detached from
    /// any previous parent first, matching the DOM insertion steps.
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, reference: Option<NodeId>) {
        debug_assert!(parent.0 < self.nodes.len());
        debug_assert!(child.0 < self.nodes.len());
        debug_assert_ne!(parent, child);
        if let Some(prev_parent) = self.nodes[child.0].parent {
            self.nodes[prev_parent.0].children.retain(|c| *c != child);
        }
        self.nodes[child.0].parent = Some(parent);
        let position =
            reference.and_then(|r| self.nodes[parent.0].children.iter().position(|c| *c == r));
        match position {
            Some(index) => self.nodes[parent.0].children.insert(index, child),
            None => self.nodes[parent.0].children.push(child),
        }
    }

    /// Detach `child` from `parent`. Returns whether it was a child.
    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        let children = &mut self.nodes[parent.0].children;
        let Some(index) = children.iter().position(|c| *c == child) else {
            return false;
        };
        children.remove(index);
        self.nodes[child.0].parent = None;
        true
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0]
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.0].parent
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[id.0].children
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes[id.0].data {
            NodeData::Element(el) => Some(el),
            _ => None,
        }
    }

    pub fn element_name(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(|el| el.name.as_str())
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.element(id).and_then(|el| el.attr(name))
    }

    /// Set an attribute, replacing any existing value.
    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        if let NodeData::Element(el) = &mut self.nodes[id.0].data {
            if let Some(existing) = el.attrs.iter_mut().find(|(k, _)| k == name) {
                existing.1 = value.to_string();
            } else {
                el.attrs.push((name.to_string(), value.to_string()));
            }
        }
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        if let NodeData::Element(el) = &mut self.nodes[id.0].data {
            el.attrs.retain(|(key, _)| key != name);
        }
    }

    pub fn detach_children(&mut self, id: NodeId) {
        for child in std::mem::take(&mut self.nodes[id.0].children) {
            self.nodes[child.0].parent = None;
        }
    }

    pub fn set_text_content(&mut self, id: NodeId, value: &str) {
        if let [child] = self.children(id) {
            let child = *child;
            if let NodeData::Text(text) = &mut self.node_mut(child).data {
                value.clone_into(text);
                return;
            }
        }
        for child in std::mem::take(&mut self.node_mut(id).children) {
            self.node_mut(child).parent = None;
        }
        let text = self.create_text(value);
        self.append_child(id, text);
    }

    /// Add attributes that are not present yet. Used when a start tag repeats an
    /// already-implied element (`html`, `head`, `body`); the first value wins,
    /// matching the HTML tree-construction rules.
    pub fn merge_attrs(&mut self, id: NodeId, attrs: &[(String, String)]) {
        if let NodeData::Element(el) = &mut self.nodes[id.0].data {
            for (name, value) in attrs {
                if !el.attrs.iter().any(|(k, _)| k == name) {
                    el.attrs.push((name.clone(), value.clone()));
                }
            }
        }
    }

    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id.0].data {
            NodeData::Text(t) => Some(t.as_str()),
            _ => None,
        }
    }

    /// Concatenated text content of a subtree, in document order.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id.0].data {
            NodeData::Text(t) => out.push_str(t),
            NodeData::Element(_) | NodeData::Document => {
                for &child in &self.nodes[id.0].children {
                    self.collect_text(child, out);
                }
            }
            NodeData::Comment(_) => {}
        }
    }

    pub fn get_element_by_id(&self, id: &str) -> Option<NodeId> {
        self.find(|node| match &node.data {
            NodeData::Element(el) => el.attr("id") == Some(id),
            _ => false,
        })
    }

    pub fn find_first_element(&self, name: &str) -> Option<NodeId> {
        self.find(|node| match &node.data {
            NodeData::Element(el) => el.name == name,
            _ => false,
        })
    }

    /// Depth-first search in document order.
    pub fn find(&self, mut predicate: impl FnMut(&Node) -> bool) -> Option<NodeId> {
        fn walk(
            doc: &Document,
            id: NodeId,
            predicate: &mut impl FnMut(&Node) -> bool,
        ) -> Option<NodeId> {
            if predicate(&doc.nodes[id.0]) {
                return Some(id);
            }
            for &child in &doc.nodes[id.0].children {
                if let Some(found) = walk(doc, child, predicate) {
                    return Some(found);
                }
            }
            None
        }
        walk(self, self.root, &mut predicate)
    }

    /// Pre-order traversal of a subtree (excluding `id` itself).
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        fn walk(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
            for &child in &doc.nodes[id.0].children {
                out.push(child);
                walk(doc, child, out);
            }
        }
        walk(self, id, &mut out);
        out
    }

    /// Ancestors from parent upwards.
    pub fn ancestors(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut cur = self.nodes[id.0].parent;
        while let Some(a) = cur {
            out.push(a);
            cur = self.nodes[a.0].parent;
        }
        out
    }

    /// The `<title>` text of the document, if present.
    pub fn title(&self) -> Option<String> {
        let title = self.find_first_element("title")?;
        let text = self.text_content(title);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_and_query() {
        let mut doc = Document::new();
        let html = doc.create_element("html");
        let body = doc.create_element("body");
        let p = doc.create_element_with_attrs(
            "p",
            vec![
                ("id".into(), "intro".into()),
                ("class".into(), "a b".into()),
            ],
        );
        let text = doc.create_text("hello");
        doc.append_child(doc.root(), html);
        doc.append_child(html, body);
        doc.append_child(body, p);
        doc.append_child(p, text);

        assert_eq!(doc.get_element_by_id("intro"), Some(p));
        assert_eq!(doc.text_content(body), "hello");
        assert_eq!(doc.attr(p, "class"), Some("a b"));
        let classes: Vec<_> = doc.element(p).unwrap().classes().collect();
        assert_eq!(classes, vec!["a", "b"]);
        assert_eq!(doc.descendants(doc.root()).len(), 4);
        assert_eq!(doc.ancestors(text), vec![p, body, html, doc.root()]);
    }

    #[test]
    fn reparenting_moves_node() {
        let mut doc = Document::new();
        let a = doc.create_element("a");
        let b = doc.create_element("b");
        let t = doc.create_text("x");
        doc.append_child(a, t);
        doc.append_child(b, t);
        assert!(doc.children(a).is_empty());
        assert_eq!(doc.children(b), &[t]);
    }
}
