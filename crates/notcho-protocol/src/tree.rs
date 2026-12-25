//! The render tree (spec §10.1) and the rules a plugin's tree must meet before the core forwards it
//! (§10.2). Validation is the trust boundary: a tree that passes is safe to hand to a renderer.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::component::{Component, HandlerId};

const MENU_ITEM_OUTSIDE: &str = "a `MenuItem` goes only in a `Menu`";

/// Most nodes a tree may have.
pub const MAX_NODES: usize = 2000;
/// Most levels a tree may have; the root is level 1.
pub const MAX_DEPTH: usize = 32;
/// Longest string a prop may hold, in UTF-8 bytes.
pub const MAX_STRING_BYTES: usize = 4096;
/// Longest tree text, in bytes.
pub const MAX_TREE_BYTES: usize = 262_144;

/// Where a tree is shown (§9).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ts_rs::TS, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum Slot {
    CompactLeading,
    CompactTrailing,
    Expanded,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Self::CompactLeading, Self::CompactTrailing, Self::Expanded];

    /// The name a plugin uses, which also starts every error path.
    pub fn name(self) -> &'static str {
        match self {
            Self::CompactLeading => "compactLeading",
            Self::CompactTrailing => "compactTrailing",
            Self::Expanded => "expanded",
        }
    }
}

/// Dev mode is strict where production recovers (duplicate keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dev,
    Production,
}

/// A validated node. It serializes to the §10.1 shape a plugin sends, leaving out what is empty.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS, schemars::JsonSchema)]
pub struct Node {
    #[serde(flatten)]
    pub component: Component,
    /// `None` when absent, or in production when it repeated a sibling's key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional = nullable)]
    pub handlers: BTreeMap<String, HandlerId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional = nullable)]
    pub children: Vec<Node>,
}

/// A tree that passed, and what was dropped from it on the way.
#[derive(Debug, Clone, PartialEq)]
pub struct Validated {
    /// `None` for an empty tree.
    pub root: Option<Node>,
    pub warnings: Vec<String>,
}

/// Why a tree was rejected: the node path (`expanded > Stack[0] > Button[2]`) and, when one is to
/// blame, the prop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeError {
    pub path: String,
    pub prop: Option<String>,
    pub message: String,
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.prop {
            Some(prop) => write!(f, "{}.{prop}: {}", self.path, self.message),
            None => write!(f, "{}: {}", self.path, self.message),
        }
    }
}

impl std::error::Error for TreeError {}

pub(crate) fn error(path: impl Into<String>, message: impl Into<String>) -> TreeError {
    TreeError {
        path: path.into(),
        prop: None,
        message: message.into(),
    }
}

/// Validate the JSON text of the tree a plugin rendered into `slot`.
pub fn validate(slot: Slot, json: &str, mode: Mode) -> Result<Validated, TreeError> {
    if json.len() > MAX_TREE_BYTES {
        return Err(error(
            slot.name(),
            format!(
                "the tree is {} bytes, over the {MAX_TREE_BYTES} bytes allowed",
                json.len()
            ),
        ));
    }
    // serde_json refuses NaN, Infinity and numbers too big for f64 (1e400).
    let value: Value = serde_json::from_str(json)
        .map_err(|e| error(slot.name(), format!("not valid JSON: {e}")))?;
    validate_value(slot, value, mode)
}

/// Validate a tree already parsed from JSON; the caller enforces the size limit on the text.
pub(crate) fn validate_value(slot: Slot, value: Value, mode: Mode) -> Result<Validated, TreeError> {
    let mut walk = Walk {
        slot,
        mode,
        nodes: 0,
        warnings: Vec::new(),
    };
    let root = match value {
        Value::Null => None,
        node => walk.node(node, slot.name(), 0, 1)?,
    };
    if let Some(node) = &root
        && node.component.name() == "MenuItem"
    {
        return Err(error(
            format!("{} > MenuItem[0]", slot.name()),
            MENU_ITEM_OUTSIDE,
        ));
    }
    Ok(Validated {
        root,
        warnings: walk.warnings,
    })
}

struct Walk {
    slot: Slot,
    mode: Mode,
    nodes: usize,
    warnings: Vec<String>,
}

