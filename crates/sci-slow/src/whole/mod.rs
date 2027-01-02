//! The slow work of a whole project: what costs in one file and is repeated by
//! another. Every file is read alone into [`facts`], then [`link`]ed.
pub mod alerts;
pub mod cost;
pub mod facts;
pub mod flow;
pub mod link;
pub mod list;
mod often;
mod page;
pub mod pairs;
pub mod real;
pub mod starts;
pub mod stores;
pub mod tables;
mod swift;
mod text;
pub mod twice;
pub mod work;

pub use often::seldom;
pub(crate) use text::of as sql_text;
