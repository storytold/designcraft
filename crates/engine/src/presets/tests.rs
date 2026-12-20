use serde::{Deserialize, Serialize};

use super::{PresetKind, testing::Travelling, user_name};

/// A kind whose user presets may shadow its built-in `[Default]`, as print's do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Shadowing {
    amount: f64,
}

impl PresetKind for Shadowing {
    const ID: &'static str = "testShadowing";
    const LABEL: &'static str = "Shadowing Presets";
    const BUILTIN_OVERRIDE: bool = true;

    fn builtins() -> Vec<(String, Self)> {
        vec![("[Default]".to_owned(), Shadowing::default())]
    }

    fn summary(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }
}

/// A bracketed name is taken only by a kind that shadows built-ins, and only when it is that
/// kind's own built-in.
#[test]
fn only_a_shadowing_kind_takes_its_own_bracketed_built_in_name() {
    assert!(user_name::<Shadowing>("[Default]").is_ok());
    assert!(user_name::<Shadowing>("[Other]").is_err());
    assert!(user_name::<Travelling>("[Default]").is_err());
}
