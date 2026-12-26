//! The user's locale's words and digits for formatted `Text`, `DateText` and the Sparkline's
//! summary (spec §10.5): notcho-hostkit's `TextFormatter` port on the ICU that Windows 10 1903 and
//! later ship (`icu.dll`), as macOS's `Formatter`s and the simulator's `Intl` do. Raw ICU calls
//! only; which ICU style each format takes is the protocol's own option, one for one.

use std::ffi::CString;
use std::ptr;

use notcho_hostkit::date_text::TextFormatter;
use notcho_protocol::component::{DateLength, Notation, NumberStyle, RelativeUnit, TextFormat};
use windows_sys::Win32::Globalization::{
    U_ZERO_ERROR, UDAT_FULL, UDAT_LONG, UDAT_MEDIUM, UDAT_NONE, UDAT_REL_UNIT_DAY,
    UDAT_REL_UNIT_HOUR, UDAT_REL_UNIT_MINUTE, UDAT_REL_UNIT_MONTH, UDAT_REL_UNIT_SECOND,
    UDAT_REL_UNIT_WEEK, UDAT_REL_UNIT_YEAR, UDAT_SHORT, UDAT_STYLE_LONG,
    UDISPCTX_CAPITALIZATION_NONE, UDateFormatStyle, UErrorCode, UNUM_CURRENCY, UNUM_CURRENCY_CODE,
    UNUM_DECIMAL, UNUM_DECIMAL_COMPACT_SHORT, UNUM_MAX_FRACTION_DIGITS, UNUM_MIN_FRACTION_DIGITS,
    UNUM_PERCENT, udat_close, udat_format, udat_open, unum_close, unum_formatDouble, unum_open,
    unum_setAttribute, unum_setTextAttribute, ureldatefmt_close, ureldatefmt_formatNumeric,
    ureldatefmt_open,
};

/// Formats in one locale (a BCP 47 tag such as `en-US`, the appearance's), in the system's time
/// zone. The host makes a new one when the locale changes, so the next draw shows it.
pub struct Icu {
    locale: CString,
}

impl Icu {
    pub fn new(locale: &str) -> Self {
        // ICU's locale ids use underscores; a tag with a NUL can't be one, so it is the root's.
        Self {
            locale: CString::new(locale.replace('-', "_")).unwrap_or_default(),
        }
    }
}

/// `UChar`s an ICU call wrote into a buffer it was given, as a string; empty when it failed.
fn written(fill: impl Fn(*mut u16, i32, *mut UErrorCode) -> i32) -> String {
    let mut buffer = [0u16; 256];
    let mut status = U_ZERO_ERROR;
    let len = fill(buffer.as_mut_ptr(), buffer.len() as i32, &mut status);
    if status > U_ZERO_ERROR || len < 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())])
}

fn date_style(length: Option<DateLength>) -> UDateFormatStyle {
    match length {
        None => UDAT_NONE,
        Some(DateLength::Full) => UDAT_FULL,
        Some(DateLength::Long) => UDAT_LONG,
        Some(DateLength::Medium) => UDAT_MEDIUM,
        Some(DateLength::Short) => UDAT_SHORT,
    }
}

impl Icu {
    /// `ms` since the epoch in the time and date styles.
    fn date(&self, ms: f64, time: UDateFormatStyle, date: UDateFormatStyle) -> String {
        let mut status = U_ZERO_ERROR;
        // SAFETY: the locale is NUL-terminated; a null zone and pattern ask for the defaults.
        let format = unsafe {
            udat_open(
                time,
                date,
                self.locale.as_ptr().cast(),
                ptr::null(),
                -1,
                ptr::null(),
                0,
                &mut status,
            )
        };
        if format.is_null() {
            return String::new();
        }
        // SAFETY: an open format, closed below; the buffer is as long as said.
        let text = written(|buffer, len, status| unsafe {
            udat_format(
                format.cast_const().cast(),
                ms,
                buffer,
                len,
                ptr::null_mut(),
                status,
            )
        });
        // SAFETY: opened above.
        unsafe { udat_close(format) };
        text
    }
}

