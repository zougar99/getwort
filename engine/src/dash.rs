//! Minimal DASH (`.mpd`) support.
//!
//! A full DASH implementation is a project of its own, so this covers what the
//! overwhelming majority of public manifests use and nothing else:
//!
//! * one Period, the highest-bandwidth Representation of it;
//! * `SegmentTemplate` with `$Number$`/`$Time$` (with or without
//!   `SegmentTimeline`), `SegmentList`, and single-file `SegmentBase`;
//! * plain HTTP — DRM (`ContentProtection`) is refused with a clear message,
//!   and so are byte-range segment lists.
//!
//! The output is a list of URLs, so the actual download reuses the HLS segment
//! pipeline (parallel fetch, per-host limits, playlist-order append, resume).

use anyhow::{anyhow, bail};
use std::collections::HashMap;

/// What to download, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct DashPlan {
    /// Identifies the rendition, so a resume cannot mix two of them.
    pub label: String,
    /// Initialisation segment (fMP4 `moov`), when the manifest declares one.
    pub init: Option<String>,
    pub segments: Vec<String>,
}

pub fn looks_like_dash(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    path.ends_with(".mpd")
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b':'
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.')
}

/// Attributes of a single tag (`id="0" bandwidth="800000"`).
fn attributes(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && !is_name_start(bytes[index]) {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let name_start = index;
        while index < bytes.len() && is_name_byte(bytes[index]) {
            index += 1;
        }
        let name = text[name_start..index].to_string();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            index += 1;
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let quote = bytes[index];
        if quote == b'"' || quote == b'\'' {
            index += 1;
            let value_start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            map.insert(name, text[value_start..index].to_string());
            index += 1;
        } else {
            let value_start = index;
            while index < bytes.len()
                && !bytes[index].is_ascii_whitespace()
                && bytes[index] != b'>'
            {
                index += 1;
            }
            map.insert(name, text[value_start..index].to_string());
        }
    }
    map
}

/// Every `<name …>` element in `xml`, as (attributes, inner text).
fn elements<'a>(xml: &'a str, name: &str) -> Vec<(HashMap<String, String>, &'a str)> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut found = Vec::new();
    let mut index = 0usize;
    while index < xml.len() {
        let Some(offset) = xml[index..].find(&open) else {
            break;
        };
        let start = index + offset;
        let after = &xml[start + open.len()..];
        let boundary = after
            .chars()
            .next()
            .map(|character| character.is_whitespace() || character == '>' || character == '/')
            .unwrap_or(false);
        if !boundary {
            index = start + open.len();
            continue;
        }
        let Some(gt) = xml[start..].find('>') else {
            break;
        };
        let tag_end = start + gt;
        let self_closing = xml[start..tag_end].trim_end().ends_with('/');
        let attrs_end = if self_closing { tag_end - 1 } else { tag_end };
        let attrs = attributes(&xml[start + open.len()..attrs_end]);
        if self_closing {
            found.push((attrs, ""));
            index = tag_end + 1;
            continue;
        }
        let inner_start = tag_end + 1;
        match xml[inner_start..].find(&close) {
            Some(close_at) => {
                found.push((attrs, &xml[inner_start..inner_start + close_at]));
                index = inner_start + close_at + close.len();
            }
            None => {
                found.push((attrs, ""));
                index = inner_start;
            }
        }
    }
    found
}

/// The bare `<Tag …>` of the first element with that name — its attributes only.
fn root_attributes(xml: &str, name: &str) -> HashMap<String, String> {
    let open = format!("<{name}");
    match xml.find(&open) {
        Some(start) => match xml[start..].find('>') {
            Some(gt) => {
                let mut tag = &xml[start + open.len()..start + gt];
                tag = tag.trim_end_matches('/');
                attributes(tag)
            }
            None => HashMap::new(),
        },
        None => HashMap::new(),
    }
}

