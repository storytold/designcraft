//! The attributes a cell or table style can set, by the names commands report.

use serde::{Deserialize, Serialize};

/// A cell style attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CellAttr {
    Fill,
    FillTint,
    InsetTop,
    InsetLeft,
    InsetBottom,
    InsetRight,
    Vj,
    FirstBaseline,
    FirstBaselineMin,
    StrokeTop,
    StrokeLeft,
    StrokeBottom,
    StrokeRight,
    ParagraphStyle,
}

impl CellAttr {
    pub const ALL: [CellAttr; 14] = [
        CellAttr::Fill,
        CellAttr::FillTint,
        CellAttr::InsetTop,
        CellAttr::InsetLeft,
        CellAttr::InsetBottom,
        CellAttr::InsetRight,
        CellAttr::Vj,
        CellAttr::FirstBaseline,
        CellAttr::FirstBaselineMin,
        CellAttr::StrokeTop,
        CellAttr::StrokeLeft,
        CellAttr::StrokeBottom,
        CellAttr::StrokeRight,
        CellAttr::ParagraphStyle,
    ];

    /// The JSON name.
    pub fn name(self) -> &'static str {
        match self {
            CellAttr::Fill => "fill",
            CellAttr::FillTint => "fillTint",
            CellAttr::InsetTop => "insetTop",
            CellAttr::InsetLeft => "insetLeft",
            CellAttr::InsetBottom => "insetBottom",
            CellAttr::InsetRight => "insetRight",
            CellAttr::Vj => "vj",
            CellAttr::FirstBaseline => "firstBaseline",
            CellAttr::FirstBaselineMin => "firstBaselineMin",
            CellAttr::StrokeTop => "strokeTop",
            CellAttr::StrokeLeft => "strokeLeft",
            CellAttr::StrokeBottom => "strokeBottom",
            CellAttr::StrokeRight => "strokeRight",
            CellAttr::ParagraphStyle => "paragraphStyle",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == s)
    }
}

/// A table style attribute (the table options a table style sets).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TableAttr {
    BorderTop,
    BorderLeft,
    BorderBottom,
    BorderRight,
    RowFills,
    ColumnFills,
    RowStrokes,
    ColumnStrokes,
    SpaceBefore,
    SpaceAfter,
}

impl TableAttr {
    pub const ALL: [TableAttr; 10] = [
        TableAttr::BorderTop,
        TableAttr::BorderLeft,
        TableAttr::BorderBottom,
        TableAttr::BorderRight,
        TableAttr::RowFills,
        TableAttr::ColumnFills,
        TableAttr::RowStrokes,
        TableAttr::ColumnStrokes,
        TableAttr::SpaceBefore,
        TableAttr::SpaceAfter,
    ];

    /// The JSON name.
    pub fn name(self) -> &'static str {
        match self {
            TableAttr::BorderTop => "borderTop",
            TableAttr::BorderLeft => "borderLeft",
            TableAttr::BorderBottom => "borderBottom",
            TableAttr::BorderRight => "borderRight",
            TableAttr::RowFills => "rowFills",
            TableAttr::ColumnFills => "columnFills",
            TableAttr::RowStrokes => "rowStrokes",
            TableAttr::ColumnStrokes => "columnStrokes",
            TableAttr::SpaceBefore => "spaceBefore",
            TableAttr::SpaceAfter => "spaceAfter",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == s)
    }
}
