//! Shared by the build-time indexer and the read-only catalog.
pub const ROWS_PER_PAGE: usize = 32;
pub const MAX_PAGE_BYTES: usize = 256 * 1024;
