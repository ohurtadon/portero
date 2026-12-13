//! The real source against a socket this test opens itself.

use std::net::TcpListener;

use portero_core::{PortSource, Protocol, SystemPortSource};

#[test]
fn finds_a_listener_opened_by_this_process() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let mut source = SystemPortSource::new().unwrap();

    let scan = source.scan().unwrap();
    let listener = scan
        .listeners
        .iter()
        .find(|l| l.port == port && l.process.pid == std::process::id())
        .expect("the test's own listener is in the scan");
    assert_eq!(listener.protocol, Protocol::Tcp);
    assert_eq!(
        listener.addresses,
        vec!["127.0.0.1".parse::<std::net::IpAddr>().unwrap()]
    );
    assert!(listener.process.start > 0);

    let process = scan
        .processes
        .iter()
        .find(|p| p.id == listener.process)
        .expect("the listener's process is in the scan");
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    assert_eq!(
        process.cwd.as_ref().map(|c| c.canonicalize().unwrap()),
        Some(cwd)
    );
    assert_ne!(process.name, "");
    // Compare the length only: a failure must not print the command line.
    assert_ne!(process.command_line.len(), 0);

    drop(socket);
    let after = source.scan().unwrap();
    assert!(
        !after
            .listeners
            .iter()
            .any(|l| l.port == port && l.process.pid == std::process::id()),
        "a closed socket is gone from the next scan"
    );
}

#[test]
fn every_listener_points_to_a_listed_process() {
    let _socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let scan = SystemPortSource::new().unwrap().scan().unwrap();
    for listener in &scan.listeners {
        assert!(
            scan.processes.iter().any(|p| p.id == listener.process),
            "{listener:?}"
        );
    }
}
