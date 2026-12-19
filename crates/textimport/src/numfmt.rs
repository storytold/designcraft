//! Number cells as the spreadsheet shows them: through the cell's number format code (dates as
//! dates, currency with its symbol, percentages), or in General form with at most the Decimal
//! Places of the Spreadsheet Import Options.

/// The text of a number cell whose format code is `code` (`None`: General).
pub(crate) fn shown(code: Option<&str>, value: f64, date_1904: bool, decimals: Option<u8>) -> String {
    match code.map(str::trim).filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("general")) {
        Some(code) => craft_drawingml::numfmt::format_dated(code, value, None, date_1904),
        None => {
            let text = crate::xlsx::general(value);
            match decimals {
                Some(d) => crate::sheet::round_decimals(&text, d),
                None => text,
            }
        }
    }
}
