//! Source maps (spec §13.2, T-610): a development build ships its bundle's source map, and stacks
//! show the plugin's own files and positions instead of the bundle's. Only version 3 maps with
//! `sources` and `mappings` are read (what bundlers write for a single file); anything else is
//! malformed, and stacks keep the bundle's positions.

use rquickjs::JsLifetime;
use serde_json::Value as Json;

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Where a segment of the bundle came from: an index into `sources`, a line and a column, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Original {
    source: usize,
    line: u32,
    column: u32,
}

/// A segment of a bundle line: the column it starts at, from 0, and where it came from, if known.
type Segment = (u32, Option<Original>);

/// A parsed source map.
#[derive(Debug, PartialEq, Eq)]
pub struct SourceMap {
    sources: Vec<String>,
    /// Each bundle line's segments, in column order.
    lines: Vec<Vec<Segment>>,
}

// SAFETY: a `SourceMap` holds no JS values, so it is the same type for every lifetime.
unsafe impl<'js> JsLifetime<'js> for SourceMap {
    type Changed<'to> = Self;
}

impl SourceMap {
    /// Parses a version 3 source map; `None` if it's malformed.
    pub fn parse(json: &str) -> Option<Self> {
        let map: Json = serde_json::from_str(json).ok()?;
        if map.get("version")? != 3 {
            return None;
        }
        let root = map
            .get("sourceRoot")
            .and_then(Json::as_str)
            .unwrap_or_default();
        let sources = map
            .get("sources")?
            .as_array()?
            .iter()
            .map(|source| source.as_str().map(|source| format!("{root}{source}")))
            .collect::<Option<_>>()?;
        let lines = decode(map.get("mappings")?.as_str()?)?;
        Some(Self { sources, lines })
    }

