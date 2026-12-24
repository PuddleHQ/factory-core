//! JSON of the store, as it was written. An event is read back or no core
//! starts on its log again. By default `serde_json` reads 127 levels, and
//! writes any number of them. `jsonb` gives a double back in all its digits,
//! and without the feature `float_roundtrip` the 309 of the largest one are
//! "out of range" (F5-J90).
//!
//! The depth is bounded where a message comes in (`fc_proto::link`). Before
//! that bound a daemon's JSON had up to 127 levels, and a few more in its
//! event or in the state, so the recursion stays small.

use serde_json::Value;
use std::error::Error;
use tokio_postgres::types::{FromSql, Type, accepts};

pub(crate) struct Deep(pub Value);

impl<'a> FromSql<'a> for Deep {
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        // The one version of the binary form of `jsonb`, and then its text.
        let text = raw.strip_prefix(&[1]).ok_or("not version 1 of jsonb")?;
        let mut json = serde_json::Deserializer::from_slice(text);
        json.disable_recursion_limit();
        let value = json.into_iter::<Value>().next().ok_or("no JSON")??;
        Ok(Self(value))
    }

    accepts!(JSONB);
}
