/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::fs;

use lsp_types::SemanticTokens;
use lsp_types::SemanticTokensDeltaRequest;
use lsp_types::SemanticTokensDeltaResponse;
use lsp_types::SemanticTokensRequest;
use lsp_types::Uri;
use pyrefly_lsp_test::object_model::InitializeSettings;
use pyrefly_lsp_test::object_model::LspInteraction;
use serde_json::json;

use crate::state::semantic_tokens::SemanticTokensLegends;
use crate::test::lsp::lsp_interaction::util::get_test_files_root;

#[test]
fn semantic_tokens_import_submodule_alias() {
    let root = get_test_files_root();
    let root_path = root.path().join("nested_package_imports");
    let mut interaction = LspInteraction::new();
    interaction.set_root(root_path.clone());
    interaction
        .initialize(InitializeSettings {
            configuration: Some(None),
            ..Default::default()
        })
        .unwrap();

    let main_path = root_path.join("main.py");
    let main_text = fs::read_to_string(&main_path).unwrap();
    let main_uri = Uri::from_file_path(&main_path).unwrap();

    interaction.client.did_open("main.py");

    let legend = SemanticTokensLegends::lsp_semantic_token_legends();
    interaction
        .client
        .send_request::<SemanticTokensRequest>(json!({
            "textDocument": { "uri": main_uri.to_string() }
        }))
        .expect_response_with(|response| match response {
            Some(tokens) => {
                let mut line = 0u32;
                let mut col = 0u32;
                let mut pkg_tokens = 0;
                let mut sub_tokens = 0;
                let lines: Vec<&str> = main_text.lines().collect();
                for token in tokens.data {
                    let delta_line = token.delta_line;
                    let delta_start = token.delta_start;
                    let length = token.length;
                    let token_type = token.token_type;

                    line += delta_line;
                    col = if delta_line == 0 {
                        col + delta_start
                    } else {
                        delta_start
                    };

                    let line_text = match lines.get(line as usize) {
                        Some(line_text) => *line_text,
                        None => continue,
                    };
                    let start = col as usize;
                    let end = start + length as usize;
                    let text = match line_text.get(start..end) {
                        Some(text) => text,
                        None => continue,
                    };
                    let token_type = legend
                        .token_types
                        .get(token_type as usize)
                        .map(|token_type| token_type.as_str())
                        .unwrap_or_default();

                    if text == "pkg" && token_type == "namespace" {
                        pkg_tokens += 1;
                    }
                    if text == "sub" && token_type == "namespace" {
                        sub_tokens += 1;
                    }
                }
                pkg_tokens == 1 && sub_tokens == 2
            }
            _ => false,
        })
        .unwrap();

    interaction.shutdown().unwrap();
}

#[test]
fn semantic_tokens_full_delta() {
    let root = get_test_files_root();
    let root_path = root.path().join("nested_package_imports");
    let mut interaction = LspInteraction::new();
    interaction.set_root(root_path.clone());
    interaction
        .initialize(InitializeSettings {
            configuration: Some(None),
            ..Default::default()
        })
        .unwrap();

    let main_path = root_path.join("main.py");
    let main_text = fs::read_to_string(&main_path).unwrap();
    let main_uri = Uri::from_file_path(&main_path).unwrap().to_string();
    interaction.client.did_open("main.py");

    let request_full = |interaction: &LspInteraction| -> SemanticTokens {
        let result = RefCell::new(None);
        interaction
            .client
            .send_request::<SemanticTokensRequest>(json!({
                "textDocument": { "uri": main_uri }
            }))
            .expect_response_with(|response| {
                *result.borrow_mut() = response;
                true
            })
            .unwrap();
        result.into_inner().unwrap()
    };
    let request_delta = |interaction: &LspInteraction, previous_result_id: &str| {
        let result = RefCell::new(None);
        interaction
            .client
            .send_request::<SemanticTokensDeltaRequest>(json!({
                "textDocument": { "uri": main_uri },
                "previousResultId": previous_result_id,
            }))
            .expect_response_with(|response| {
                *result.borrow_mut() = response;
                true
            })
            .unwrap();
        result.into_inner().unwrap()
    };

    let before = request_full(&interaction);
    interaction
        .client
        .did_change("main.py", &format!("{main_text}x = sub\n"));
    let SemanticTokensDeltaResponse::SemanticTokensDelta(delta) =
        request_delta(&interaction, before.result_id.as_deref().unwrap())
    else {
        panic!("A delta request with the latest result id should get edits");
    };
    let after = request_full(&interaction);

    // Applying the edits to the old tokens gives the new tokens.
    let mut data: Vec<u32> = before.data.into_iter().flat_map(<[u32; 5]>::from).collect();
    for edit in delta.edits {
        let start = edit.start as usize;
        data.splice(
            start..start + edit.delete_count as usize,
            edit.data.unwrap_or_default(),
        );
    }
    let expected: Vec<u32> = after.data.into_iter().flat_map(<[u32; 5]>::from).collect();
    assert_eq!(data, expected);

    assert!(
        matches!(
            request_delta(&interaction, "unknown"),
            SemanticTokensDeltaResponse::SemanticTokens(_)
        ),
        "A delta request with an unknown result id should get the full tokens"
    );

    interaction.client.did_close("main.py");
    let closed = request_full(&interaction);
    assert!(
        matches!(
            request_delta(&interaction, closed.result_id.as_deref().unwrap()),
            SemanticTokensDeltaResponse::SemanticTokens(_)
        ),
        "The server keeps no result for a closed document, so a delta request should get the full tokens"
    );

    interaction.shutdown().unwrap();
}
