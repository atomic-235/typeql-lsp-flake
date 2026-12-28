use std::collections::HashMap;
use std::error::Error as StdError;

use lsp_server::{Connection, Message, Notification, Request, Response};
use lsp_types::{
    CompletionItem, CompletionOptions, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DocumentSymbolParams, GotoDefinitionParams, HoverProviderCapability,
    OneOf, PublishDiagnosticsParams, ReferenceParams, ServerCapabilities, TextDocumentSyncCapability,
    TextDocumentSyncKind, Url,
};
use serde_json::Value;

type BoxResult<T> = Result<T, Box<dyn StdError + Send + Sync>>;

#[derive(Default)]
struct State {
    docs: HashMap<String, String>,
}

fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![
                "@".to_string(),
                ".".to_string(),
                " ".to_string(),
            ]),
            ..Default::default()
        }),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        ..Default::default()
    }
}

fn send_diagnostics(connection: &Connection, uri: Url, text: &str) -> BoxResult<()> {
    let params = PublishDiagnosticsParams {
        uri,
        diagnostics: typeql_lsp::diagnostics(text),
        version: None,
    };
    connection.sender.send(Message::Notification(Notification::new(
        "textDocument/publishDiagnostics".to_string(),
        params,
    )))?;
    Ok(())
}

fn respond(connection: &Connection, id: lsp_server::RequestId, result: Value) -> BoxResult<()> {
    connection.sender.send(Message::Response(Response::new_ok(id, result)))?;
    Ok(())
}

fn text_for(state: &State, uri: &Url) -> String {
    state.docs.get(uri.as_str()).cloned().unwrap_or_default()
}

fn main_loop(connection: Connection) -> BoxResult<()> {
    let mut state = State::default();
    while let Ok(msg) = connection.receiver.recv() {
        match msg {
            Message::Request(req) if req.method == "shutdown" => {
                respond(&connection, req.id, Value::Null)?;
            }
            Message::Request(req) => handle_request(&connection, &mut state, req)?,
            Message::Notification(notif) => {
                if notif.method == "exit" {
                    break;
                }
                handle_notification(&connection, &mut state, notif)?;
            }
            Message::Response(_) => {}
        }
    }
    Ok(())
}

fn handle_request(connection: &Connection, state: &mut State, req: Request) -> BoxResult<()> {
    let Request { id, method, params, .. } = req;
    match method.as_str() {
        "textDocument/completion" => {
            let params: lsp_types::CompletionParams = serde_json::from_value(params)?;
            let text = text_for(state, &params.text_document_position.text_document.uri);
            let items: Vec<CompletionItem> = typeql_lsp::completions(&text);
            respond(connection, id, serde_json::to_value(items)?)?;
        }
        "textDocument/hover" => {
            let params: lsp_types::HoverParams = serde_json::from_value(params)?;
            let tdpp = params.text_document_position_params;
            let text = text_for(state, &tdpp.text_document.uri);
            let result = typeql_lsp::hover(&text, tdpp.position.line, tdpp.position.character);
            respond(connection, id, serde_json::to_value(result)?)?;
        }
        "textDocument/definition" => {
            let params: GotoDefinitionParams = serde_json::from_value(params)?;
            let text = text_for(state, &params.text_document_position_params.text_document.uri);
            let pos = params.text_document_position_params.position;
            let result = typeql_lsp::definition_location(
                &text,
                &params.text_document_position_params.text_document.uri,
                pos.line,
                pos.character,
            );
            respond(connection, id, serde_json::to_value(result)?)?;
        }
        "textDocument/references" => {
            let params: ReferenceParams = serde_json::from_value(params)?;
            let text = text_for(state, &params.text_document_position.text_document.uri);
            let pos = params.text_document_position.position;
            let result = typeql_lsp::references_locations(
                &text,
                &params.text_document_position.text_document.uri,
                pos.line,
                pos.character,
            );
            respond(connection, id, serde_json::to_value(result)?)?;
        }
        "textDocument/documentSymbol" => {
            let params: DocumentSymbolParams = serde_json::from_value(params)?;
            let text = text_for(state, &params.text_document.uri);
            let result = typeql_lsp::document_symbols(&text);
            respond(connection, id, serde_json::to_value(result)?)?;
        }
        other => {
            connection.sender.send(Message::Response(Response::new_err(
                id,
                lsp_server::ErrorCode::MethodNotFound as i32,
                format!("unsupported method: {other}"),
            )))?;
        }
    }
    Ok(())
}

fn handle_notification(
    connection: &Connection,
    state: &mut State,
    notif: Notification,
) -> BoxResult<()> {
    match notif.method.as_str() {
        "textDocument/didOpen" => {
            let params: DidOpenTextDocumentParams = serde_json::from_value(notif.params)?;
            let uri = params.text_document.uri;
            let text = params.text_document.text;
            state.docs.insert(uri.to_string(), text.clone());
            send_diagnostics(connection, uri, &text)?;
        }
        "textDocument/didChange" => {
            let params: DidChangeTextDocumentParams = serde_json::from_value(notif.params)?;
            let uri = params.text_document.uri;
            if let Some(change) = params.content_changes.into_iter().last() {
                state.docs.insert(uri.to_string(), change.text.clone());
                send_diagnostics(connection, uri, &change.text)?;
            }
        }
        "textDocument/didClose" => {
            let params: DidCloseTextDocumentParams = serde_json::from_value(notif.params)?;
            let uri = params.text_document.uri;
            state.docs.remove(uri.as_str());
            connection.sender.send(Message::Notification(Notification::new(
                "textDocument/publishDiagnostics".to_string(),
                PublishDiagnosticsParams { uri, diagnostics: Vec::new(), version: None },
            )))?;
        }
        _ => {}
    }
    Ok(())
}

fn main() -> BoxResult<()> {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("typeql-lsp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let (connection, io_threads) = Connection::stdio();
    let capabilities = serde_json::to_value(capabilities())?;
    connection.initialize(capabilities)?;
    let result = main_loop(connection);
    io_threads.join()?;
    result
}
