//! HTTP server integration tests, linked as one binary.
#![cfg(feature = "http")]

#[path = "http_suite/bulk_bytes.rs"]
mod bulk_bytes;
#[path = "http_suite/http.rs"]
mod http;
#[path = "http_suite/http_async.rs"]
mod http_async;
#[path = "http_suite/http_byte_storage.rs"]
mod http_byte_storage;
#[path = "http_suite/http_gateway.rs"]
mod http_gateway;
#[path = "http_suite/http_heap.rs"]
mod http_heap;
#[path = "http_suite/http_json_strings.rs"]
mod http_json_strings;
#[path = "http_suite/http_strings.rs"]
mod http_strings;
#[path = "http_suite/http_timers.rs"]
mod http_timers;
#[path = "http_suite/http_url.rs"]
mod http_url;