/// `PT1H2M3.5S` (and friends) in seconds.
pub fn parse_duration(text: &str) -> Option<f64> {
    let text = text.trim();
    let (days, rest) = match text.split_once('T') {
        Some((date, time)) => {
            let mut days = 0f64;
            let mut number = String::new();
            for character in date.trim_start_matches('P').chars() {
                match character {
                    '0'..='9' | '.' => number.push(character),
                    'D' => {
                        days += number.parse::<f64>().ok()?;
                        number.clear();
                    }
                    _ => number.clear(),
                }
            }
            (days, time.to_string())
        }
        None => (0f64, text.trim_start_matches('P').to_string()),
    };

    let mut seconds = 0f64;
    let mut number = String::new();
    for character in rest.chars() {
        match character {
            '0'..='9' | '.' => number.push(character),
            'H' => {
                seconds += number.parse::<f64>().ok()? * 3600.0;
                number.clear();
            }
            'M' => {
                seconds += number.parse::<f64>().ok()? * 60.0;
                number.clear();
            }
            'S' => {
                seconds += number.parse::<f64>().ok()?;
                number.clear();
            }
            _ => number.clear(),
        }
    }
    if seconds == 0.0 && days == 0.0 && text.is_empty() {
        return None;
    }
    Some(days * 86_400.0 + seconds)
}

fn number(attrs: &HashMap<String, String>, name: &str) -> Option<u64> {
    attrs.get(name).and_then(|value| value.trim().parse().ok())
}

fn number_signed(attrs: &HashMap<String, String>, name: &str) -> Option<i64> {
    attrs.get(name).and_then(|value| value.trim().parse().ok())
}

