//! A real bus, with `GLib`'s own D-Bus and programs of ill will at its other ends.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a panic is the failure, in helpers as well"
)]

mod calls;
mod common;
mod services;
