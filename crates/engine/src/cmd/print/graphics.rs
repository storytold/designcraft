//! What a print job sends of placed graphics and fonts: `sendData` (with `outputResolution`) and
//! `fonts`.

use std::ops::RangeInclusive;

use designcraft_pdf::{CompressionSettings, Downsample};
use serde_json::Value;

use crate::Result;
use crate::cmd::bad;

/// `outputResolution`'s range, in dpi.
pub const OUTPUT_RESOLUTIONS: RangeInclusive<f64> = 72.0..=4800.0;
/// `outputResolution` when it isn't given.
pub const DEFAULT_OUTPUT_RESOLUTION: f64 = 600.0;

/// `sendData`: how much of the placed graphics goes to the printer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum SendData {
    /// Every image as the job's own `compression` leaves it.
    #[default]
    All,
    /// Images reduced to what a printer of this resolution (dpi) can show.
    Optimized(f64),
    /// Images at 72 ppi.
    Proxy,
    /// Crossed frames instead of the graphics.
    None,
}

impl SendData {
    /// `sendData` and `outputResolution` of command `id`'s parameters. The resolution is checked
    /// also where it has no effect.
    pub(crate) fn parse(id: &str, p: &Value) -> Result<Self> {
        let resolution = output_resolution(id, p)?.unwrap_or(DEFAULT_OUTPUT_RESOLUTION);
        match p.get("sendData") {
            None | Some(Value::Null) => Ok(Self::All),
            Some(v) => match v.as_str() {
                Some("all") => Ok(Self::All),
                Some("optimized") => Ok(Self::Optimized(resolution)),
                Some("proxy") => Ok(Self::Proxy),
                Some("none") => Ok(Self::None),
                _ => Err(bad(id, format!("`sendData` is one of all, optimized, proxy, none, not {v}"))),
            },
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Optimized(_) => "optimized",
            Self::Proxy => "proxy",
            Self::None => "none",
        }
    }

    /// The choice as the Send Data menu names it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Optimized(_) => "Optimized Subsampling",
            Self::Proxy => "Proxy",
            Self::None => "None",
        }
    }

    /// What the choice leaves out of the job.
    pub(crate) fn warning(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Optimized(_) => Some("Images are sent at reduced quality (Send Data: Optimized Subsampling)"),
            Self::Proxy => Some("Images are sent at reduced quality (Send Data: Proxy)"),
            Self::None => Some("Graphics are replaced by frames (Send Data: None)"),
        }
    }

    /// The compression of the job's placed images when it differs from the job's `own`: the lower
    /// of both resolutions and thresholds for each class, so Send Data never sends more than the
    /// job's compression would.
    pub(crate) fn placed_compression(self, own: &CompressionSettings) -> Option<CompressionSettings> {
        // (resolution, only images above, method): two samples a line of the printer's halftone
        // for continuous tones, every dot for 1-bit art.
        let (tones, art) = match self {
            Self::All | Self::None => return None,
            Self::Optimized(dpi) => {
                let (tones, art) = ((dpi / 2.0).clamp(36.0, 300.0), dpi.min(1200.0));
                ((tones, tones * 1.5, Downsample::Bicubic), (art, art * 1.5, Downsample::Bicubic))
            }
            Self::Proxy => ((72.0, 72.0, Downsample::Average), (72.0, 72.0, Downsample::Average)),
        };
        let mut out = own.clone();
        for class in [&mut out.color, &mut out.gray] {
            (class.ppi, class.above_ppi, class.downsample) = lower((class.ppi, class.above_ppi, class.downsample), tones);
        }
        let mono = &mut out.mono;
        (mono.ppi, mono.above_ppi, mono.downsample) = lower((mono.ppi, mono.above_ppi, mono.downsample), art);
        Some(out)
    }
}

