//! Object › Image Color Settings: the source profile and rendering intent of placed raster
//! images, and the same choice as `file.place` params.

use std::sync::Arc;

use designcraft_color::cms::{self, Intent, ProfileKind};
use designcraft_doc::{Content, Document, ImageColor, ImageProfile, ItemId};
use designcraft_images::colour::{ImageKind, embedded_profile_name, image_kind};
use serde_json::{Value, json};

use super::{CommandSpec, NOTHING_SELECTED, bad, cmd, has_doc, str_param, targets};
use crate::{Result, Session};

const ID: &str = "object.imageColorSettings";

pub const RASTER_ONLY: &str = "Image Color Settings apply to placed raster images only";
pub const NO_INTENT: &str = "rendering intent isn't available for grayscale, bitmap and indexed images";
pub const NO_EMBEDDED: &str = "this image has no embedded profile";

/// What Image Color Settings know about a placed raster image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub kind: ImageKind,
    /// The name of its embedded profile, when the file has a usable one.
    pub embedded: Option<String>,
}

/// The colour model and usable embedded profile of a raster image file; `None` for PDF, EPS, SVG
/// and bytes that are no raster image.
pub fn probe(bytes: &[u8]) -> Option<ImageInfo> {
    let kind = image_kind(bytes)?;
    Some(ImageInfo { kind, embedded: embedded_profile_name(bytes, kind) })
}

/// `file.place {colorProfile, renderingIntent}`: the Image Color Settings the params give the
/// graphic placed from `bytes`. `Ok(None)` when neither param is given (the colour policy
/// decides); errors as `object.imageColorSettings` gives them.
pub fn place_color(bytes: &[u8], profile: Option<&str>, intent: Option<&str>) -> std::result::Result<Option<ImageColor>, String> {
    if profile.is_none() && intent.is_none() {
        return Ok(None);
    }
    let info = probe(bytes).ok_or(RASTER_ONLY)?;
    apply(&info, None, profile, intent).map(Some)
}

fn kind_name(kind: ProfileKind) -> &'static str {
    match kind {
        ProfileKind::Rgb => "an RGB",
        ProfileKind::Cmyk => "a CMYK",
        ProfileKind::Gray => "a grayscale",
    }
}

/// The settings `current` (`None`: none of its own) become with the `profile` and `intent`
/// params for an image `info`.
fn apply(info: &ImageInfo, current: Option<&ImageColor>, profile: Option<&str>, intent: Option<&str>) -> std::result::Result<ImageColor, String> {
    // No settings of its own read as the embedded profile when there is one.
    let mut c = current.cloned().unwrap_or_else(|| ImageColor {
        profile: if info.embedded.is_some() { ImageProfile::Embedded } else { ImageProfile::DocumentDefault },
        intent: None,
    });
    if let Some(p) = profile {
        c.profile = match p {
            "default" => ImageProfile::DocumentDefault,
            "embedded" if info.embedded.is_some() => ImageProfile::Embedded,
            "embedded" => return Err(NO_EMBEDDED.into()),
            name => ImageProfile::Named(named(info.kind, name)?),
        };
    }
    if let Some(i) = intent {
        c.intent = match i {
            "document" => None,
            _ if !info.kind.takes_intent() => return Err(NO_INTENT.into()),
            i => Some(Intent::parse(i).ok_or_else(|| format!("unknown intent `{i}`"))?),
        };
    }
    Ok(c)
}

/// `name` checked as a source profile for an image of `kind`.
fn named(kind: ImageKind, name: &str) -> std::result::Result<String, String> {
    let want = match kind {
        ImageKind::Rgb => ProfileKind::Rgb,
        ImageKind::Cmyk => ProfileKind::Cmyk,
        ImageKind::Gray => return Err(format!("`{name}` can't be used: grayscale images take the document default or their embedded profile")),
        ImageKind::Indexed | ImageKind::Bitmap => {
            return Err(format!("`{name}` can't be used: indexed and bitmap images take the document default only"));
        }
    };
    let known = cms::profiles().into_iter().find(|p| p.name == name).map(|p| p.kind);
    let icc = cms::profile_icc(name);
    let have = known.or_else(|| {
        icc.as_ref().and_then(|p| match p.color_space {
            designcraft_images::colour::ColorSpace::Rgb => Some(ProfileKind::Rgb),
            designcraft_images::colour::ColorSpace::Cmyk => Some(ProfileKind::Cmyk),
            _ => None,
        })
    });
    match have {
        None => Err(format!("unknown profile `{name}`")),
        Some(k) if k != want => Err(format!("`{name}` is not {} profile", kind_name(want))),
        Some(_) if icc.is_none() => Err(format!("`{name}` has no ICC profile to read images with")),
        Some(_) => Ok(name.to_string()),
    }
}