/// Fill `$RepresentationID$`, `$Number$`, `$Time$`, `$Bandwidth$` and their
/// `%0Nd` widths, and collapse `$$` into `$`.
pub fn expand_template(
    template: &str,
    representation: &str,
    bandwidth: &str,
    number: Option<u64>,
    time: Option<u64>,
) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(dollar) = rest.find('$') {
        out.push_str(&rest[..dollar]);
        let tail = &rest[dollar + 1..];
        let Some(end) = tail.find('$') else {
            out.push('$');
            rest = "";
            break;
        };
        let token = &tail[..end];
        let (name, width) = match token.split_once('%') {
            Some((name, format)) => {
                let width = format
                    .trim_start_matches('0')
                    .trim_end_matches('d')
                    .trim()
                    .parse::<usize>()
                    .ok();
                (name.trim(), width)
            }
            None => (token.trim(), None),
        };
        let rendered = match name {
            "" => Some("$".to_string()),
            "RepresentationID" => Some(representation.to_string()),
            "Bandwidth" => Some(bandwidth.to_string()),
            "Number" => number.map(|value| match width {
                Some(width) => format!("{value:0>width$}"),
                None => value.to_string(),
            }),
            "Time" => time.map(|value| match width {
                Some(width) => format!("{value:0>width$}"),
                None => value.to_string(),
            }),
            _ => None,
        };
        match rendered {
            Some(rendered) => out.push_str(&rendered),
            // Unknown variables (`$Time$` in a number template…) stay literal
            // so the URL is obviously wrong instead of silently truncated.
            None => out.push_str(&rest[dollar..dollar + end + 2]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

struct Context<'a> {
    base: &'a reqwest::Url,
    representation: String,
    bandwidth: String,
}

fn absolute(context: &Context, url: &str) -> anyhow::Result<String> {
    Ok(context.base.join(url.trim())?.to_string())
}

/// Segments produced by a `SegmentTemplate`, timeline or fixed duration.
fn template_segments(
    context: &Context,
    attrs: &HashMap<String, String>,
    inner: &str,
    period_seconds: Option<f64>,
) -> anyhow::Result<Vec<String>> {
    let media = attrs
        .get("media")
        .ok_or_else(|| anyhow!("SegmentTemplate without a media pattern"))?;
    let timescale = number(attrs, "timescale").unwrap_or(1).max(1) as f64;
    let start_number = number(attrs, "startNumber").unwrap_or(1);

    let timelines = elements(inner, "SegmentTimeline");
    let mut segments = Vec::new();

    if let Some((_, timeline)) = timelines.first() {
        let mut cursor: i64 = 0;
        for (entry, _) in elements(timeline, "S") {
            let Some(duration) = number_signed(&entry, "d") else {
                continue;
            };
            let duration = duration.max(1);
            let mut start = match number_signed(&entry, "t") {
                Some(start) => start,
                None => cursor,
            };
            let repeat = number_signed(&entry, "r").unwrap_or(0);
            let mut count: i64 = if repeat >= 0 { repeat + 1 } else { 1 };
            if repeat < 0 {
                // `r="-1"` means "until the period ends".
                if let Some(seconds) = period_seconds {
                    let target = (seconds * timescale).round() as i64;
                    count = (((target - start) as f64) / duration as f64).ceil().max(1.0) as i64;
                }
            }
            for _ in 0..count.max(1) {
                segments.push(expand_template(
                    media,
                    &context.representation,
                    &context.bandwidth,
                    None,
                    Some(start.max(0) as u64),
                ));
                start += duration;
            }
            cursor = start;
        }
    } else {
        let duration = number(attrs, "duration")
            .ok_or_else(|| anyhow!("SegmentTemplate has neither a timeline nor a duration"))?;
        let seconds = period_seconds.ok_or_else(|| {
            anyhow!("The manifest has no duration, so the segment count is unknown")
        })?;
        let count = ((seconds * timescale) / duration as f64).ceil().max(1.0) as u64;
        for offset in 0..count {
            segments.push(expand_template(
                media,
                &context.representation,
                &context.bandwidth,
                Some(start_number + offset),
                None,
            ));
        }
    }

    segments.into_iter().map(|url| absolute(context, &url)).collect()
}

fn segment_list(context: &Context, inner: &str) -> anyhow::Result<Vec<String>> {
    let mut segments = Vec::new();
    for (entry, _) in elements(inner, "SegmentURL") {
        let Some(media) = entry.get("media") else {
            bail!("This DASH manifest uses byte ranges inside one file — not supported");
        };
        segments.push(absolute(context, media)?);
    }
    Ok(segments)
}

/// Everything before the first `<AdaptationSet>` — where a Period-level
/// `BaseURL`/`SegmentTemplate` lives, as opposed to inside a Representation.
fn head_of(inner: &str) -> &str {
    match inner.find("<AdaptationSet") {
        Some(at) => &inner[..at],
        None => inner,
    }
}

fn first_base_url(xml: &str) -> String {
    elements(xml, "BaseURL")
        .first()
        .map(|(_, inner)| inner.trim().to_string())
        .unwrap_or_default()
}

/// Pick the rendition to download and turn it into a list of URLs.
pub fn plan(xml: &str, mpd_url: &str) -> anyhow::Result<DashPlan> {
    let base = reqwest::Url::parse(mpd_url)?;
    if xml.contains("<ContentProtection") {
        bail!("That DASH stream is DRM protected (ContentProtection) — GetWort cannot decrypt it");
    }

    let mpd = root_attributes(xml, "MPD");
    let presentation = mpd
        .get("mediaPresentationDuration")
        .and_then(|value| parse_duration(value));

    let periods = elements(xml, "Period");
    let period_inner = periods.first().map(|(_, inner)| *inner).unwrap_or(xml);
    let period_attrs = periods
        .first()
        .map(|(attrs, _)| attrs.clone())
        .unwrap_or_default();
    let period_seconds = period_attrs
        .get("duration")
        .and_then(|value| parse_duration(value))
        .or(presentation);

    // MPD-level BaseURL must be read above the Period, or a Period-level one
    // would be counted twice.
    let mpd_head = match xml.find("<Period") {
        Some(at) => &xml[..at],
        None => xml,
    };
    let mpd_base = first_base_url(mpd_head);
    let period_base = first_base_url(head_of(period_inner));

    let representations = elements(period_inner, "Representation");
    if representations.is_empty() {
        bail!("That DASH manifest has no Representation");
    }
    let (rep_attrs, rep_inner) = representations
        .iter()
        .max_by_key(|(attrs, _)| number(attrs, "bandwidth").unwrap_or(0))
        .map(|(attrs, inner)| (attrs.clone(), *inner))
        .unwrap();

    let id = rep_attrs
        .get("id")
        .cloned()
        .unwrap_or_else(|| "0".to_string());
    let bandwidth = rep_attrs
        .get("bandwidth")
        .cloned()
        .unwrap_or_else(|| "0".to_string());
    let representation_base = first_base_url(rep_inner);

    // Nearest BaseURL first, then the ones above it.
    let mut resolved = base.clone();
    for piece in [&mpd_base, &period_base, &representation_base] {
        if piece.trim().is_empty() {
            continue;
        }
        resolved = resolved.join(piece.trim())?;
    }

    let context = Context {
        base: &resolved,
        representation: id.clone(),
        bandwidth: bandwidth.clone(),
    };

    let mut init = None;
    let mut segments = Vec::new();

    // A template on the Representation wins over the one shared by the set.
    let template = elements(rep_inner, "SegmentTemplate")
        .first()
        .map(|(attrs, inner)| (attrs.clone(), *inner))
        .or_else(|| {
            elements(period_inner, "SegmentTemplate")
                .first()
                .map(|(attrs, inner)| (attrs.clone(), *inner))
        });

    if let Some((template_attrs, template_inner)) = template {
        if let Some(pattern) = template_attrs.get("initialization") {
            let start_number = number(&template_attrs, "startNumber").unwrap_or(1);
            init = Some(absolute(
                &context,
                &expand_template(pattern, &context.representation, &context.bandwidth, Some(start_number), None),
            )?);
        }
        segments = template_segments(&context, &template_attrs, template_inner, period_seconds)?;
    } else if let Some((_, list_inner)) = elements(rep_inner, "SegmentList").first() {
        if let Some((init_attrs, _)) = elements(list_inner, "Initialization").first() {
            if let Some(source) = init_attrs.get("sourceURL") {
                init = Some(absolute(&context, source)?);
            }
        }
        segments = segment_list(&context, list_inner)?;
    }

    if segments.is_empty() {
        // A single-file rendition: one BaseURL holding the whole stream.
        segments = vec![resolved.to_string()];
    }

    Ok(DashPlan {
        label: format!("{mpd_url}#{id}"),
        init,
        segments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE_MPD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"
     mediaPresentationDuration="PT0H0M12.5S" minBufferTime="PT2S">
  <Period>
    <AdaptationSet mimeType="video/mp4" segmentAlignment="true">
      <Representation id="360" bandwidth="400000" width="640" height="360">
        <BaseURL>video/low/</BaseURL>
        <SegmentTemplate timescale="1000" duration="4000" startNumber="1"
            media="chunk-$Number%05d$.m4s" initialization="chunk-$Number$.mp4" />
      </Representation>
      <Representation id="1080" bandwidth="4000000" width="1920" height="1080">
        <BaseURL>video/high/</BaseURL>
        <SegmentTemplate timescale="1000" duration="4000" startNumber="1"
            media="chunk-$Number%05d$.m4s" initialization="init-$RepresentationID$.mp4" />
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;

    const TIMELINE_MPD: &str = r#"<MPD mediaPresentationDuration="PT20S">
  <Period>
    <AdaptationSet><Representation id="v1" bandwidth="900000">
      <BaseURL>https://cdn.example/v1/</BaseURL>
      <SegmentTemplate timescale="90000" media="seg-$Time$.m4s" initialization="init.mp4">
        <SegmentTimeline>
          <S t="0" d="180000" r="2" />
          <S d="90000" />
        </SegmentTimeline>
      </SegmentTemplate>
    </Representation></AdaptationSet>
  </Period>
</MPD>"#;

    const LIST_MPD: &str = r#"<MPD mediaPresentationDuration="PT8S">
  <Period>
    <BaseURL>files/</BaseURL>
    <AdaptationSet><Representation id="a" bandwidth="1200000">
      <SegmentList>
        <Initialization sourceURL="init.mp4" />
        <SegmentURL media="one.m4s" />
        <SegmentURL media="two.m4s" />
      </SegmentList>
    </Representation></AdaptationSet>
  </Period>
</MPD>"#;

    #[test]
    fn picks_the_biggest_rendition_and_numbers_segments() {
        let plan = plan(TEMPLATE_MPD, "https://cdn.example/movie/manifest.mpd").unwrap();
        assert_eq!(plan.label, "https://cdn.example/movie/manifest.mpd#1080");
        assert_eq!(
            plan.init.as_deref(),
            Some("https://cdn.example/movie/video/high/init-1080.mp4")
        );
        assert_eq!(plan.segments.len(), 4); // ceil(12.5s / 4s)
        assert_eq!(
            plan.segments[0],
            "https://cdn.example/movie/video/high/chunk-00001.m4s"
        );
        assert_eq!(
            plan.segments[3],
            "https://cdn.example/movie/video/high/chunk-00004.m4s"
        );
    }

    #[test]
    fn segment_timeline_counts_repeats() {
        let plan = plan(TIMELINE_MPD, "https://cdn.example/v/manifest.mpd").unwrap();
        assert_eq!(plan.init.as_deref(), Some("https://cdn.example/v/v1/init.mp4"));
        let expected: Vec<String> = [0u64, 180000, 360000, 540000]
            .iter()
            .map(|time| format!("https://cdn.example/v/v1/seg-{time}.m4s"))
            .collect();
        assert_eq!(plan.segments, expected);
    }

    #[test]
    fn segment_list_uses_media_urls() {
        let plan = plan(LIST_MPD, "https://cdn.example/m/manifest.mpd").unwrap();
        assert_eq!(
            plan.init.as_deref(),
            Some("https://cdn.example/m/files/init.mp4")
        );
        assert_eq!(
            plan.segments,
            vec![
                "https://cdn.example/m/files/one.m4s".to_string(),
                "https://cdn.example/m/files/two.m4s".to_string()
            ]
        );
    }

    #[test]
    fn a_single_file_rendition_is_one_segment() {
        let mpd = r#"<MPD mediaPresentationDuration="PT4S">
          <Period><AdaptationSet><Representation id="only" bandwidth="500000">
            <BaseURL>whole.mp4</BaseURL>
            <SegmentBase indexRange="0-999" />
          </Representation></AdaptationSet></Period>
        </MPD>"#;
        let plan = plan(mpd, "https://cdn.example/s/manifest.mpd").unwrap();
        assert_eq!(plan.init, None);
        assert_eq!(
            plan.segments,
            vec!["https://cdn.example/s/whole.mp4".to_string()]
        );
    }

    #[test]
    fn drm_manifests_are_refused() {
        let mpd = r#"<MPD><Period><AdaptationSet><ContentProtection
          schemeIdUri="urn:mpeg:dash:mp4protection:2011" />
          <Representation id="x" bandwidth="1"><BaseURL>a.mp4</BaseURL></Representation>
        </AdaptationSet></Period></MPD>"#;
        let error = plan(mpd, "https://cdn.example/drm.mpd").unwrap_err().to_string();
        assert!(error.contains("DRM"), "got: {error}");
    }

    #[test]
    fn durations_cover_the_usual_shapes() {
        assert_eq!(parse_duration("PT12.5S"), Some(12.5));
        assert_eq!(parse_duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(parse_duration("P0Y0M0DT0H4M12.000S"), Some(252.0));
        assert_eq!(parse_duration("P1DT1S"), Some(86_401.0));
    }

    #[test]
    fn templates_expand_every_variable() {
        assert_eq!(
            expand_template(
                "v/$RepresentationID$/$Number%03d$-$Time$/x.m4s",
                "hd",
                "900",
                Some(7),
                Some(1400)
            ),
            "v/hd/007-1400/x.m4s"
        );
        assert_eq!(expand_template("a$$b-$Bandwidth$", "r", "42", None, None), "a$b-42");
    }

    #[test]
    fn detects_dash_urls() {
        assert!(looks_like_dash("https://cdn.example/a/b.mpd?token=1"));
        assert!(!looks_like_dash("https://cdn.example/a/b.m3u8"));
        assert!(!looks_like_dash("https://cdn.example/a/b.mp4"));
    }
}
