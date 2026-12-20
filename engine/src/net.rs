//! HTTP client shared by every download.

use reqwest::Client;
use std::time::Duration;

pub const USER_AGENT: &str = concat!(
    "GetWort/",
    env!("CARGO_PKG_VERSION"),
    " (Windows, Linux; +https://github.com/zougar99/getwort)"
);

pub fn build_client() -> Client {
    Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .unwrap_or_else(|_| Client::new())
}