impl TextFormatter for Icu {
    fn format(&self, format: &TextFormat) -> String {
        match format {
            TextFormat::Number {
                value,
                style,
                currency,
                minimum_fraction_digits,
                maximum_fraction_digits,
                notation,
            } => {
                let style = match (notation, style) {
                    (Notation::Compact, _) => UNUM_DECIMAL_COMPACT_SHORT,
                    (Notation::Standard, NumberStyle::Decimal) => UNUM_DECIMAL,
                    (Notation::Standard, NumberStyle::Percent) => UNUM_PERCENT,
                    (Notation::Standard, NumberStyle::Currency) => UNUM_CURRENCY,
                };
                let mut status = U_ZERO_ERROR;
                // SAFETY: the locale is NUL-terminated; no pattern.
                let number = unsafe {
                    unum_open(
                        style,
                        ptr::null(),
                        0,
                        self.locale.as_ptr().cast(),
                        ptr::null_mut(),
                        &mut status,
                    )
                };
                if number.is_null() {
                    return value.to_string();
                }
                // SAFETY: an open format, closed below; each value is as long as said.
                unsafe {
                    if let Some(code) = currency {
                        let code: Vec<u16> = code.encode_utf16().collect();
                        unum_setTextAttribute(
                            number,
                            UNUM_CURRENCY_CODE,
                            code.as_ptr(),
                            code.len() as i32,
                            &mut status,
                        );
                    }
                    if let Some(min) = minimum_fraction_digits {
                        unum_setAttribute(number, UNUM_MIN_FRACTION_DIGITS, i32::from(*min));
                    }
                    if let Some(max) = maximum_fraction_digits {
                        unum_setAttribute(number, UNUM_MAX_FRACTION_DIGITS, i32::from(*max));
                    }
                }
                // SAFETY: as above.
                let text = written(|buffer, len, status| unsafe {
                    unum_formatDouble(
                        number.cast_const().cast(),
                        *value,
                        buffer,
                        len,
                        ptr::null_mut(),
                        status,
                    )
                });
                // SAFETY: opened above.
                unsafe { unum_close(number) };
                text
            }
            TextFormat::Date {
                value,
                date_style: date,
                time_style: time,
            } => {
                // The date alone at medium length when neither style is given (§10.5).
                let date = if date.is_none() && time.is_none() {
                    UDAT_MEDIUM
                } else {
                    date_style(*date)
                };
                self.date(*value as f64, date_style(*time), date)
            }
            TextFormat::Relative { value, unit } => self.relative(*value as i64, *unit),
        }
    }

    fn time(&self, at: f64) -> String {
        self.date(at * 1_000.0, UDAT_SHORT, UDAT_NONE)
    }

    fn relative(&self, value: i64, unit: RelativeUnit) -> String {
        let unit = match unit {
            RelativeUnit::Second => UDAT_REL_UNIT_SECOND,
            RelativeUnit::Minute => UDAT_REL_UNIT_MINUTE,
            RelativeUnit::Hour => UDAT_REL_UNIT_HOUR,
            RelativeUnit::Day => UDAT_REL_UNIT_DAY,
            RelativeUnit::Week => UDAT_REL_UNIT_WEEK,
            RelativeUnit::Month => UDAT_REL_UNIT_MONTH,
            RelativeUnit::Year => UDAT_REL_UNIT_YEAR,
        };
        let mut status = U_ZERO_ERROR;
        // SAFETY: the locale is NUL-terminated; a null number format takes the locale's.
        let format = unsafe {
            ureldatefmt_open(
                self.locale.as_ptr().cast(),
                ptr::null_mut(),
                UDAT_STYLE_LONG,
                UDISPCTX_CAPITALIZATION_NONE,
                &mut status,
            )
        };
        if format.is_null() {
            return value.to_string();
        }
        // SAFETY: an open formatter, closed below.
        let text = written(|buffer, len, status| unsafe {
            ureldatefmt_formatNumeric(format, value as f64, unit, buffer, len, status)
        });
        // SAFETY: opened above.
        unsafe { ureldatefmt_close(format) };
        text
    }
}