/// The lower resolution of a class's own reduction and `limit`, with its method, and the lower
/// threshold.
fn lower(own: (f64, f64, Downsample), limit: (f64, f64, Downsample)) -> (f64, f64, Downsample) {
    if own.2 == Downsample::None {
        return limit;
    }
    let (ppi, method) = if own.0 < limit.0 { (own.0, own.2) } else { (limit.0, limit.2) };
    (ppi, own.1.min(limit.1), method)
}

/// `fonts`: what goes into the job's PDF of each font it uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Fonts {
    /// The glyphs used.
    #[default]
    Subset,
    /// Every glyph, for the fonts that allow it.
    Complete,
}

impl Fonts {
    pub(crate) fn parse(id: &str, p: &Value) -> Result<Self> {
        match p.get("fonts") {
            None | Some(Value::Null) => Ok(Self::Subset),
            Some(v) => match v.as_str() {
                Some("subset") => Ok(Self::Subset),
                Some("complete") => Ok(Self::Complete),
                _ => Err(bad(id, format!("`fonts` is one of subset, complete, not {v}"))),
            },
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Subset => "subset",
            Self::Complete => "complete",
        }
    }

    /// The choice as the Download menu names it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Subset => "Subset",
            Self::Complete => "Complete",
        }
    }

    /// The share of a font's glyphs (percent) above which the PDF embeds all of them.
    pub(crate) fn subset_percent(self) -> f64 {
        match self {
            Self::Subset => 100.0,
            Self::Complete => 0.0,
        }
    }
}

/// `outputResolution` as given, in dpi.
pub(super) fn output_resolution(id: &str, p: &Value) -> Result<Option<f64>> {
    number(id, p, "outputResolution", OUTPUT_RESOLUTIONS)
}

/// Refuses the graphics and font settings in `p` that `file.print` would refuse, for the Print
/// dialog.
pub fn check_print_graphics(p: &Value) -> Result<()> {
    SendData::parse("file.print", p)?;
    Fonts::parse("file.print", p).map(drop)
}

/// The number at `key` of `p`, refused outside `range`.
pub(super) fn number(id: &str, p: &Value, key: &str, range: RangeInclusive<f64>) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64().filter(|n| range.contains(n)) {
            Some(n) => Ok(Some(n)),
            None => Err(bad(id, format!("`{key}` is a number from {} to {}", range.start(), range.end()))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_pdf::ImageCompression;

    /// Against a separate statement of the rule: an image above either threshold comes out at the
    /// lower resolution of the reductions in effect, any other keeps its own, and no image gains.
    #[test]
    fn send_data_never_sends_more_than_either_reduction_alone() {
        let reduced = |image: f64, c: &ImageCompression| {
            if c.downsample == Downsample::None || image <= c.above_ppi.max(c.ppi) { image } else { c.ppi }
        };
        let off = ImageCompression::default();
        for send in [SendData::Proxy, SendData::Optimized(72.0), SendData::Optimized(300.0), SendData::Optimized(4800.0)] {
            let alone = send.placed_compression(&CompressionSettings::default()).unwrap().color;
            for (ppi, above) in [(36.0, 54.0), (72.0, 72.0), (100.0, 2000.0), (150.0, 225.0), (300.0, 300.0), (600.0, 900.0)] {
                for downsample in [Downsample::None, Downsample::Average] {
                    let own = ImageCompression { downsample, ppi, above_ppi: above, ..off.clone() };
                    let both = send.placed_compression(&CompressionSettings { color: own.clone(), ..Default::default() }).unwrap().color;
                    assert_eq!((&both.compression, &both.quality), (&own.compression, &own.quality), "the codec is the job's");
                    for image in [30.0, 72.0, 73.0, 120.0, 226.0, 301.0, 460.0, 1000.0, 2400.0] {
                        let got = reduced(image, &both);
                        assert!(got <= reduced(image, &own) && got <= reduced(image, &alone), "{send:?} {own:?} {image}: {got}");
                        assert!(got == image || got == own.ppi || got == alone.ppi, "{send:?} {own:?} {image}: {got}");
                    }
                }
            }
        }
        assert!(SendData::All.placed_compression(&CompressionSettings::default()).is_none());
    }
}
