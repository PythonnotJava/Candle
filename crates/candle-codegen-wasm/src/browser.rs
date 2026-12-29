//! Emit only the browser bindings imported by this linked module.
//! The input is our own prebuilt runtime. Its generator checks that each
//! removable web_* binding is a standalone function and an import entry.
use std::collections::HashSet;
use wasmparser::{Parser, Payload};

pub fn browser_script(wasm: &[u8], shared: bool, release: bool) -> Result<String, String> {
    let source = if shared {
        include_str!("../../../runtime/web/images/main.mt.js")
    } else {
        include_str!("../../../runtime/web/images/main.js")
    };
    if !release {
        return Ok(source.into());
    }
    let mut live = HashSet::new();
    for section in Parser::new(0).parse_all(wasm) {
        match section.map_err(|e| e.to_string())? {
            Payload::ImportSection(imports) => {
                for item in imports {
                    live.insert(item.map_err(|e| e.to_string())?.name);
                }
                break;
            }
            Payload::FunctionSection(_) => break,
            _ => {}
        }
    }
    let mut out = String::with_capacity(source.len());
    let mut lines = source.split_inclusive('\n');
    while let Some(line) = lines.next() {
        if let Some((name, _)) = line
            .strip_prefix("function ")
            .and_then(|s| s.split_once('('))
        {
            if name.starts_with("web_") && !live.contains(name) {
                if !lines.by_ref().any(|l| l.trim_end() == "}") {
                    return Err(format!("missing end of browser binding {name}"));
                }
                continue;
            }
        }
        if let Some((name, _)) = line
            .trim_start()
            .strip_prefix("/** @export */ ")
            .and_then(|s| s.split_once(':'))
        {
            if name.starts_with("web_") && !live.contains(name) {
                continue;
            }
        }
        out.push_str(line);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_select_browser_functions_and_table_entries_together() {
        let mut m = wasm_encoder::Module::new();
        let mut imports = wasm_encoder::ImportSection::new();
        imports.import("env", "web_init", wasm_encoder::EntityType::Function(0));
        m.section(&imports);
        let module = m.finish();
        for shared in [false, true] {
            let text = browser_script(&module, shared, true).unwrap();
            assert!(text.contains("function web_init("));
            assert!(text.contains("web_init: web_init"));
            assert!(!text.contains("web_compute_start"));
            assert!(!text.contains("web_socket_action"));
            assert!(text.contains("Copyright"));
        }
    }
}
