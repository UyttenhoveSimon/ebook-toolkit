//! EPUB reading and checking.
// MuPDF renders SVG images in place of resvg with the `mupdf` feature
#[cfg(feature = "mupdf")]
use resvg as _;
pub mod analyze;
pub mod check;
pub mod correct;
pub mod css;
pub mod entities;
pub mod fix;
pub mod html;
pub mod polish;
pub mod reader;
pub mod rebuild;
pub mod repair;
pub mod textdiff;
pub mod xml;
pub mod zipfile;
