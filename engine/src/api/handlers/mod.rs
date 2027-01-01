//! The feature handlers, one file per screen of the app.
//!
//! `mod.rs` (the router) names these functions and nothing else; each module
//! imports `api::prelude` instead of reaching across its neighbours. A handler
//! takes `State<Arc<Shared>>` and returns JSON or `ApiError` — the shape the
//! UI and the extension already depend on, unchanged by the move.

mod approvals;
mod dna;
mod downloads;
mod events;
mod hf;
mod history;
mod hosts;
mod ingest;
mod lan;
mod mission;
mod pipelines;
mod quarantine;
mod settings;
mod system;
mod torrent;
mod video;
mod webhook;

pub(crate) use approvals::*;
pub(crate) use dna::*;
pub(crate) use downloads::*;
pub(crate) use events::*;
pub(crate) use hf::*;
pub(crate) use history::*;
pub(crate) use hosts::*;
#[allow(unused_imports)] // `api/tests.rs` imports the parsers from here
pub(crate) use ingest::*;
pub(crate) use lan::*;
pub(crate) use mission::*;
pub(crate) use pipelines::*;
pub(crate) use quarantine::*;
pub(crate) use settings::*;
pub(crate) use system::*;
pub(crate) use torrent::*;
pub(crate) use video::*;
pub(crate) use webhook::*;
