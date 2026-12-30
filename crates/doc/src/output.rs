//! Output settings in stored form: the parameters of `file.exportPdf` and `file.print` that a
//! document or a preset keeps. The engine decides which keys are stored and validates them.

use serde::{Deserialize, Serialize};

/// Output settings as `file.exportPdf` / `file.print` take them, limited to the keys a preset or document keeps.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutputParams(pub serde_json::Map<String, serde_json::Value>);

impl OutputParams {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The command a set of output settings is for. The ids are `pdfExport` and `print`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputKind {
    PdfExport,
    Print,
}

impl OutputKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::PdfExport => "pdfExport",
            Self::Print => "print",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "pdfExport" => Some(Self::PdfExport),
            "print" => Some(Self::Print),
            _ => None,
        }
    }
}

/// PDF export settings: one type per kind, so a preset store can hold each kind as its own type.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PdfExportOutput(pub OutputParams);

/// Print settings (see [`PdfExportOutput`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PrintOutput(pub OutputParams);

/// Output settings kept with the document (`document.outputSettings`), read only when a command
/// asks for them (`useDocumentSettings`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DocOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_export: Option<PdfExportOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<PrintOutput>,
}

impl DocOutput {
    pub fn is_empty(&self) -> bool {
        self.pdf_export.is_none() && self.print.is_none()
    }

    /// The stored settings of `kind`, if any.
    pub fn get(&self, kind: OutputKind) -> Option<&OutputParams> {
        match kind {
            OutputKind::PdfExport => self.pdf_export.as_ref().map(|o| &o.0),
            OutputKind::Print => self.print.as_ref().map(|o| &o.0),
        }
    }

    /// Stores `settings` as the settings of `kind`; `None` removes them.
    pub fn set(&mut self, kind: OutputKind, settings: Option<OutputParams>) {
        match kind {
            OutputKind::PdfExport => self.pdf_export = settings.map(PdfExportOutput),
            OutputKind::Print => self.print = settings.map(PrintOutput),
        }
    }
}
