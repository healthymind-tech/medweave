//! End to end: with validation enforced and failing closed on terminology
//! (`HFS_VALIDATION_MODE=enforce`, `HFS_VALIDATION_TERMINOLOGY_FAIL=closed`,
//! the production settings), an Invoice whose `Money.currency` is a real
//! ISO 4217 code is stored and one with a made-up code is rejected — both with
//! the terminology service embedded and with it reached over HTTP.
//!
//! `Money.currency` is bound (required) to `currencies`, which takes all of
//! `urn:iso:std:iso:4217`, a code system no FHIR package carries. HTS ships it
//! built in (`helios_hts::builtin_systems`); without it every currency was
//! "cannot be checked", an error under `closed`, so no Invoice or Claim with
//! an amount could be stored.
//!
//! The terminology store gets the `currencies` ValueSet from a bootstrap
//! directory, as a deployment gets it from the bundled `hl7.fhir.r4.core`
//! package; the code system itself comes from nowhere but HTS.

#![cfg(all(unix, feature = "terminology"))]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Kills the server when the test ends, passed or not.
struct Server {
    child: Child,
    dir: std::path::PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("hfs.log")).unwrap_or_default()
    }
}

fn start(dir: &Path, port: u16, terminology: &[(&str, String)]) -> Server {
    let log = std::fs::File::create(dir.join("hfs.log")).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hfs"));
    cmd.env("HFS_DATABASE_URL", dir.join("fhir.db"))
        .env("HFS_SERVER_HOST", "127.0.0.1")
        .env("HFS_SERVER_PORT", port.to_string())
        .env("HFS_BASE_URL", format!("http://127.0.0.1:{port}"))
        .env("HFS_UI_ENABLED", "false")
        .env("HFS_LOG_LEVEL", "info")
        .env("HFS_PACKAGE_REGISTRY", "off")
        .env("HFS_VALIDATION_MODE", "enforce")
        .env("HFS_VALIDATION_TERMINOLOGY_FAIL", "closed")
        .env_remove("HFS_TERMINOLOGY_SERVER")
        .env_remove("HFS_TERMINOLOGY")
        .env_remove("HFS_VALIDATION_TERMINOLOGY")
        .current_dir(dir)
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log));
    for (k, v) in terminology {
        cmd.env(k, v);
    }
    Server {
        child: cmd.spawn().expect("start hfs"),
        dir: dir.to_path_buf(),
    }
}

/// One HTTP/1.1 request on a fresh connection: `(status, body)`.
fn http(port: u16, method: &str, path: &str, body: Option<&Value>) -> Option<(u16, String)> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
    let payload = body.map(Value::to_string).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: application/fhir+json\r\n\
         Content-Type: application/fhir+json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    s.write_all(head.as_bytes()).ok()?;
    s.write_all(payload.as_bytes()).ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text.get(9..12)?.parse().ok()?;
    let (headers, rest) = text.split_once("\r\n\r\n")?;
    let body = if headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(rest)
    } else {
        rest.to_string()
    };
    Some((status, body))
}

fn dechunk(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = s.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if n == 0 || rest.len() < n {
            break;
        }
        out.push_str(&rest[..n]);
        s = rest[n..].trim_start_matches("\r\n");
    }
    out
}

fn wait_until(server: &Server, what: &str, timeout: Duration, mut ready: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !ready() {
        assert!(
            t0.elapsed() < timeout,
            "timed out waiting for {what}\n{}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A bootstrap directory holding the R4 `currencies` ValueSet (as in
/// `hl7.fhir.r4.core` 4.0.1): all of ISO 4217.
fn bootstrap_dir(root: &Path) -> std::path::PathBuf {
    let dir = root.join("terminology-data");
    std::fs::create_dir_all(&dir).unwrap();
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": [{"resource": {
            "resourceType": "ValueSet",
            "id": "currencies",
            "url": "http://hl7.org/fhir/ValueSet/currencies",
            "version": "4.0.1",
            "name": "Currencies",
            "status": "active",
            "compose": {"include": [{"system": "urn:iso:std:iso:4217"}]}
        }}]
    });
    std::fs::write(dir.join("currencies.json"), bundle.to_string()).unwrap();
    dir
}

fn invoice(currency: &str) -> Value {
    json!({
        "resourceType": "Invoice",
        "status": "issued",
        "totalNet": {"value": 1250, "currency": currency},
        "totalGross": {"value": 1312.5, "currency": currency}
    })
}

/// Stores Invoices in USD and TWD, rejects one in `XXX-bogus`.
fn check_currencies(port: u16, server: &Server) {
    for code in ["USD", "TWD"] {
        let (status, body) = http(port, "POST", "/Invoice", Some(&invoice(code))).unwrap();
        assert_eq!(
            status,
            201,
            "Invoice in {code} should be stored: {body}\n{}",
            server.log()
        );
    }
    let (status, body) = http(port, "POST", "/Invoice", Some(&invoice("XXX-bogus"))).unwrap();
    assert_eq!(
        status, 422,
        "Invoice in XXX-bogus should be rejected as invalid: {body}"
    );
    let outcome: Value = serde_json::from_str(&body).unwrap();
    let issues = outcome["issue"].as_array().unwrap();
    assert!(
        issues.iter().any(|i| i["severity"] == "error"
            && i.to_string().contains("XXX-bogus")
            && i.to_string().contains("currencies")),
        "{body}"
    );
    // The rejection is the code, not an outage or a "cannot check": nothing
    // in the outcome says the terminology could not be consulted.
    assert!(
        !body.contains("could not be performed") && !body.contains("unavailable"),
        "{body}"
    );
}

#[test]
fn money_currency_is_checked_with_embedded_and_remote_terminology() {
    let root = tempfile::tempdir().unwrap();
    let data = bootstrap_dir(root.path());

    // Embedded: HTS runs inside hfs, its store bootstrapped from `data`.
    let embedded_dir = root.path().join("embedded");
    std::fs::create_dir_all(&embedded_dir).unwrap();
    let embedded_port = free_port();
    let embedded = start(
        &embedded_dir,
        embedded_port,
        &[
            ("HFS_TERMINOLOGY", "embedded".to_string()),
            (
                "HFS_TERMINOLOGY_DATABASE_URL",
                embedded_dir.join("terminology.db").display().to_string(),
            ),
            ("HFS_TERMINOLOGY_BOOTSTRAP_DIR", data.display().to_string()),
        ],
    );
    wait_until(
        &embedded,
        "the embedded server",
        Duration::from_secs(300),
        || {
            http(
                embedded_port,
                "GET",
                "/tx/ValueSet?url=http://hl7.org/fhir/ValueSet/currencies&_elements=url",
                None,
            )
            .is_some_and(|(s, b)| s == 200 && b.contains("\"ValueSet\""))
        },
    );
    check_currencies(embedded_port, &embedded);

    // Remote: a second hfs asks the first one's `/tx` over HTTP.
    let remote_dir = root.path().join("remote");
    std::fs::create_dir_all(&remote_dir).unwrap();
    let remote_port = free_port();
    let remote = start(
        &remote_dir,
        remote_port,
        &[
            ("HFS_TERMINOLOGY", "remote".to_string()),
            (
                "HFS_TERMINOLOGY_SERVER",
                format!("http://127.0.0.1:{embedded_port}/tx"),
            ),
        ],
    );
    wait_until(
        &remote,
        "the remote server",
        Duration::from_secs(300),
        || http(remote_port, "GET", "/metadata", None).is_some_and(|(s, _)| s == 200),
    );
    check_currencies(remote_port, &remote);
}
