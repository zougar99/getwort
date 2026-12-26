//! Everything a handler module is allowed to assume.
//!
//! The crate had one 3 000-line `api.rs`; splitting it moved functions between
//! files but not between responsibilities, so the shared vocabulary lives here
//! once. These are re-exports, not new abstractions: what was in scope at the top
//! of `api.rs` is in scope at the top of every handler module, and nothing else.
//!
//! Re-exports never trigger `unused_imports`, so a module pays no warning for the
//! names it does not touch.

pub(crate) use crate::api::auth::{pairing_seconds_left, redacted_settings, security_summary};
pub(crate) use crate::api::error::ApiError;
pub(crate) use crate::manager::{AddInput, Shared};
pub(crate) use axum::body::Body;
pub(crate) use axum::extract::{Path as AxumPath, Query, State};
pub(crate) use axum::http::{header, Method, Request, StatusCode, Uri};
pub(crate) use axum::middleware::Next;
pub(crate) use axum::response::sse::{Event, KeepAlive, Sse};
pub(crate) use axum::response::{IntoResponse, Response};
pub(crate) use axum::routing::{get, post};
pub(crate) use axum::{Json, Router};
pub(crate) use futures_util::StreamExt;
pub(crate) use serde_json::{json, Value};
pub(crate) use std::collections::HashMap;
pub(crate) use std::convert::Infallible;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::Arc;
