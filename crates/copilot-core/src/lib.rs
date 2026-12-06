//! Core of the Blender learning copilot.
//!
//! The crate holds everything that does not need Blender: the context model
//! ([`context`]), the System 1 keyword router ([`router`]), the highlight
//! contract ([`highlight`]), the LLM facade ([`llm`]) over the
//! xAI, Anthropic and OpenAI clients ([`provider`]), latency and cost
//! accounting ([`accounting`]) the JSON-lines protocol to the Blender
//! addon ([`protocol`]) and voice in and out as child processes ([`voice`]).
//!
//! Project rules, stricter than the Google Rust style guide: no `unsafe`, and
//! no `unwrap`/`expect` in non-test code of this crate.
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod accounting;
pub mod backend;
pub mod context;
pub mod error;
pub mod guide;
pub mod highlight;
pub mod llm;
pub mod memory;
pub mod protocol;
pub mod provider;
pub mod router;
pub mod session;
pub mod voice;
