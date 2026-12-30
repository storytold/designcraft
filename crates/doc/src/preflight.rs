//! What a document keeps of its preflight: whether it is checked while it is edited, and the name
//! of the profile chosen for it. The profiles themselves are presets
//! (`designcraft_engine::preflight_profile`); one kept in the document is in [`crate::presets`].

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreflightState {
    /// The document's own switch; `None` follows the application's when the document opens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    /// The chosen profile's name; `None` is the working profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

impl PreflightState {
    pub fn is_empty(&self) -> bool {
        *self == PreflightState::default()
    }
}

/// The state without what can't be read: how a document is checked never keeps it from opening.
pub(crate) fn readable<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PreflightState, D::Error> {
    Ok(readable_fields(serde_json::Value::deserialize(d)?))
}

/// `value` as a `T`, each field that can't be read (a newer version wrote it) at its default. `T`
/// takes missing fields.
pub fn readable_fields<T: serde::de::DeserializeOwned + Default>(value: serde_json::Value) -> T {
    if let Ok(read) = serde_json::from_value(value.clone()) {
        return read;
    }
    let mut kept = serde_json::Map::new();
    for (key, field) in value.as_object().into_iter().flatten() {
        let alone = serde_json::Map::from_iter([(key.clone(), field.clone())]);
        if serde_json::from_value::<T>(alone.into()).is_ok() {
            kept.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(kept.into()).unwrap_or_default()
}
