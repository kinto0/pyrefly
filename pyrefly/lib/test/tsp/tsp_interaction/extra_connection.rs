/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Tests for LSP requests on an extra TSP connection.

use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream;

use lsp_server::RequestId;
use lsp_types::Uri;
use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

use crate::lsp::non_wasm::protocol::Message;
use crate::lsp::non_wasm::protocol::Request;
use crate::test::tsp::tsp_interaction::object_model::TspInteraction;
use crate::test::tsp::tsp_interaction::object_model::write_pyproject;

fn send(stream: &mut UnixStream, message: Value) {
    let body = message.to_string();
    write!(stream, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
}

fn receive(reader: &mut BufReader<UnixStream>) -> Value {
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value.parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

/// Pylance asks for semantic tokens from a worker that talks to Pyrefly over
/// an extra connection.
#[test]
fn test_semantic_tokens_on_extra_connection() {
    let temp_dir = TempDir::new().unwrap();
    write_pyproject(temp_dir.path());
    std::fs::write(temp_dir.path().join("main.py"), "def f(x): return x\n").unwrap();
    let uri = Uri::from_file_path(temp_dir.path().join("main.py"))
        .unwrap()
        .to_string();
    let socket = temp_dir.path().join("extra.sock");
    let listener = UnixListener::bind(&socket).unwrap();

    let mut tsp = TspInteraction::new();
    tsp.set_root(temp_dir.path().to_path_buf());
    tsp.initialize(Default::default());
    tsp.server.did_open("main.py");
    tsp.server.send_message(Message::Request(Request {
        id: RequestId::from(2),
        method: "typeServer/connection".to_owned(),
        params: json!({ "kind": "ipc", "type": "open", "args": [socket.to_str().unwrap()] }),
        activity_key: None,
    }));
    let (stream, _) = listener.accept().unwrap();
    let response = tsp.client.receive_response_skip_notifications();
    assert_eq!(response.result.unwrap()["success"], true);

    let params = json!({ "textDocument": { "uri": uri } });
    tsp.server.send_message(Message::Request(Request {
        id: RequestId::from(3),
        method: "textDocument/semanticTokens/full".to_owned(),
        params: params.clone(),
        activity_key: None,
    }));
    let main_response = tsp.client.receive_response_skip_notifications();
    let main_tokens = main_response.result.unwrap()["data"].clone();
    assert!(
        main_tokens.as_array().is_some_and(|data| !data.is_empty()),
        "the main connection should return tokens, got: {main_tokens}"
    );

    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    send(
        &mut writer,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "textDocument/semanticTokens/full",
            "params": params,
        }),
    );
    let extra_response = receive(&mut reader);
    assert_eq!(
        extra_response["result"]["data"], main_tokens,
        "the extra connection should return the same tokens, got: {extra_response}"
    );

    send(
        &mut writer,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/semanticTokens/full/delta",
            "params": {
                "textDocument": { "uri": uri },
                "previousResultId": extra_response["result"]["resultId"],
            },
        }),
    );
    let delta_response = receive(&mut reader);
    assert_eq!(
        delta_response["result"]["edits"],
        json!([]),
        "a delta request for an unchanged file should get no edits, got: {delta_response}"
    );

    tsp.shutdown();
}
