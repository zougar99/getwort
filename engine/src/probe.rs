//! One-byte range probe: size, range support, real filename.

use crate::net::USER_AGENT;
use crate::util::{file_name_from_url, http_status_message, parse_content_disposition, parse_content_range};
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE, USER_AGENT as UA};
use reqwest::Client;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct ProbeResult {
    pub final_url: String,
    pub size: u64,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
    pub disposition: Option<String>,
    pub url_name: Option<String>,
}

pub fn header_value<'a>(headers: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

pub async fn probe(
    client: &Client,
    url: &str,
    custom_headers: Option<&HashMap<String, String>>,
) -> anyhow::Result<ProbeResult> {
    let mut request = client
        .get(url)
        .header(UA, USER_AGENT)
        .header(ACCEPT, "*/*")
        .header(ACCEPT_ENCODING, "identity")
        .header(RANGE, "bytes=0-0");

    if let Some(headers) = custom_headers {
        for (key, value) in headers {
            request = request.header(key.as_str(), value.as_str());
        }
    }

    let response = request.send().await?;
    let status = response.status();
    let final_url = response.url().to_string();
    let headers = response.headers().clone();
    drop(response);

    let get = |name: reqwest::header::HeaderName| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string())
    };

    let mut result = ProbeResult {
        final_url: final_url.clone(),
        size: 0,
        resumable: false,
        etag: get(ETAG),
        last_modified: get(LAST_MODIFIED),
        content_type: get(CONTENT_TYPE),
        disposition: get(CONTENT_DISPOSITION).and_then(|value| parse_content_disposition(&value)),
        url_name: file_name_from_url(&final_url),
    };

    let content_range = get(CONTENT_RANGE).and_then(|value| parse_content_range(&value));

    let code = status.as_u16();
    match code {
        206 => {
            if let Some((_, _, total)) = content_range {
                result.size = total;
                result.resumable = true;
            }
        }
        200 => {
            result.size = get(CONTENT_LENGTH)
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0);
            result.resumable = false;
        }
        416 => {
            if let Some((_, _, total)) = content_range {
                result.size = total;
                result.resumable = true;
            }
        }
        _ => {
            anyhow::bail!("{}", http_status_message(code));
        }
    }

    Ok(result)
}
