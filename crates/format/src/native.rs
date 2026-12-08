//! Preserve the existing container while declaring the additional native reader capability.
use super::{Document, FormatError, MIME, PREVIEW, VERSION};
use craft_designcraft_format::{Asset, Loaded};
use craft_document_bundle::Spec;

const SPEC: Spec<'static> = Spec {
    mimetype_entry: "mimetype",
    mimetype: MIME,
    metadata_entry: "meta.json",
    document_entry: "document.json",
    preview_entry: PREVIEW,
    assets_directory: "assets",
    proxies_directory: "proxies",
    format_name: "designcraft",
    legacy_assets_field: Some("assetData"),
};

pub(super) fn write<W: std::io::Write + std::io::Seek>(
    out: W,
    doc: &Document,
    preview: Option<&[u8]>,
    assets: &[Asset<'_>],
    proxies: &[Asset<'_>],
) -> Result<(), FormatError> {
    let generator = concat!("DesignCraft ", env!("CARGO_PKG_VERSION"));
    if doc.extensions.is_empty() {
        return craft_designcraft_format::write_to(out, doc, generator, preview, assets, proxies);
    }
    let bytes = serde_json::to_vec_pretty(doc).map_err(|error| FormatError::Io(error.to_string()))?;
    craft_document_bundle::write_to(out, &bytes, VERSION, generator, preview, assets, proxies, SPEC).map_err(Into::into)
}

pub(super) fn load(bytes: &[u8]) -> Result<Loaded<Document>, FormatError> {
    match craft_designcraft_format::load(bytes) {
        Err(FormatError::TooNew(version)) if version == u64::from(VERSION) => {
            let package = craft_document_bundle::read(bytes, VERSION, SPEC)?;
            let document = serde_json::from_value(package.document).map_err(|error| FormatError::NotOurs(error.to_string()))?;
            Ok(Loaded { document, assets: package.assets, proxies: package.proxies })
        }
        result => result,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn opaque_extensions_require_an_aware_reader_without_bumping_plain_documents() {
        let mut doc = Document::new(&Default::default());
        let plain = crate::save(&doc).unwrap();
        assert!(craft_designcraft_format::load::<Document>(&plain).is_ok());
        doc.extensions.insert("fixture".into(), std::sync::Arc::new(serde_json::json!({"draft":"Keep this chat"})));
        let bytes = crate::save(&doc).unwrap();
        assert!(matches!(craft_designcraft_format::load::<Document>(&bytes), Err(FormatError::TooNew(_))));
        assert_eq!(crate::load(&bytes).unwrap().extensions, doc.extensions);
    }
}
