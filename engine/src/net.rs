//! HTTP client shared by every download.

use reqwest::Client;
use std::time::Duration;

pub const USER_AGENT: &str = concat!(
    "GetWort/",
    env!("CARGO_PKG_VERSION"),
    " (Windows, Linux; +https://github.com/zougar99/getwort)"
);

/// Build the client from settings: a custom `User-Agent` and an optional proxy
/// (`http://host:port`, `socks5://user:pass@host:port`, …).
pub fn build_client(user_agent: &str, proxy: &str) -> Client {
    let user_agent = if user_agent.trim().is_empty() {
        USER_AGENT
    } else {
        user_agent.trim()
    };
    let mut builder = Client::builder()
        .user_agent(user_agent)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::limited(10));
    let proxy = proxy.trim();
    if !proxy.is_empty() {
        match reqwest::Proxy::all(proxy) {
            Ok(p) => builder = builder.proxy(p),
            Err(_) => eprintln!("getwort: ignoring invalid proxy {proxy:?}"),
        }
    }
    builder.build().unwrap_or_else(|_| Client::new())
}
