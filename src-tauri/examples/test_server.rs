//! Serves a few throttled files on 127.0.0.1:8765 for manual testing.
//! Run with `cargo run --example test_server`.

#[path = "../tests/support/server.rs"]
mod server;

use std::time::Duration;

use server::{Resource, TestServer};

#[tokio::main]
async fn main() {
    let server = TestServer::bind("127.0.0.1:8765").await;
    for (name, mb, delay) in [
        ("sample-archive.zip", 96, 50),
        ("demo-video.mp4", 128, 50),
        ("manual.pdf", 4, 20),
    ] {
        let res = Resource {
            chunk_delay: Duration::from_millis(delay),
            ..Resource::new(mb * 1024 * 1024)
        };
        println!("{}", server.add(&format!("/{name}"), res));
    }
    let flaky = Resource {
        chunk_delay: Duration::from_millis(20),
        fail_gets: 2,
        ..Resource::new(8 * 1024 * 1024)
    };
    println!("{}", server.add("/flaky-installer.iso", flaky));
    let private = Resource {
        chunk_delay: Duration::from_millis(20),
        require_auth: Some("Basic dXNlcjpwYXNz".into()),
        ..Resource::new(6 * 1024 * 1024)
    };
    println!("{} (user/pass)", server.add("/private-report.pdf", private));
    std::future::pending::<()>().await;
}
