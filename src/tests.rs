use super::{
    config,
    panel::{Engine, plan},
    runtime,
};
use serde_json::{Value, json};
use std::{
    fs,
    net::{TcpListener, UdpSocket},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
};

fn node(id: u32) -> Value {
    json!({"NodeID":id,"NodeType":"vless","ApiHost":"https://panel.example","ApiKey":"test-only","Core":"sing"})
}

#[test]
fn independent_import_and_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let old = dir.join("legacy.jsonc");
    let original =
        json!({"Cores":[{"Type":"sing","Log":{"Level":"warn"}}],"Nodes":[node(1),node(2)]});
    fs::write(&old, format!("// comment\n{original}")).unwrap();
    config::import(dir, &old).unwrap();
    let files = config::paths(dir).unwrap();
    assert_eq!(files.len(), 2);
    let second = fs::read(&files[1]).unwrap();
    let mut n = config::read(&files[0]).unwrap();
    assert_eq!(n["CoreConfig"]["Log"]["Level"], "warn");
    n["ListenPort"] = json!(8443);
    config::save(dir, Some(&files[0]), &n).unwrap();
    assert_eq!(fs::read(&files[1]).unwrap(), second);
    assert_eq!(
        fs::metadata(&files[0]).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(config::import(dir, &old).is_err());
    assert_eq!(config::read(&files[0]).unwrap()["ListenPort"], 8443);
}

#[test]
fn real_socket_conflicts_are_transport_specific() {
    // A concurrent fork (e.g. the openssl fixture) can hold a CLOEXEC socket
    // until exec on Linux. Require release within one second.
    let released = |addr, udp| {
        for _ in 0..100 {
            if runtime::probe(addr, true, udp).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        runtime::probe(addr, true, udp).unwrap();
    };
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tcp.local_addr().unwrap();
    assert!(runtime::probe(addr, true, false).is_err());
    runtime::probe(addr, false, true).unwrap();
    let udp = UdpSocket::bind(addr).unwrap();
    drop(tcp);
    released(addr, false);
    assert!(runtime::probe(addr, true, true).is_err());
    drop(udp);
    released(addr, true);
}

#[test]
fn panel_reality_aliases_and_override() {
    let mut n = node(1);
    let p = json!({"server_port":"8443","tls":"2","tlsSettings":{"server_port":443,"xver":0}});
    let first = plan(&n, &p, Path::new(".")).unwrap();
    assert_eq!(first.addr.port(), 8443);
    let Engine::Core(input, _) = first.engine else {
        panic!()
    };
    assert_eq!(input["Panel"]["tls_settings"]["server_port"], "443");
    assert_eq!(input["Panel"]["tls_settings"]["xver"], "0");
    n["ListenPort"] = json!(9443);
    assert_eq!(plan(&n, &p, Path::new(".")).unwrap().addr.port(), 9443);
    for bad in [
        json!(-1),
        json!(0),
        json!(65536),
        json!("12xyz"),
        Value::Null,
    ] {
        assert!(plan(&node(1), &json!({"server_port":bad}), Path::new(".")).is_err());
    }
}

#[test]
fn tsubasa_requires_explicit_gateway_and_nonlocal_upstream() {
    let mut n = node(3);
    n["NodeType"] = json!("tsubasa");
    n["TsubasaLegacy"] = json!(true);
    let mut p = json!({"protocol":"tsubasa","server_port":15300,"password":"test-only-random-pass","mode":"udp","upstream":"127.0.0.1:51820"});
    let dir = Path::new(".");
    let result = plan(&n, &p, dir).unwrap();
    assert!(result.udp && !result.tcp);
    p["upstream"] = json!("192.0.2.1:51820");
    assert!(plan(&n, &p, dir).is_err());
    p["mode"] = json!("tun");
    assert!(plan(&n, &p, dir).is_err());
    n["TunAddress"] = json!("10.9.0.1/24");
    assert!(plan(&n, &p, dir).is_ok());
}

#[test]
fn panel_pem_rotation_is_validated_before_publish() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let generate = || {
        assert!(
            Command::new("openssl")
                .current_dir(dir)
                .args([
                    "req",
                    "-x509",
                    "-newkey",
                    "rsa:2048",
                    "-nodes",
                    "-days",
                    "1",
                    "-subj",
                    "/CN=test.example",
                    "-out",
                    "test.pem",
                    "-keyout",
                    "test.key"
                ])
                .output()
                .unwrap()
                .status
                .success()
        );
        (
            fs::read_to_string(dir.join("test.pem")).unwrap(),
            fs::read_to_string(dir.join("test.key")).unwrap(),
        )
    };
    let (crt, key) = generate();
    let mut p = json!({"protocol":"hysteria","version":2,"server_port":4443,"cert_config":{"cert_mode":"content","cert_content":crt,"key_content":key}});
    let mut n = node(5);
    n["NodeType"] = json!("hysteria2");
    let first = plan(&n, &p, dir).unwrap();
    let Engine::Core(ref input, _) = first.engine else {
        panic!()
    };
    let path = input["Node"]["CertConfig"]["KeyFile"].as_str().unwrap();
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let (crt2, key2) = generate();
    p["cert_config"]["key_content"] = json!(key2);
    assert!(plan(&n, &p, dir).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), key);
    p["cert_config"]["cert_content"] = json!(crt2);
    p["cert_config"]["cert_mode"] = json!("self");
    assert!(first != plan(&n, &p, dir).unwrap());
}