    /// `stack` with each position in `file` replaced by where it came from, where the map knows.
    /// A frame reads `at name (file:line:column)` or `at file:line:column`, counting from 1.
    pub fn apply(&self, stack: &str, file: &str) -> String {
        let prefix = format!("{file}:");
        stack
            .lines()
            .map(|frame| {
                self.frame(frame, &prefix)
                    .unwrap_or_else(|| frame.to_owned())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn frame(&self, frame: &str, prefix: &str) -> Option<String> {
        let start = frame.find(prefix)?;
        let rest = &frame[start + prefix.len()..];
        let end = rest
            .find(|c: char| c != ':' && !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let (line, column) = rest[..end].split_once(':')?;
        let original = self.original(line.parse().ok()?, column.parse().ok()?)?;
        Some(format!("{}{original}{}", &frame[..start], &rest[end..]))
    }

    /// Where `line` and `column` of the bundle, from 1, came from, as `source:line:column`.
    fn original(&self, line: usize, column: u32) -> Option<String> {
        let segments = self.lines.get(line.checked_sub(1)?)?;
        let column = column.checked_sub(1)?;
        let at = segments.partition_point(|&(start, _)| start <= column);
        let original = segments.get(at.checked_sub(1)?)?.1?;
        let source = self.sources.get(original.source)?;
        Some(format!(
            "{source}:{}:{}",
            original.line + 1,
            original.column + 1
        ))
    }
}

/// The segments of each line in `mappings`: lines split by `;`, segments by `,`, and each segment
/// is 1, 4 or 5 Base64 VLQ fields, each relative to the same field of the segment before. The
/// column restarts on each line; the rest run on. The name, the fifth field, isn't used.
fn decode(mappings: &str) -> Option<Vec<Vec<Segment>>> {
    let mut source = 0i64;
    let mut line = 0i64;
    let mut column = 0i64;
    mappings
        .split(';')
        .map(|text| {
            let mut start = 0i64;
            text.split(',')
                .filter(|segment| !segment.is_empty())
                .map(|segment| {
                    let fields = vlq(segment)?;
                    start = start.checked_add(fields[0])?;
                    let original = match fields[..] {
                        [_] => None,
                        [_, d_source, d_line, d_column, ..] if fields.len() <= 5 => {
                            source = source.checked_add(d_source)?;
                            line = line.checked_add(d_line)?;
                            column = column.checked_add(d_column)?;
                            Some(Original {
                                source: source.try_into().ok()?,
                                line: line.try_into().ok()?,
                                column: column.try_into().ok()?,
                            })
                        }
                        _ => return None,
                    };
                    Some((start.try_into().ok()?, original))
                })
                .collect()
        })
        .collect()
}

/// The Base64 VLQ values in `segment`: 5 bits a digit, low bits first, with `0x20` meaning more
/// digits follow and the lowest bit of the result the sign. `None` if a digit isn't Base64, a
/// value is cut short or needs more than 32 bits.
fn vlq(segment: &str) -> Option<Vec<i64>> {
    let mut values = Vec::new();
    let (mut value, mut shift) = (0i64, 0);
    for byte in segment.bytes() {
        let digit = i64::try_from(BASE64.iter().position(|&b| b == byte)?).ok()?;
        if shift > 30 {
            return None;
        }
        value |= (digit & 0x1f) << shift;
        if digit & 0x20 == 0 {
            values.push(if value & 1 == 1 {
                -(value >> 1)
            } else {
                value >> 1
            });
            (value, shift) = (0, 0);
        } else {
            shift += 5;
        }
    }
    (shift == 0).then_some(values)
}

#[cfg(test)]
mod tests {
    use super::SourceMap;

    /// A map from the bundle to `src/index.tsx`, with `mappings`.
    fn map(mappings: &str) -> SourceMap {
        SourceMap::parse(&format!(
            r#"{{"version":3,"sources":["src/index.tsx"],"mappings":"{mappings}"}}"#
        ))
        .expect("a well-formed map")
    }

    /// `frame` as the map with `mappings` shows it.
    fn mapped(mappings: &str, frame: &str) -> String {
        map(mappings).apply(frame, "plugin.js")
    }

    #[test]
    fn a_named_frame_shows_where_it_came_from() {
        // Line 2, column 0 came from line 10, column 5 (fields from 0: 9 is S, 4 is I).
        assert_eq!(
            mapped(";AASI", "    at run (plugin.js:2:7)"),
            "    at run (src/index.tsx:10:5)"
        );
    }

    #[test]
    fn an_anonymous_frame_shows_where_it_came_from() {
        assert_eq!(
            mapped(";AASI", "    at plugin.js:2:1"),
            "    at src/index.tsx:10:5"
        );
    }

    #[test]
    fn the_last_segment_at_or_before_the_column_is_used() {
        // Segments at columns 0 and 5 (K), from columns 0 and 2 (E).
        assert_eq!(
            mapped("AAAA,KAAE", "at f (plugin.js:1:5)"),
            "at f (src/index.tsx:1:1)"
        );
        assert_eq!(
            mapped("AAAA,KAAE", "at f (plugin.js:1:6)"),
            "at f (src/index.tsx:1:3)"
        );
        assert_eq!(
            mapped("AAAA,KAAE", "at f (plugin.js:1:99)"),
            "at f (src/index.tsx:1:3)"
        );
    }

    #[test]
    fn a_column_before_the_first_segment_is_left_as_is() {
        assert_eq!(
            mapped("KAAA", "at f (plugin.js:1:5)"),
            "at f (plugin.js:1:5)"
        );
    }

    #[test]
    fn a_segment_without_a_source_is_left_as_is() {
        assert_eq!(
            mapped("AAAA,K", "at f (plugin.js:1:6)"),
            "at f (plugin.js:1:6)"
        );
    }

    #[test]
    fn fields_run_on_across_lines_but_the_column_restarts() {
        // Line 2 starts at column 0 again (A) and is one source line further on (C).
        assert_eq!(
            mapped("KAAC;AACA", "at plugin.js:2:1"),
            "at src/index.tsx:2:2"
        );
    }

    #[test]
    fn negative_and_multi_digit_fields_are_read() {
        // gB is 16 and hB is -16.
        assert_eq!(
            mapped("AAgBA;AAhBC", "at plugin.js:1:1"),
            "at src/index.tsx:17:1"
        );
        assert_eq!(
            mapped("AAgBA;AAhBC", "at plugin.js:2:1"),
            "at src/index.tsx:1:2"
        );
    }

    #[test]
    fn a_segment_with_a_name_is_read() {
        assert_eq!(mapped("AACCA", "at plugin.js:1:1"), "at src/index.tsx:2:2");
    }

    #[test]
    fn empty_lines_and_segments_are_skipped() {
        assert_eq!(
            mapped(";;,AAEE,;", "at plugin.js:3:1"),
            "at src/index.tsx:3:3"
        );
    }

    #[test]
    fn the_source_root_comes_before_each_source() {
        let map = SourceMap::parse(
            r#"{"version":3,"sourceRoot":"app/","sources":["a.ts"],"mappings":"AAAA"}"#,
        );
        assert_eq!(
            map.map(|map| map.apply("at plugin.js:1:1", "plugin.js")),
            Some("at app/a.ts:1:1".to_owned())
        );
    }

    #[test]
    fn frames_outside_the_bundle_and_lines_that_are_no_frame_are_left_as_is() {
        let stack =
            "Error: boom\n    at f (notcho:web:2:1)\n    at <native>\n    at g (plugin.js:2:1)";
        assert_eq!(
            mapped(";AASI", stack),
            "Error: boom\n    at f (notcho:web:2:1)\n    at <native>\n    at g (src/index.tsx:10:5)"
        );
    }

    #[test]
    fn positions_the_map_does_not_know_are_left_as_is() {
        for frame in [
            "at f (plugin.js:0:1)",
            "at f (plugin.js:1:0)",
            "at f (plugin.js:3:1)",
            "at f (plugin.js:x:1)",
            "at f (plugin.js:1:y)",
            "at f (plugin.js:2)",
            "at f (plugin.js:)",
        ] {
            assert_eq!(mapped("AAAA;AAAA", frame), frame);
        }
    }

    #[test]
    fn a_source_the_map_does_not_list_is_left_as_is() {
        assert_eq!(mapped("ACAA", "at plugin.js:1:1"), "at plugin.js:1:1");
    }

    #[test]
    fn the_largest_value_is_thirty_one_bits() {
        // Seven digits: six with more to come (g), the last (B) at bit 30. 2^29 columns in.
        assert_eq!(
            mapped("AAAA,ggggggB", "at plugin.js:1:536870912"),
            "at src/index.tsx:1:1"
        );
        assert_eq!(
            mapped("AAAA,ggggggB", "at plugin.js:1:536870913"),
            "at plugin.js:1:536870913"
        );
    }

    #[test]
    fn a_malformed_map_is_refused() {
        let with_mappings = |mappings: &str| {
            format!(r#"{{"version":3,"sources":["a.ts"],"mappings":"{mappings}"}}"#)
        };
        for json in [
            "not json".to_owned(),
            r#"{"sources":[],"mappings":""}"#.to_owned(),
            r#"{"version":2,"sources":[],"mappings":""}"#.to_owned(),
            r#"{"version":3,"mappings":""}"#.to_owned(),
            r#"{"version":3,"sources":"a.ts","mappings":""}"#.to_owned(),
            r#"{"version":3,"sources":[1],"mappings":""}"#.to_owned(),
            r#"{"version":3,"sources":[]}"#.to_owned(),
            r#"{"version":3,"sources":[],"mappings":5}"#.to_owned(),
            with_mappings("A!AA"),
            with_mappings("g"),
            with_mappings("gggggggB"),
            with_mappings("AA"),
            with_mappings("AAA"),
            with_mappings("AAAAAA"),
            with_mappings("D"),
            with_mappings("ADAA"),
            with_mappings("AADA"),
            with_mappings("AAAD"),
        ] {
            assert_eq!(SourceMap::parse(&json), None, "{json}");
        }
    }

    #[test]
    fn an_empty_map_is_well_formed() {
        assert!(SourceMap::parse(r#"{"version":3,"sources":[],"mappings":""}"#).is_some());
    }
}
