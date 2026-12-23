//! Integration tests that drive the `linear` binary against a loopback mock API.
//! Each command group lives in its own module.
#![cfg(unix)]

mod support;

mod api;
mod attachment;
mod auth;
mod config;
mod cycle;
mod document;
mod errors;
mod harness;
mod hook;
mod hook_envelopes;
mod initiative;
mod issue_attach;
mod issue_comment;
mod issue_history;
mod issue_read;
mod issue_status;
mod issue_vcs;
mod issue_write;
mod label;
mod milestone;
mod misc;
mod network;
mod notification;
mod oauth;
mod oauth_login;
mod project;
mod prompting;
mod release_note;
mod skill;
mod status_update;
mod team;
mod template;
mod user;
mod web;
