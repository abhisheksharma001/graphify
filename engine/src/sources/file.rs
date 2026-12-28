//! The `file` provider: an org whose calls arrive by `graphify import` rather than by a
//! pull. As a [`Source`] it has nothing to fetch — which is the point of making it one.
//! `sync` over a `file` org asks for nothing, writes nothing, and then does everything
//! else it does for any org: retention, and the rules re-run. An imported org therefore
//! ages out on the same schedule as a pulled one, without a second code path to forget.
//!
//! No key, no client, no request. `engine/tests/outbound.rs` treats this as an ordinary
//! file, and it is one.

use crate::source::{Catalog, Pending, Record, Scope, Source, Window};

/// What `orgs.provider` holds for an org that is filled by import.
pub const NAME: &str = "file";

/// A file has no account to read, so an org filled from one holds no key.
pub const KIND: super::Kind = super::Kind { provider: NAME, secrets: &[], env: &[] };

pub struct File;

impl Source for File {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    fn calls<'a>(&'a self, _: &'a Window, _: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}
