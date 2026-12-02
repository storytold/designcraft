use designcraft_engine::Session;
use serde_json::{Value, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut session = Session::new();
    match args.as_slice() {
        [list] if list == "list" => {
            let queues = session.execute("file.printers", &json!({}))?;
            for name in queues["printers"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                println!("{name}");
            }
        }
        [case, queue] => {
            session.execute("file.new", &json!({"pages": 1, "width": 612, "height": 792, "title": format!("DesignCraft QA {case}")}))?;
            let shape = session.execute("frame.create", &json!({"rect": [72, 72, 160, 160]}))?;
            session.execute("object.fill", &json!({"ids": [shape["id"]], "swatch": "C=100 M=0 Y=0 K=0"}))?;
            let mut params = json!({"printer": queue});
            let catalog = session.execute("file.printerMedia", &params)?;
            if case == "explicit" {
                let sizes = catalog["sizes"].as_array().ok_or("no queue paper sizes")?;
                let letter = sizes
                    .iter()
                    .map(|size| &size["key"])
                    .find(|key| **key == "na_letter_8.5x11in" || **key == "Letter")
                    .ok_or("queue has no Letter")?;
                assert_ne!(*letter, catalog["default"]);
                params["media"] = letter.clone();
                params["duplex"] = json!("short-edge");
                params["grayscale"] = json!(true);
            } else if case != "default" {
                return Err("expected explicit or default".into());
            }
            let result = session.execute("file.print", &params)?;
            println!("{}", json!({"case": case, "params": params, "queueDefault": catalog["default"], "result": result}));
        }
        _ => return Err("expected list or CASE QUEUE".into()),
    }
    Ok(())
}
