//! Empty stand-in for the stock GPUI engine.
//!
//! GPUI Kit depends on this crate unconditionally, but its `gpui-fast` feature
//! aliases every `gpui` path to `gpui_fast`. Building without that feature fails
//! to resolve GPUI types here. Remove the patch to go back to the stock engine.
