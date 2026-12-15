use super::*;
use portinel_core::{
    CommandLine, FixturePortSource, Listener, ProcessId, ProcessInfo, Protocol, Scan,
};
use std::cell::RefCell;

#[derive(Default)]
struct RecordingProbe(RefCell<Vec<u16>>);

impl HttpProbe for RecordingProbe {
    fn probe(&self, port: u16) -> Option<HttpProbeResult> {
        self.0.borrow_mut().push(port);
        Some(HttpProbeResult {
            status: 200,
            title: Some("Demo\x1b[2J\nsecond line".into()),
            favicon_url: None,
        })
    }
}

fn source() -> FixturePortSource {
    let listeners = [(3000, 1), (3001, 1), (5000, 2)].map(|(port, pid)| Listener {
        port,
        protocol: Protocol::Tcp,
        addresses: vec!["127.0.0.1".parse().unwrap()],
        process: ProcessId { pid, start: 1 },
    });
    let development = ProcessInfo {
        id: listeners[0].process,
        name: "node".into(),
        executable: None,
        command_line: CommandLine::from(vec!["node".into(), "--api-key=example-credential".into()]),
        cwd: None,
        uid: Some(501),
    };
    let system = ProcessInfo {
        id: listeners[2].process,
        name: "system-server".into(),
        executable: Some("/usr/libexec/system-server".into()),
        command_line: CommandLine::default(),
        cwd: None,
        uid: Some(501),
    };
    FixturePortSource::new(Scan {
        listeners: listeners.into(),
        processes: vec![development, system],
    })
}

#[test]
fn list_filters_system_listeners_in_both_formats() {
    for all in [false, true] {
        let probe = RecordingProbe::default();
        let mut output = Vec::new();
        run(
            Command::List { json: true, all },
            &mut source(),
            &probe,
            &mut output,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["projects"], serde_json::json!([]));
        assert_eq!(json["no_project"][0]["port"], 3000);
        assert_eq!(json["no_project"][0]["category"], "development");
        assert_eq!(
            json["no_project"][0]["process_id"],
            serde_json::json!({"pid": 1, "start": 1})
        );
        assert_eq!(json["no_project"][0]["http"]["status"], 200);
        assert_eq!(json["system"].as_array().unwrap().len(), usize::from(all));
        assert!(
            !String::from_utf8(output)
                .unwrap()
                .contains("example-credential")
        );

        let mut output = Vec::new();
        run(
            Command::List { json: false, all },
            &mut source(),
            &probe,
            &mut output,
        )
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("No project"));
        assert_eq!(text.contains("System"), all);
        assert!(text.contains("Demo\\u{1b}[2J\\nsecond line"));
        assert!(!text.contains('\x1b'));
    }
}

#[test]
fn info_masks_arguments_and_probes_only_the_requested_port() {
    let probe = RecordingProbe::default();
    let mut output = Vec::new();
    run(Command::Info(3001), &mut source(), &probe, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("Port 3001 (TCP) · Development"));
    assert!(text.contains("--api-key=[redacted]"));
    assert!(!text.contains("example-credential"));
    assert!(text.contains("HTTP status: 200"));
    assert_eq!(*probe.0.borrow(), [3001]);
}

#[test]
fn info_can_inspect_a_system_listener_without_probing_it() {
    let probe = RecordingProbe::default();
    let mut output = Vec::new();
    run(Command::Info(5000), &mut source(), &probe, &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("Port 5000 (TCP) · System"));
    assert!(text.contains("HTTP: unavailable"));
    assert_eq!(*probe.0.borrow(), Vec::<u16>::new());
}

#[test]
fn info_reports_a_missing_listener() {
    let probe = RecordingProbe::default();
    let mut output = Vec::new();
    assert!(matches!(
        run(Command::Info(4242), &mut source(), &probe, &mut output),
        Err(RunError::PortNotFound(4242))
    ));
    assert_eq!(output, Vec::<u8>::new());
    assert_eq!(*probe.0.borrow(), Vec::<u16>::new());
}
