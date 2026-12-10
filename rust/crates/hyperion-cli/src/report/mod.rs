//! Report writers: JSON, JUnit XML and a standalone HTML page.
pub mod html;
pub mod json;
pub mod junit;

#[cfg(test)]
pub(crate) mod fixture;
