//! Headless `open_document` opens a book file as a book, as the app's File › Open and its control
//! channel's `app.open` do (#3643).

use designcraft_engine::Session;
use designcraft_mcp::{Headless, Server};
use serde_json::{Value, json};

fn call(server: &mut Server, name: &str, args: Value) -> (bool, String) {
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}).to_string();
    let reply: Value = serde_json::from_str(&server.handle_line(&line).unwrap()).unwrap();
    let result = &reply["result"];
    let text = result["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
    (result["isError"] == true, text)
}

#[test]
fn open_document_opens_a_book_file_as_a_book() {
    let dir = std::env::temp_dir().join(format!("dc-mcp-open-book-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.new", &json!({"pages": 2})).unwrap();
    s.execute("file.saveAs", &json!({"path": p("a.designcraft")})).unwrap();
    s.execute("book.new", &json!({"path": p("book.dcbook")})).unwrap();
    s.execute("book.add", &json!({"path": p("a.designcraft")})).unwrap();
    s.execute("book.save", &json!({})).unwrap();

    let mut server = Server::new(Box::new(Headless::new()));
    let (error, text) = call(&mut server, "open_document", json!({"path": p("book.dcbook")}));
    assert!(!error, "opening the book failed: {text}");
    let (error, text) = call(&mut server, "execute", json!({"command": "book.list", "params": {}}));
    assert!(!error, "no book is open after opening it: {text}");
    assert!(text.contains("a.designcraft"), "the opened book lists its document: {text}");
    std::fs::remove_dir_all(&dir).ok();
}
