//! A preset kind that travels, with none of a shipped kind's rules about names, number or use, for
//! tests of embedding. Registered in [`super::kinds`] only in test builds (`cfg(test)` or the
//! `testing` feature).

use serde::{Deserialize, Serialize};

use super::PresetKind;

/// The settings of the test kind ([`Travelling::ID`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Travelling {
    pub amount: f64,
    pub label: String,
}

impl PresetKind for Travelling {
    const ID: &'static str = "testTravelling";
    const LABEL: &'static str = "Test Presets";
    const MAX_USER: usize = 20;
    const TRAVELS: bool = true;

    fn builtins() -> Vec<(String, Self)> {
        vec![("Standard".to_owned(), Travelling { amount: 1.0, label: String::new() })]
    }

    fn check(&mut self) -> std::result::Result<(), String> {
        if self.amount.is_finite() { Ok(()) } else { Err("`amount` is not a number".into()) }
    }

    fn summary(&self) -> Vec<(&'static str, String)> {
        vec![("Amount", self.amount.to_string())]
    }
}
