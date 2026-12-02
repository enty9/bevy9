use std::collections::BTreeMap;

use anyhow::{ensure, Result};
use bevy_ecs::{resource::Resource, world::World};
use serde::Serialize;
use serde_json::Value;

/// Read-only project BRP query. Game state edits go through the editor's undoable commands.
type Query = fn(&World, Option<Value>) -> Result<Value>;

/// JSON Schema numeric keywords used to present a reflected field as a slider.
#[derive(Clone, Debug, Serialize)]
pub struct RangeSchema {
    /// Inspector label.
    pub title: String,
    /// Lowest selectable value.
    pub minimum: f64,
    /// Highest selectable value.
    pub maximum: f64,
    /// Slider increment.
    #[serde(rename = "multipleOf")]
    pub multiple_of: f64,
}

/// Declarative contributions returned by `engine.extensions.list`. The executable
/// handlers live in the host; the webview receives data only.
#[derive(Default, Resource, Serialize)]
pub struct EditorExtensions {
    tabs: BTreeMap<String, Tab>,
    inspectors: BTreeMap<String, BTreeMap<String, RangeSchema>>,
    #[serde(skip)]
    queries: BTreeMap<String, Query>,
}

#[derive(Serialize)]
struct Tab {
    title: String,
    schema: Value,
}

impl EditorExtensions {
    /// Register a `game.*` query without replacing any built-in or another project's handler.
    pub fn query(&mut self, method: &str, query: Query) -> Result<()> {
        ensure!(
            method.starts_with("game.")
                && method.split('.').all(|segment| !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')),
            "invalid project BRP method: {method}"
        );
        ensure!(
            !self.queries.contains_key(method),
            "duplicate project BRP method: {method}"
        );
        self.queries.insert(method.into(), query);
        Ok(())
    }

    /// Add a table tab backed by a parameterless query. Its JSON Schema describes an array
    /// of objects with scalar properties; each property `title` labels a column.
    pub fn tab(&mut self, method: &str, title: &str, schema: Value) -> Result<()> {
        ensure!(
            self.queries.contains_key(method),
            "missing tab query: {method}"
        );
        ensure!(
            !title.trim().is_empty() && !self.tabs.contains_key(method),
            "empty title or duplicate tab: {method}"
        );
        ensure!(
            schema["type"] == "array"
                && schema["items"]["type"] == "object"
                && schema["items"]["properties"]
                    .as_object()
                    .is_some_and(|properties| !properties.is_empty()
                        && properties.values().all(|field| matches!(
                            field["type"].as_str(),
                            Some("string" | "boolean" | "number" | "integer")
                        ) && (field["title"].is_null()
                            || field["title"].is_string()))),
            "expected a table schema with scalar columns for {method}"
        );
        self.tabs.insert(
            method.into(),
            Tab {
                title: title.into(),
                schema,
            },
        );
        Ok(())
    }

    /// Customize one numeric struct field, leaving the remaining fields to `registry.schema`.
    pub fn range(&mut self, component: &str, field: &str, schema: RangeSchema) -> Result<()> {
        ensure!(
            schema.minimum.is_finite()
                && schema.maximum.is_finite()
                && schema.minimum < schema.maximum
                && schema.multiple_of.is_finite()
                && schema.multiple_of > 0.,
            "invalid slider limits for {component}.{field}"
        );
        let fields = self.inspectors.entry(component.into()).or_default();
        ensure!(
            !fields.contains_key(field),
            "duplicate widget for {component}.{field}"
        );
        fields.insert(field.into(), schema);
        Ok(())
    }

    /// Iterate over the declarations when assembling Bevy's remote plugin.
    pub fn queries(&self) -> impl Iterator<Item = (&str, Query)> {
        self.queries
            .iter()
            .map(|(name, query)| (name.as_str(), *query))
    }
}