/// The image info and current settings of `id` when it is a placed raster graphic whose bytes
/// can be read.
fn raster(doc: &Document, id: ItemId) -> Option<(ImageInfo, Option<ImageColor>)> {
    let Content::Graphic(g) = &doc.item(id)?.content else { return None };
    let bytes = doc.assets.get(&g.asset)?.data.load().ok()?;
    Some((probe(&bytes)?, g.color.as_deref().cloned()))
}

/// Whether `id` looks like a placed raster graphic, without loading linked bytes: by its header
/// when the bytes are in memory, else by its media type.
fn looks_raster(doc: &Document, id: ItemId) -> bool {
    let Some(Content::Graphic(g)) = doc.item(id).map(|it| &it.content) else { return false };
    let Some(asset) = doc.assets.get(&g.asset) else { return false };
    match asset.data.resident() {
        Some(bytes) => image_kind(&bytes).is_some(),
        None => asset.mime.starts_with("image/") && asset.mime != "image/svg+xml",
    }
}

/// Whether the active document's selection holds a placed raster graphic (for menu greying).
pub fn selection_has_raster(s: &Session) -> bool {
    s.active().is_some_and(|st| st.selection.items.iter().any(|id| looks_raster(&st.doc, *id)))
}

/// Enabled with a raster graphic selected. Without one it reports nothing selected, so a call
/// with `ids` still runs; the run refuses targets that hold no raster image.
fn has_raster(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if selection_has_raster(s) { Ok(()) } else { Err(NOTHING_SELECTED.into()) }
}

fn report(id: ItemId, info: &ImageInfo, c: Option<&ImageColor>) -> Value {
    let profile = match c.map(|c| &c.profile) {
        Some(ImageProfile::DocumentDefault) => json!("default"),
        Some(ImageProfile::Embedded) => json!("embedded"),
        Some(ImageProfile::Named(n)) => json!(n),
        None if info.embedded.is_some() => json!("embedded"),
        None => json!("default"),
    };
    let intent = c.and_then(|c| c.intent).map_or("document", |i| i.id());
    json!({
        "id": id.0,
        "kind": info.kind.id(),
        "embedded": info.embedded,
        "profile": profile,
        "intent": intent,
        "intentAvailable": info.kind.takes_intent(),
    })
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = targets(s, p)?;
    let (profile, intent) = (str_param(p, "profile"), str_param(p, "intent"));
    let doc = s.doc()?.doc.clone();
    let mut graphics = Vec::new();
    let mut skipped = Vec::new();
    for id in ids {
        match raster(&doc, id) {
            Some((info, current)) => graphics.push((id, info, current)),
            None => skipped.push(id.0),
        }
    }
    if graphics.is_empty() {
        return Err(bad(ID, RASTER_ONLY));
    }
    // An intent goes to the targets whose kind takes one; the others keep theirs and are listed.
    // Refused only when no target takes one.
    let sets_intent = intent.is_some_and(|i| i != "document");
    if sets_intent && !graphics.iter().any(|(_, info, _)| info.kind.takes_intent()) {
        return Err(bad(ID, NO_INTENT));
    }
    let mut intent_skipped = Vec::new();
    if profile.is_some() || intent.is_some() {
        let mut changes = Vec::new();
        for (id, info, current) in &mut graphics {
            let intent = if sets_intent && !info.kind.takes_intent() {
                intent_skipped.push(id.0);
                None
            } else {
                intent
            };
            if profile.is_none() && intent.is_none() {
                continue;
            }
            let new = Some(apply(info, current.as_ref(), profile, intent).map_err(|e| bad(ID, e))?);
            if new != *current {
                changes.push((*id, new.clone()));
                *current = new;
            }
        }
        if !changes.is_empty() {
            s.edit(|d, _| {
                for (id, c) in changes {
                    if let Some(it) = d.item_mut(id)
                        && let Content::Graphic(g) = &mut it.content
                    {
                        g.color = c.map(Arc::new);
                    }
                }
                Ok(())
            })?;
        }
    }
    let mut out = json!({"graphics": graphics.iter().map(|(id, info, c)| report(*id, info, c.as_ref())).collect::<Vec<_>>()});
    if !skipped.is_empty() {
        out["skipped"] = json!(skipped);
    }
    if !intent_skipped.is_empty() {
        out["intentSkipped"] = json!(intent_skipped);
    }
    Ok(out)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "object.imageColorSettings",
        "Image Color Settings",
        [],
        None,
        "{ids?: [id], profile?: default|embedded|<profile name>, intent?: document|perceptual|relative|saturation|absolute} → {graphics: [{id, kind: rgb|cmyk|gray|indexed|bitmap, embedded: name|null, profile, intent, intentAvailable}], skipped?: [id], intentSkipped?: [id]} — without profile and intent, a read. skipped: targets that aren't placed raster images (refused when no target is one). An intent other than document goes to the RGB and CMYK images and leaves the grayscale, bitmap and indexed ones as they are, listed in intentSkipped; refused when no target takes an intent",
        has_raster,
        run
    )]
}
