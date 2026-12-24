//! Stand-ins for types from other crates in the JSON schema.

/// A point, as `kurbo` writes it.
#[derive(schemars::JsonSchema)]
#[allow(dead_code)]
pub(crate) struct Xy {
    x: f64,
    y: f64,
}