impl Walk {
    /// Validate the node at `index` under `parent`; `None` when it is dropped.
    fn node(
        &mut self,
        value: Value,
        parent: &str,
        index: usize,
        depth: usize,
    ) -> Result<Option<Node>, TreeError> {
        let Value::Object(mut fields) = value else {
            return Err(error(
                format!("{parent} > [{index}]"),
                "a node must be an object",
            ));
        };
        let Some(Value::String(kind)) = fields.remove("type") else {
            return Err(error(
                format!("{parent} > [{index}]"),
                "a node needs a `type` string",
            ));
        };
        let path = format!("{parent} > {kind}[{index}]");
        if !Component::NAMES.contains(&kind.as_str()) {
            // From a newer SDK: drop it, and its children with it.
            self.warnings
                .push(format!("{path}: unknown component `{kind}` dropped"));
            return Ok(None);
        }
        if depth > MAX_DEPTH {
            return Err(error(
                path,
                format!("the tree is more than {MAX_DEPTH} levels deep"),
            ));
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(error(
                path,
                format!("the tree has more than {MAX_NODES} nodes"),
            ));
        }
        if self.slot != Slot::Expanded && Component::is_expanded_only(&kind) {
            return Err(error(
                path,
                format!("`{kind}` is only allowed in the expanded slot"),
            ));
        }

        let key = match fields.remove("key") {
            None => None,
            Some(Value::String(key)) => Some(key),
            Some(_) => return Err(error(path, "`key` must be a string")),
        };
        let component = self.component(&kind, fields.remove("props"), &path)?;
        let handlers = self.handlers(&kind, fields.remove("handlers"), &path)?;
        let children = match fields.remove("children") {
            None => Vec::new(),
            Some(Value::Array(children))
                if !children.is_empty() && !Component::takes_children(&kind) =>
            {
                return Err(error(path, format!("`{kind}` takes no children")));
            }
            Some(Value::Array(children)) => self.children(children, &path, depth)?,
            Some(_) => return Err(error(path, "`children` must be an array")),
        };
        // A `Menu` holds only `MenuItem`s, so a submenu rejects; a `MenuItem` is only in a `Menu`.
        let menu = kind == "Menu";
        if let Some((index, _)) = children
            .iter()
            .enumerate()
            .find(|(_, child)| (child.component.name() == "MenuItem") != menu)
        {
            return Err(if menu {
                error(path, "`Menu` takes only `MenuItem` children")
            } else {
                error(format!("{path} > MenuItem[{index}]"), MENU_ITEM_OUTSIDE)
            });
        }
        for field in fields.keys() {
            self.warnings
                .push(format!("{path}: unknown field `{field}` dropped"));
        }
        Ok(Some(Node {
            component,
            key,
            handlers,
            children,
        }))
    }

    fn component(
        &mut self,
        kind: &str,
        props: Option<Value>,
        path: &str,
    ) -> Result<Component, TreeError> {
        let props = props.unwrap_or_else(|| Value::Object(Map::new()));
        if let Value::Object(map) = &props
            && let Some(prop) = map.iter().find_map(|(name, v)| too_long(v).then_some(name))
        {
            return Err(TreeError {
                path: path.into(),
                prop: Some(prop.clone()),
                message: format!("a string is over {MAX_STRING_BYTES} bytes"),
            });
        }
        let parsed = Component::parse(kind, props).map_err(|e| TreeError {
            path: path.into(),
            prop: e.prop,
            message: e.message,
        })?;
        for prop in parsed.unknown_props {
            self.warnings
                .push(format!("{path}.{prop}: unknown prop dropped"));
        }
        Ok(parsed.component)
    }

    fn handlers(
        &mut self,
        kind: &str,
        handlers: Option<Value>,
        path: &str,
    ) -> Result<BTreeMap<String, HandlerId>, TreeError> {
        let handlers = match handlers {
            None => Map::new(),
            Some(Value::Object(handlers)) => handlers,
            Some(_) => return Err(error(path, "`handlers` must be an object")),
        };
        let allowed = Component::handler_names(kind);
        if allowed.is_empty() && !handlers.is_empty() {
            return Err(error(path, format!("`{kind}` takes no handlers")));
        }
        let mut valid = BTreeMap::new();
        for (name, id) in handlers {
            if !allowed.contains(&name.as_str()) {
                self.warnings
                    .push(format!("{path}: unknown handler `{name}` dropped"));
                continue;
            }
            let id = match id {
                Value::String(id) => HandlerId::try_from(id),
                _ => Err("a handler id must be a string".into()),
            }
            .map_err(|message| error(path, format!("handler `{name}`: {message}")))?;
            valid.insert(name, id);
        }
        Ok(valid)
    }

    fn children(
        &mut self,
        children: Vec<Value>,
        path: &str,
        depth: usize,
    ) -> Result<Vec<Node>, TreeError> {
        let mut kept = Vec::new();
        let mut keys = HashSet::new();
        for (index, child) in children.into_iter().enumerate() {
            let Some(mut node) = self.node(child, path, index, depth + 1)? else {
                continue;
            };
            if let Some(key) = node.key.clone()
                && !keys.insert(key.clone())
            {
                let at = format!("{path} > {}[{index}]", node.component.name());
                match self.mode {
                    Mode::Dev => return Err(error(at, format!("duplicate key `{key}`"))),
                    Mode::Production => {
                        self.warnings
                            .push(format!("{at}: duplicate key `{key}`, index used"));
                        node.key = None;
                    }
                }
            }
            kept.push(node);
        }
        Ok(kept)
    }
}

/// Whether `value` holds a string longer than `MAX_STRING_BYTES`, at any depth.
fn too_long(value: &Value) -> bool {
    match value {
        Value::String(s) => s.len() > MAX_STRING_BYTES,
        Value::Array(items) => items.iter().any(too_long),
        Value::Object(map) => map.values().any(too_long),
        _ => false,
    }
}
