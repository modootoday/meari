#![allow(clippy::collapsible_if)]

mod headless;
#[cfg(test)]
mod headless_tests;
mod html_document;
mod html_sink;

pub use headless::headless_computed_tree;
pub use html_document::HtmlDocument;
pub use html_sink::DocumentHtmlParser;
pub use html_sink::HtmlProvider;
