//! Runs the twix program. The tests that need a browser use a local stand-in for X.
//! They are ignored by default: `cargo test -- --include-ignored`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output};
use std::{env, fs, thread};

const FOLLOWING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/following.js");
const FOLLOWING_PART_1: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/following-part1.js"
);

fn twix(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_twix"))
        .current_dir(directory)
        .args(arguments)
        .output()
        .unwrap()
}
fn assert_fails(arguments: &[&str], message: &str) {
    let directory = tempfile::tempdir().unwrap();
    let output = twix(directory.path(), arguments);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{arguments:?} succeeded");
    assert!(stderr.contains(message), "{arguments:?}: {stderr}");
    assert!(!stderr.contains("panicked"), "{arguments:?}: {stderr}");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn explains_wrong_usage() {
    assert_fails(&[], "Usage");
    assert_fails(&["process"], "required");
    assert_fails(
        &["process", "--ids", "1", "--following", FOLLOWING],
        "cannot be used with",
    );
    assert_fails(&["process", "--ids", "jack"], "not an account identifier");
    assert_fails(
        &["process", "--following", "missing.js"],
        "could not read missing.js",
    );
}

/// Serve a page like X's: a script changes the address, then shows the login sheet.
/// Account 1002 never gets a handle until `fixed` exists.
fn serve(fixed: std::path::PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/intent/user", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let fixed = fixed.clone();
            thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let request = lines.next().unwrap_or_default();
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let body = if request.contains("user_id=1002") && !fixed.exists() {
                    "<p>This account does not exist</p>"
                } else {
                    r#"<script>setTimeout(() => {
                        const id = new URLSearchParams(location.search).get("user_id");
                        history.replaceState(null, "", "?screen_name=user_" + id);
                        document.body.innerHTML =
                            '<div data-testid="IntentLoginSheet_Login_Sheet"></div>';
                    }, 200)</script>"#
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    url
}

#[test]
#[ignore = "needs Chrome, Chromium or Edge"]
fn saves_resumes_and_retries() {
    let directory = tempfile::tempdir().unwrap();
    let fixed = directory.path().join("fixed");
    let url = serve(fixed.clone());
    let mut arguments = vec![
        "process",
        "--following",
        FOLLOWING,
        FOLLOWING_PART_1,
        "--timeout",
        "3",
        "--output",
        "out.csv",
        "--intent-url",
        &url,
    ];
    if env::var_os("TWIX_TEST_NO_SANDBOX").is_some() {
        arguments.push("--no-sandbox");
    }
    let run = || {
        let output = twix(directory.path(), &arguments);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{stderr}");
        let saved = fs::read_to_string(directory.path().join("out.csv")).unwrap();
        (saved, stderr)
    };

    let (saved, stderr) = run();
    assert_eq!(
        saved,
        "account_id,handle,error\n\
         1001,user_1001,\n\
         1002,,no handle after 3 seconds\n\
         1003,user_1003,\n\
         1004,user_1004,\n"
    );
    assert!(stderr.contains("1 of 4 lookups failed"), "{stderr}");

    fs::write(&fixed, "").unwrap();
    let (saved, stderr) = run();
    assert_eq!(
        saved,
        "account_id,handle,error\n\
         1001,user_1001,\n\
         1003,user_1003,\n\
         1004,user_1004,\n\
         1002,user_1002,\n"
    );
    assert!(stderr.contains("Skipping 3 finished accounts"), "{stderr}");
}
